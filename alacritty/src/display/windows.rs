use std::cell::Cell;
use std::io;

use log::debug;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWMWA_BORDER_COLOR,
    DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWCP_ROUNDSMALL, DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, ScreenToClient};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HTCAPTION, HTCLIENT, WM_DISPLAYCHANGE, WM_DWMCOMPOSITIONCHANGED, WM_NCDESTROY,
    WM_NCHITTEST, WM_WTSSESSION_CHANGE,
    WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT,
    WTS_SESSION_REMOTE_CONTROL,
};
use unicode_width::UnicodeWidthChar;
use winit::event::ElementState;
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::RawWindowHandle;
use winit::window::WindowId;

use alacritty_terminal::index::{Column, Point};

use crate::config::UiConfig;
use crate::config::window::{Borderless, BorderlessCorners};
use crate::display::SizeInfo;
use crate::display::color::Rgb;
use crate::display::window::Window;
use crate::renderer::rects::RenderRect;
use crate::renderer::{GlyphCache, Renderer};
use crate::event::{Event, EventType};

struct DisplayNotifications {
    proxy: EventLoopProxy<Event>,
    window_id: WindowId,
    title: Cell<TitleLayout>,
}

pub fn watch_display_changes(window: &Window, proxy: EventLoopProxy<Event>) {
    let RawWindowHandle::Win32(handle) = window.raw_window_handle() else { return };
    let hwnd = handle.hwnd.get() as HWND;
    let state = Box::into_raw(Box::new(DisplayNotifications { proxy, window_id: window.id(), title: Cell::default() }));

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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TitleLayout {
    width: f32,
    height: f32,
    button_width: f32,
}

impl TitleLayout {
    fn controls_start(self) -> f32 {
        self.width - 3. * self.button_width
    }

    fn control_at(self, x: f64, y: f64) -> Option<CaptionButton> {
        if !(0. ..f64::from(self.height)).contains(&y)
            || !(f64::from(self.controls_start())..f64::from(self.width)).contains(&x)
        {
            return None;
        }
        let index = ((x - f64::from(self.controls_start())) / f64::from(self.button_width)) as usize;
        CaptionButton::ALL.get(index).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionButton {
    Minimize,
    Maximize,
    Close,
}

impl CaptionButton {
    const ALL: [Self; 3] = [Self::Minimize, Self::Maximize, Self::Close];
}

pub struct Chrome {
    enabled: bool,
    layout: TitleLayout,
    frame: Option<(u32, u32)>,
    hovered: Option<CaptionButton>,
    pressed: Option<CaptionButton>,
}

impl Chrome {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, layout: TitleLayout::default(), frame: None, hovered: None, pressed: None }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn invalidate(&mut self) {
        self.frame = None;
    }

    pub fn height(&self, window: &Window, config: &Borderless, height: f32) -> f32 {
        if !self.enabled || window.is_fullscreen() {
            return 0.;
        }
        (f32::from(config.title_bar.height.clamp(24, 96)) * window.scale_factor as f32)
            .round()
            .min((height - 1.).max(0.))
    }

    pub fn move_pointer(&mut self, x: f64, y: f64) -> (bool, bool) {
        let hovered = self.layout.control_at(x, y);
        let redraw = self.hovered != hovered;
        self.hovered = hovered;
        let inside_bar = (0. ..f64::from(self.layout.height)).contains(&y);
        (inside_bar, redraw)
    }

    pub fn pointer_left(&mut self) -> bool {
        self.hovered.take().is_some()
    }

    pub fn mouse_input(
        &mut self,
        state: ElementState,
        left: bool,
    ) -> (bool, Option<CaptionButton>) {
        if !left {
            return (self.hovered.is_some(), None);
        }

        match state {
            ElementState::Pressed => {
                self.pressed = self.hovered;
                (self.pressed.is_some(), None)
            },
            ElementState::Released => {
                let pressed = self.pressed.take();
                let action = pressed.filter(|_| pressed == self.hovered);
                (pressed.is_some(), action)
            },
        }
    }

    pub fn draw(
        &mut self,
        window: &Window,
        config: &UiConfig,
        size: &SizeInfo,
        renderer: &mut Renderer,
        glyph_cache: &mut GlyphCache,
        background: Rgb,
    ) {
        if !self.enabled {
            return;
        }

        let config_frame = &config.window.borderless;
        let height = size.padding_y() - size.padding_bottom();
        let width = size.width();
        let scale = window.scale_factor as f32;
        let layout = TitleLayout {
            height,
            width,
            button_width: (46. * scale).round().min(width / 3.),
        };
        if layout != self.layout {
            self.layout = layout;
            self.hovered = None;
            self.pressed = None;
            if let RawWindowHandle::Win32(handle) = window.raw_window_handle() {
                let mut data = 0;
                unsafe {
                    if GetWindowSubclass(handle.hwnd.get() as HWND, Some(display_changed), 0, &mut data) != 0 {
                        (*(data as *const DisplayNotifications)).title.set(layout);
                    }
                }
            }
        }

        let backdrop = renderer.background_color(&config.window.background, background);
        let stroke = config_frame.border_color.unwrap_or_else(|| {
            if luminance(backdrop) < 128. {
                backdrop * 0.70 + Rgb::new(255, 255, 255) * 0.30
            } else {
                backdrop * 0.70
            }
        });
        self.apply_frame(window, config_frame, stroke);
        if height <= 0. || width <= 0. {
            return;
        }

        let title = &config_frame.title_bar;
        let tint = title.color.unwrap_or(backdrop * 0.58);
        let opacity = title.opacity.as_f32();
        let blended = tint * opacity + backdrop * (1. - opacity);
        let fg = title.foreground.unwrap_or_else(|| {
            if luminance(blended) > 145. {
                Rgb::new(20, 20, 20)
            } else {
                Rgb::new(245, 245, 245)
            }
        });
        let mut rects = Vec::with_capacity(32);
        rects.push(RenderRect::new(0., 0., width, height, tint, opacity));

        let maximized = window.is_maximized();
        for (index, button) in CaptionButton::ALL.into_iter().enumerate() {
            let left = layout.controls_start() + index as f32 * layout.button_width;
            let hovered = self.hovered == Some(button);
            if hovered {
                let color = if button == CaptionButton::Close { Rgb::new(188, 41, 53) } else { fg };
                let alpha = if button == CaptionButton::Close {
                    if self.pressed == Some(button) { 1. } else { 0.88 }
                } else if self.pressed == Some(button) {
                    0.26
                } else {
                    0.13
                };
                rects.push(RenderRect::new(left, 0., layout.button_width, height, color, alpha));
            }
            let icon_color = if hovered && button == CaptionButton::Close {
                Rgb::new(255, 255, 255)
            } else {
                fg
            };
            let side = (10. * scale).round().min(height / 2.).min(layout.button_width / 2.);
            let x = (left + (layout.button_width - side) / 2.).floor();
            let y = ((height - side) / 2.).floor();
            let line = scale.round().max(1.);
            if side < 4. * line {
                continue;
            }
            let mut rect = |x, y, width, height| {
                rects.push(RenderRect::new(x, y, width, height, icon_color, 1.));
            };
            match button {
                CaptionButton::Minimize => rect(x, y + side - line, side, line),
                CaptionButton::Maximize => {
                    let offset = if maximized { 2. * line } else { 0. };
                    let edge = side - offset;
                    let front = y + offset;
                    rect(x, front, edge, line);
                    rect(x, front + edge - line, edge, line);
                    rect(x, front + line, line, edge - 2. * line);
                    rect(x + edge - line, front + line, line, edge - 2. * line);
                    if maximized {
                        rect(x + offset, y, edge, line);
                        rect(x + side - line, y + line, line, edge - line);
                    }
                },
                CaptionButton::Close => {
                    let steps = (side / line).round() as usize;
                    for step in 0..steps {
                        let delta = (step as f32 * side / steps as f32).round();
                        rect(x + delta, y + delta, line, line);
                        rect(x + side - delta - line, y + delta, line, line);
                    }
                },
            }
        }
        renderer.draw_rects(size, &glyph_cache.font_metrics(), rects);

        if title.show_title && height >= size.cell_height() {
            let available = (width - 6. * layout.button_width - 2. * scale).max(0.);
            let max_columns = (available / size.cell_width()) as usize;
            let mut columns = 0;
            let text = window.title().chars().filter(|c| !c.is_control()).take_while(|c| {
                columns += c.width().unwrap_or(0).max(1);
                columns <= max_columns
            });
            let mut glyphs = Vec::new();
            for character in text {
                glyphs.push(character);
                if character.width() == Some(2) {
                    glyphs.push(' ');
                }
            }

            if !glyphs.is_empty() {
                let top = ((height - size.cell_height()) / 2.).floor();
                let left = ((width - glyphs.len() as f32 * size.cell_width()) / 2.).floor();
                let title_size = SizeInfo {
                    padding_x: left,
                    padding_y: top,
                    padding_bottom: size.height() - top - size.cell_height(),
                    ..*size
                };
                renderer.resize(&title_size);
                renderer.draw_string_with_alpha(
                    Point::new(0, Column(0)), fg, tint, 0., glyphs.into_iter(), &title_size,
                    glyph_cache,
                );
                renderer.resize(size);
            }
        }
    }

    fn apply_frame(&mut self, window: &Window, config: &Borderless, stroke: Rgb) {
        let normal = !window.is_fullscreen() && !window.is_maximized();
        let corners = match (config.corners, normal) {
            (_, false) | (BorderlessCorners::Square, _) => DWMWCP_DONOTROUND,
            (BorderlessCorners::Round, _) => DWMWCP_ROUND,
            (BorderlessCorners::Small, _) => DWMWCP_ROUNDSMALL,
        };
        let border = if normal && config.border {
            u32::from(stroke.r) | (u32::from(stroke.g) << 8) | (u32::from(stroke.b) << 16)
        } else {
            DWMWA_COLOR_NONE
        };
        if self.frame.replace((corners as u32, border)) == Some((corners as u32, border)) {
            return;
        }
        let RawWindowHandle::Win32(handle) = window.raw_window_handle() else { return };
        let hwnd = handle.hwnd.get() as HWND;
        unsafe {
            DwmSetWindowAttribute(
                hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&corners as *const i32).cast(), 4,
            );
            DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, (&border as *const u32).cast(), 4);
        }
    }
}

fn luminance(color: Rgb) -> f32 {
    0.2126 * f32::from(color.r) + 0.7152 * f32::from(color.g) + 0.0722 * f32::from(color.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_controls_follow_the_right_edge() {
        let layout = TitleLayout { width: 600., height: 32., button_width: 46. };
        assert_eq!(layout.control_at(461., 1.), None);
        assert_eq!(layout.control_at(462., 1.), Some(CaptionButton::Minimize));
        assert_eq!(layout.control_at(508., 1.), Some(CaptionButton::Maximize));
        assert_eq!(layout.control_at(554., 1.), Some(CaptionButton::Close));
        assert_eq!(layout.control_at(599., 32.), None);
        assert_eq!(layout.control_at(600., 1.), None);
    }

    #[test]
    fn caption_click_requires_press_and_release_on_the_same_control() {
        let mut chrome = Chrome::new(true);
        chrome.layout = TitleLayout { width: 300., height: 32., button_width: 40. };
        chrome.move_pointer(290., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        chrome.move_pointer(250., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Released, true), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Released, true), (true, Some(CaptionButton::Maximize)));
    }
}
