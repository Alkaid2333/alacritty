use std::io;

use log::debug;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow,
};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    WM_DISPLAYCHANGE, WM_DWMCOMPOSITIONCHANGED, WM_NCDESTROY, WM_WTSSESSION_CHANGE,
    WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT,
    WTS_SESSION_REMOTE_CONTROL,
};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::RawWindowHandle;
use winit::window::WindowId;

use crate::display::window::Window;
use crate::event::{Event, EventType};

struct DisplayNotifications {
    proxy: EventLoopProxy<Event>,
    window_id: WindowId,
}

pub fn watch_display_changes(window: &Window, proxy: EventLoopProxy<Event>) {
    let RawWindowHandle::Win32(handle) = window.raw_window_handle() else { return };
    let hwnd = handle.hwnd.get() as HWND;
    let state = Box::into_raw(Box::new(DisplayNotifications { proxy, window_id: window.id() }));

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
        DefSubclassProc(hwnd, message, wparam, lparam)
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
