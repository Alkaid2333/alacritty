use std::cell::Cell;
use std::io;
use std::rc::Rc;

use log::debug;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWMWA_BORDER_COLOR,
    DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWCP_ROUNDSMALL, DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateRectRgn, CreateRoundRectRgn, DeleteObject, ScreenToClient, SetWindowRgn,
};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, HTCAPTION, HTCLIENT, WM_DISPLAYCHANGE, WM_DWMCOMPOSITIONCHANGED, WM_NCDESTROY,
    WM_NCHITTEST, WM_WTSSESSION_CHANGE,
    WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT,
    WTS_SESSION_REMOTE_CONTROL,
};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::RawWindowHandle;
use winit::window::WindowId;

use crate::config::window::{Borderless, BorderlessCorners};
use crate::display::SizeInfo;
use crate::display::window::Window;
use crate::event::{Event, EventType};

use super::{Chrome, TitleLayout};

struct DisplayNotifications {
    proxy: EventLoopProxy<Event>,
    window_id: WindowId,
    title: Rc<Cell<TitleLayout>>,
}

pub(super) fn watch_display_changes(
    window: &Window,
    proxy: EventLoopProxy<Event>,
    title: Rc<Cell<TitleLayout>>,
) {
    let RawWindowHandle::Win32(handle) = window.raw_window_handle() else { return };
    let hwnd = handle.hwnd.get() as HWND;
    let state = Box::into_raw(Box::new(DisplayNotifications { proxy, window_id: window.id(), title }));

    // The subclass and its data live on the window thread until WM_NCDESTROY.
    unsafe {
        if SetWindowSubclass(hwnd, Some(display_changed), 0, state as usize) == 0 {
            drop(Box::from_raw(state));
            debug!(
                "Could not subscribe to display changes for {:?}: {}",
                window.id(),
                io::Error::last_os_error()
            );
        } else if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
            debug!(
                "Could not subscribe to session changes for {:?}: {}",
                window.id(),
                io::Error::last_os_error()
            );
        }
    }
}

unsafe extern "system" fn display_changed(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    data: usize,
) -> LRESULT {
    let state = data as *mut DisplayNotifications;
    let session_changed = message == WM_WTSSESSION_CHANGE
        && matches!(
            wparam as u32,
            WTS_CONSOLE_CONNECT
                | WTS_CONSOLE_DISCONNECT
                | WTS_REMOTE_CONNECT
                | WTS_REMOTE_DISCONNECT
                | WTS_SESSION_REMOTE_CONTROL
        );
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(display_changed), subclass_id);
            WTSUnRegisterSessionNotification(hwnd);
            drop(Box::from_raw(state));
        } else if matches!(message, WM_DISPLAYCHANGE | WM_DWMCOMPOSITIONCHANGED) || session_changed
        {
            let state = &*state;
            let _ = state.proxy.send_event(Event::new(EventType::DisplayChanged, state.window_id));
        }
        let layout = (message == WM_NCHITTEST).then(|| (*state).title.get());
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        if let Some(layout) = layout.filter(|_| result == HTCLIENT as LRESULT) {
            let mut point = POINT { x: lparam as i16 as i32, y: (lparam >> 16) as i16 as i32 };
            if layout.height > 0. && ScreenToClient(hwnd, &mut point) != 0
                && point.y >= 0 && (point.y as f32) < layout.height
                && point.x >= 0 && (point.x as f32) < layout.controls_start()
            {
                return HTCAPTION as LRESULT;
            }
        }
        result
    }
}

pub fn restore_transparency(window: &Window) {
    let RawWindowHandle::Win32(handle) = window.raw_window_handle() else { return };
    let hwnd = handle.hwnd.get() as HWND;
    unsafe {
        // Match Winit's creation-time DWM setup so the compositor uses the client area's alpha.
        let region = CreateRectRgn(0, 0, -1, -1);
        if region.is_null() {
            return;
        }
        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: 1,
            hRgnBlur: region,
            fTransitionOnMaximized: 0,
        };
        let result = DwmEnableBlurBehindWindow(hwnd, &blur);
        DeleteObject(region);
        if result < 0 {
            debug!("Could not restore DWM transparency for {:?}: {result:#x}", window.id());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Frame {
    corners: i32,
    border: u32,
    region: Option<(i32, i32, i32)>,
}

impl Chrome {
    pub(super) fn reset_frame(&mut self, window: &Window) {
        self.apply_frame(window, Frame {
            corners: DWMWCP_DEFAULT, border: DWMWA_COLOR_DEFAULT, region: None,
        });
    }

    pub(super) fn configure_frame(
        &mut self,
        window: &Window,
        config: &Borderless,
        normal: bool,
        size: &SizeInfo,
        scale: f32,
    ) -> i32 {
        let preset_radius = match config.corners {
            BorderlessCorners::Square => 0,
            BorderlessCorners::Small => 4,
            BorderlessCorners::Round => 8,
        };
        let radius = if normal {
            let radius = (f32::from(config.corner_radius.unwrap_or(preset_radius).min(128)) * scale).round();
            radius.min(size.width().min(size.height()) / 2.) as i32
        } else {
            0
        };
        let corners = match (radius, config.corner_radius, config.corners) {
            (0, _, _) | (_, Some(_), _) => DWMWCP_DONOTROUND,
            (_, _, BorderlessCorners::Round) => DWMWCP_ROUND,
            _ => DWMWCP_ROUNDSMALL,
        };
        let region = (radius > 0 && config.corner_radius.is_some()).then(|| {
            let mut bounds = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if let RawWindowHandle::Win32(handle) = window.raw_window_handle() {
                unsafe { GetWindowRect(handle.hwnd.get() as HWND, &mut bounds) };
            }
            (bounds.right - bounds.left, bounds.bottom - bounds.top, radius)
        }).filter(|&(width, height, _)| width > 0 && height > 0);
        self.apply_frame(window, Frame { corners, border: DWMWA_COLOR_NONE, region });
        radius
    }

    fn apply_frame(&mut self, window: &Window, frame: Frame) {
        if self.frame == Some(frame) {
            return;
        }
        let RawWindowHandle::Win32(handle) = window.raw_window_handle() else { return };
        let hwnd = handle.hwnd.get() as HWND;
        unsafe {
            DwmSetWindowAttribute(
                hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&frame.corners as *const i32).cast(), 4,
            );
            DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, (&frame.border as *const u32).cast(), 4);
            if self.frame.and_then(|previous| previous.region) != frame.region {
                let region = match frame.region {
                    Some((width, height, radius)) => {
                        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, 2 * radius, 2 * radius);
                        if region.is_null() {
                            return;
                        }
                        region
                    },
                    None => std::ptr::null_mut(),
                };
                // Windows owns the region after a successful call.
                if SetWindowRgn(hwnd, region, 1) == 0 {
                    if !region.is_null() {
                        DeleteObject(region);
                    }
                    return;
                }
            }
        }
        self.frame = Some(frame);
    }
}
