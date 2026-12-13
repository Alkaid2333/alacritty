use std::cell::Cell;
use std::io;
use std::rc::Rc;

use log::debug;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT,
    DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND,
    DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, HRGN, RGN_OR, ScreenToClient, SetRectRgn, SetWindowRgn,
};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HTCLIENT, WM_DISPLAYCHANGE, WM_DWMCOMPOSITIONCHANGED, WM_NCDESTROY, WM_NCHITTEST,
    WM_WTSSESSION_CHANGE, WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT,
    WTS_REMOTE_DISCONNECT, WTS_SESSION_REMOTE_CONTROL,
};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::RawWindowHandle;
use winit::window::WindowId;

use super::geometry::inset;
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
    let state =
        Box::into_raw(Box::new(DisplayNotifications { proxy, window_id: window.id(), title }));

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
            if ScreenToClient(hwnd, &mut point) != 0 {
                return layout.hit(point.x as f32, point.y as f32) as LRESULT;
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
        self.apply_frame(
            window,
            Frame { corners: DWMWCP_DEFAULT, border: DWMWA_COLOR_DEFAULT, region: None },
        );
    }

    pub(super) fn configure_frame(&mut self, window: &Window, layout: TitleLayout) {
        let region = (layout.radius > 0.).then_some((
            layout.width as i32,
            layout.outer_height as i32,
            layout.radius as i32,
        ));
        self.apply_frame(
            window,
            Frame { corners: DWMWCP_DONOTROUND, border: DWMWA_COLOR_NONE, region },
        );
    }

    fn apply_frame(&mut self, window: &Window, frame: Frame) {
        if self.frame == Some(frame) {
            return;
        }
        let RawWindowHandle::Win32(handle) = window.raw_window_handle() else { return };
        let hwnd = handle.hwnd.get() as HWND;
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&frame.corners as *const i32).cast(),
                4,
            );
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&frame.border as *const u32).cast(),
                4,
            );
            if self.frame.and_then(|previous| previous.region) != frame.region {
                let region = match frame.region {
                    Some((width, height, radius)) => {
                        let region = rounded_region(width, height, radius);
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

/// Use the same pixel coverage as the renderer, even for a one-pixel ring.
fn rounded_region(width: i32, height: i32, radius: i32) -> HRGN {
    unsafe {
        let region = CreateRectRgn(0, radius, width, height - radius);
        if region.is_null() {
            return region;
        }
        let strip = CreateRectRgn(0, 0, 0, 0);
        if strip.is_null() {
            DeleteObject(region);
            return strip;
        }
        for row in 0..radius {
            let cut = inset(radius as f32, row as f32) as i32;
            for y in [row, height - row - 1] {
                if SetRectRgn(strip, cut, y, width - cut, y + 1) == 0
                    || CombineRgn(region, region, strip, RGN_OR) == 0
                {
                    DeleteObject(strip);
                    DeleteObject(region);
                    return std::ptr::null_mut();
                }
            }
        }
        DeleteObject(strip);
        region
    }
}
