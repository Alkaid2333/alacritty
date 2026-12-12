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
use unicode_width::UnicodeWidthChar;
use winit::event::ElementState;
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::RawWindowHandle;
use winit::window::WindowId;

use alacritty_terminal::index::{Column, Point};

use crate::config::UiConfig;
use crate::config::window::{Borderless, BorderlessCorners, WindowConfig};
use crate::display::SizeInfo;
use crate::display::color::Rgb;
use crate::display::window::Window;
use crate::renderer::rects::RenderRect;
use crate::renderer::{GlyphCache, Renderer};
use crate::event::{Event, EventType};

struct DisplayNotifications {
    proxy: EventLoopProxy<Event>,
    window_id: WindowId,
    title: Rc<Cell<TitleLayout>>,
}

fn watch_display_changes(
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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TitleLayout {
    width: f32,
    height: f32,
    button_width: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Frame {
    corners: i32,
    border: u32,
    region: Option<(i32, i32, i32)>,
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
    layout: Rc<Cell<TitleLayout>>,
    frame: Option<Frame>,
    hovered: Option<CaptionButton>,
    pressed: Option<CaptionButton>,
}

impl Chrome {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, layout: Rc::default(), frame: None, hovered: None, pressed: None }
    }

    pub fn watch_display_changes(&self, window: &Window, proxy: EventLoopProxy<Event>) {
        watch_display_changes(window, proxy, self.layout.clone());
    }

    pub fn update_config(&mut self, window: &Window, config: &WindowConfig) -> bool {
        let enabled = config.borderless.enabled;
        let changed = self.enabled != enabled;
        if changed {
            self.enabled = enabled;
            self.layout.set(TitleLayout::default());
            self.hovered = None;
            self.pressed = None;
            if !enabled {
                self.apply_frame(window, Frame {
                    corners: DWMWCP_DEFAULT, border: DWMWA_COLOR_DEFAULT, region: None,
                });
            }
            window.update_decorations(config);
        }
        changed || enabled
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
        let layout = self.layout.get();
        let hovered = layout.control_at(x, y);
        let redraw = self.hovered != hovered;
        self.hovered = hovered;
        let inside_bar = (0. ..f64::from(layout.height)).contains(&y);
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
        let title = &config_frame.title_bar;
        let height = size.padding_y() - size.padding_bottom();
        let width = size.width();
        let scale = window.scale_factor as f32;
        let layout = TitleLayout {
            height,
            width,
            button_width: if title.show_buttons {
                (f32::from(title.button_width.clamp(16, 128)) * scale).round().min(width / 3.)
            } else {
                0.
            },
        };
        if layout != self.layout.get() {
            self.layout.set(layout);
            self.hovered = None;
            self.pressed = None;
        }

        let normal = !window.is_fullscreen() && !window.is_maximized();
        let radius = self.configure_frame(window, config_frame, normal, size, scale);
        let backdrop = |x, y| renderer.background_color(&config.window.background, size, background, x, y);
        let title_base = backdrop(width * 0.5, height * 0.5);
        let tint = |x, y| title.color.unwrap_or_else(|| {
            let color = if title.gradient { backdrop(x, y) } else { title_base };
            color * 0.68
        });
        let opacity = title.opacity.as_f32();
        let center = tint(width * 0.5, height * 0.5);
        let blended = center * opacity + title_base * (1. - opacity);
        let fg = title.foreground.unwrap_or_else(|| {
            if luminance(blended) > 145. {
                Rgb::new(20, 20, 20)
            } else {
                Rgb::new(245, 245, 245)
            }
        });
        let mut rects = Vec::new();
        if height > 0. && width > 0. && opacity > 0. {
            let steps = if title.color.is_none() && title.gradient { 16 } else { 1 };
            push_gradient(&mut rects, [0., 0., width, height], opacity, false, steps, &tint);
        }

        let maximized = window.is_maximized();
        for (index, button) in CaptionButton::ALL.into_iter().enumerate() {
            if layout.button_width <= 0. || height <= 0. {
                break;
            }
            let left = layout.controls_start() + index as f32 * layout.button_width;
            let hovered = self.hovered == Some(button);
            if hovered {
                let color = if button == CaptionButton::Close { title.close_hover_color } else { fg };
                let alpha = if button == CaptionButton::Close {
                    if self.pressed == Some(button) { 1. } else { 0.88 }
                } else if self.pressed == Some(button) {
                    (2. * title.button_hover_opacity.as_f32()).min(1.)
                } else {
                    title.button_hover_opacity.as_f32()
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
        if normal && config_frame.border {
            let stroke = |x, y| config_frame.border_color.unwrap_or_else(|| {
                let backdrop = if config_frame.border_gradient { backdrop(x, y) } else { title_base };
                if luminance(backdrop) < 128. {
                    backdrop * 0.65 + Rgb::new(255, 255, 255) * 0.35
                } else {
                    backdrop * 0.65
                }
            });
            let thickness = (f32::from(config_frame.border_width.min(16)) * scale).round();
            push_outline(&mut rects, size, radius, thickness, config_frame.border_opacity.as_f32(), &stroke);
        }
        renderer.draw_chrome(size, &glyph_cache.font_metrics(), rects);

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
                    Point::new(0, Column(0)), fg, center, 0., glyphs.into_iter(), &title_size,
                    glyph_cache,
                );
                renderer.resize(size);
            }
        }
    }

    fn configure_frame(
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

fn push_gradient(
    rects: &mut Vec<RenderRect>,
    [x, y, width, height]: [f32; 4],
    alpha: f32,
    vertical: bool,
    steps: usize,
    sample: &impl Fn(f32, f32) -> Rgb,
) {
    for index in 0..steps {
        let start = index as f32 / steps as f32;
        let end = (index + 1) as f32 / steps as f32;
        let (left, right, top, bottom) = if vertical {
            (x, x + width, y + start * height, y + end * height)
        } else {
            (x + start * width, x + end * width, y, y + height)
        };
        let colors = [sample(left, top), sample(left, bottom), sample(right, top), sample(right, bottom)];
        rects.push(RenderRect::new(left, top, right - left, bottom - top, colors[0], alpha)
            .with_corner_colors(colors));
    }
}

fn push_outline(
    rects: &mut Vec<RenderRect>,
    size: &SizeInfo,
    radius: i32,
    thickness: f32,
    alpha: f32,
    sample: &impl Fn(f32, f32) -> Rgb,
) {
    let (width, height) = (size.width(), size.height());
    let thickness = thickness.min((width.min(height) * 0.5).floor());
    if thickness <= 0. || alpha <= 0. {
        return;
    }
    let band = radius.max(thickness as i32);
    let inset = |radius: f32, depth: f32| {
        let distance = (radius - depth - 0.5).max(0.);
        (radius - (radius * radius - distance * distance).sqrt()).floor()
    };
    // Draw the rounded ends in scanlines and the long edges as vertical gradients.
    for row in 0..band {
        let y = row as f32;
        let outer = inset(radius as f32, y);
        let inner = if y < thickness {
            width * 0.5
        } else {
            thickness + inset((radius as f32 - thickness).max(0.), y - thickness)
        };
        for top in [y, height - y - 1.] {
            if y < thickness {
                push_gradient(rects, [outer, top, width - 2. * outer, 1.], alpha, false, 16, sample);
            } else if inner > outer {
                push_gradient(rects, [outer, top, inner - outer, 1.], alpha, false, 1, sample);
                push_gradient(rects, [width - inner, top, inner - outer, 1.], alpha, false, 1, sample);
            }
        }
    }
    let band = band as f32;
    if height > 2. * band {
        for x in [0., width - thickness] {
            push_gradient(rects, [x, band, thickness, height - 2. * band], alpha, true, 16, sample);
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
        chrome.layout.set(TitleLayout { width: 300., height: 32., button_width: 40. });
        chrome.move_pointer(290., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        chrome.move_pointer(250., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Released, true), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Released, true), (true, Some(CaptionButton::Maximize)));
    }
}
