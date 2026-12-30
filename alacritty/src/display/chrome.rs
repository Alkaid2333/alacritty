use std::cell::Cell;
use std::rc::Rc;

use unicode_width::UnicodeWidthChar;
use winit::event::{ElementState, MouseButton};
use winit::window::{CursorIcon, ResizeDirection};

use alacritty_terminal::index::{Column, Point};

use crate::config::UiConfig;
use crate::config::window::{Borderless, BorderlessCorners, GradientMode, WindowConfig};
use crate::display::SizeInfo;
use crate::display::color::Rgb;
use crate::display::window::Window;
use crate::renderer::rects::RenderRect;
use crate::renderer::{GlyphCache, Renderer};

#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
use windows::PlatformFrame;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::PlatformFrame;

/// Platform-specific window shaping and pointer actions. Windows handles move and
/// resize through WM_NCHITTEST, while Linux requires the current pointer serial.
trait FrameBackend: Default {
    fn configure(
        &mut self,
        window: &Window,
        config: &Borderless,
        radius: i32,
        size: &SizeInfo,
        normal: bool,
    );
    fn reset(&mut self, window: &Window);

    fn resize_edge(&self, _x: f64, _y: f64) -> Option<ResizeDirection> {
        None
    }

    fn start_drag(
        &mut self,
        _window: &Window,
        _edge: Option<ResizeDirection>,
        _position: (f64, f64),
    ) {
    }

    fn clip(&self, _renderer: &mut Renderer, _size: &SizeInfo, _glyphs: &GlyphCache) {}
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
        let index =
            ((x - f64::from(self.controls_start())) / f64::from(self.button_width)) as usize;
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
    frame: PlatformFrame,
    pointer: Option<(f64, f64)>,
    hovered: Option<CaptionButton>,
    pressed: Option<CaptionButton>,
    captured: Vec<MouseButton>,
}

impl Chrome {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            layout: Rc::default(),
            frame: PlatformFrame::default(),
            pointer: None,
            hovered: None,
            pressed: None,
            captured: Vec::new(),
        }
    }

    pub fn update_config(&mut self, window: &Window, config: &WindowConfig) -> bool {
        let enabled = config.borderless.enabled;
        let changed = self.enabled != enabled;
        if changed {
            self.enabled = enabled;
            self.layout.set(TitleLayout::default());
            self.pointer = None;
            self.hovered = None;
            self.pressed = None;
            if !enabled {
                self.frame.reset(window);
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

    pub fn move_pointer(&mut self, x: f64, y: f64) -> (Option<CursorIcon>, bool) {
        if !self.enabled {
            return (None, false);
        }
        let layout = self.layout.get();
        let edge = self.frame.resize_edge(x, y);
        let hovered = layout.control_at(x, y).filter(|_| edge.is_none());
        let redraw = self.hovered != hovered;
        self.hovered = hovered;
        let inside_bar = (0. ..f64::from(layout.height)).contains(&y);
        let cursor = edge.map(CursorIcon::from).or(inside_bar.then_some(CursorIcon::Default));
        self.pointer = cursor.map(|_| (x, y));
        (cursor, redraw)
    }

    pub fn pointer_left(&mut self) -> bool {
        self.pointer = None;
        self.hovered.take().is_some()
    }

    pub fn contains_pointer(&self) -> bool {
        self.pointer.is_some()
    }

    pub fn start_drag(&mut self, window: &Window) {
        if let Some((x, y)) = self.pointer.filter(|_| self.hovered.is_none()) {
            self.frame.start_drag(window, self.frame.resize_edge(x, y), (x, y));
        }
    }

    pub fn mouse_input(
        &mut self,
        state: ElementState,
        button: MouseButton,
    ) -> (bool, Option<CaptionButton>) {
        // Release belongs to the surface where the press started, even after a drag.
        match state {
            ElementState::Pressed if !self.contains_pointer() => {
                self.captured.retain(|b| *b != button);
                return (false, None);
            },
            ElementState::Pressed => {
                if !self.captured.contains(&button) {
                    self.captured.push(button);
                }
            },
            ElementState::Released => {
                let Some(index) = self.captured.iter().position(|b| *b == button) else {
                    return (false, None);
                };
                self.captured.swap_remove(index);
            },
        }
        if button != MouseButton::Left {
            return (true, None);
        }

        match state {
            ElementState::Pressed => {
                self.pressed = self.hovered;
                (true, None)
            },
            ElementState::Released => {
                let pressed = self.pressed.take();
                let action = pressed.filter(|_| pressed == self.hovered);
                (true, action)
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
            self.pointer = None;
            self.hovered = None;
            self.pressed = None;
        }

        let maximized = window.is_maximized();
        let normal = !window.is_fullscreen() && !maximized;
        let radius = self.configure_frame(window, config_frame, normal, size, scale);
        if height == 0. && !normal {
            return;
        }
        let backdrop =
            |x, y| renderer.background_color(&config.window.background, size, background, x, y);
        let title_base = backdrop(width * 0.5, height * 0.5);
        let palette = match config_frame.gradient_mode {
            GradientMode::Palette => renderer.frame_palette(&config.window.background, size),
            GradientMode::Spatial => None,
        };
        let tint = |x, y| {
            title.color.unwrap_or_else(|| {
                if !title.gradient {
                    return title_base * 0.68;
                }
                match palette {
                    Some(colors) => palette_color(colors, x / width) * 0.56,
                    None => backdrop(x, y) * 0.68,
                }
            })
        };
        let opacity = title.opacity.as_f32();
        let center = tint(width * 0.5, height * 0.5);
        let blended = center * opacity + title_base * (1. - opacity);
        let fg = title.foreground.unwrap_or_else(|| {
            if luminance(blended) > 145. { Rgb::new(20, 20, 20) } else { Rgb::new(245, 245, 245) }
        });
        let mut rects = Vec::new();
        if height > 0. && width > 0. && opacity > 0. {
            let steps = if title.color.is_none() && title.gradient {
                palette.map_or(16, |colors| colors.len() - 1)
            } else {
                1
            };
            push_gradient(&mut rects, [0., 0., width, height], opacity, false, steps, &tint);
        }

        for (index, button) in CaptionButton::ALL.into_iter().enumerate() {
            if layout.button_width <= 0. || height <= 0. {
                break;
            }
            let left = layout.controls_start() + index as f32 * layout.button_width;
            let hovered = self.hovered == Some(button);
            if hovered {
                let color =
                    if button == CaptionButton::Close { title.close_hover_color } else { fg };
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
            let stroke = |x, y| {
                config_frame.border_color.unwrap_or_else(|| {
                    if let (true, Some(colors)) = (config_frame.border_gradient, palette) {
                        return outline_color(colors, x / width, y / size.height());
                    }
                    let backdrop =
                        if config_frame.border_gradient { backdrop(x, y) } else { title_base };
                    if luminance(backdrop) < 128. {
                        backdrop * 0.65 + Rgb::new(255, 255, 255) * 0.35
                    } else {
                        backdrop * 0.65
                    }
                })
            };
            let thickness = (f32::from(config_frame.border_width.min(16)) * scale).round();
            push_outline(
                &mut rects,
                size,
                radius,
                thickness,
                config_frame.border_opacity.as_f32(),
                &stroke,
            );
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
                    Point::new(0, Column(0)),
                    fg,
                    center,
                    0.,
                    glyphs.into_iter(),
                    &title_size,
                    glyph_cache,
                );
                renderer.resize(size);
            }
        }
        self.frame.clip(renderer, size, glyph_cache);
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
            let radius =
                (f32::from(config.corner_radius.unwrap_or(preset_radius).min(128)) * scale).round();
            radius.min(size.width().min(size.height()) / 2.) as i32
        } else {
            0
        };
        self.frame.configure(window, config, radius, size, normal);
        radius
    }
}

fn palette_color(colors: &[[u8; 3]], position: f32) -> Rgb {
    let last = colors.len() - 1;
    let t = position.clamp(0., 1.) * last as f32;
    let left = colors[t as usize];
    let right = colors[(t as usize + 1).min(last)];
    let [r, g, b] = std::array::from_fn(|i| {
        (f32::from(left[i]) * (1. - t.fract()) + f32::from(right[i]) * t.fract()).round() as u8
    });
    Rgb::new(r, g, b)
}

// Reverse alternate edges so each corner joins the same palette endpoint.
fn outline_color(colors: &[[u8; 3]], u: f32, v: f32) -> Rgb {
    palette_color(colors, u * (1. - v) + (1. - u) * v)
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
        let colors =
            [sample(left, top), sample(left, bottom), sample(right, top), sample(right, bottom)];
        rects.push(
            RenderRect::new(left, top, right - left, bottom - top, colors[0], alpha)
                .with_corner_colors(colors),
        );
    }
}

fn inset(radius: f32, depth: f32) -> f32 {
    let distance = (radius - depth - 0.5).max(0.);
    (radius - (radius * radius - distance * distance).sqrt()).floor()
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
                push_gradient(
                    rects,
                    [outer, top, width - 2. * outer, 1.],
                    alpha,
                    false,
                    16,
                    sample,
                );
            } else if inner > outer {
                push_gradient(rects, [outer, top, inner - outer, 1.], alpha, false, 1, sample);
                push_gradient(
                    rects,
                    [width - inner, top, inner - outer, 1.],
                    alpha,
                    false,
                    1,
                    sample,
                );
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
    fn palette_interpolates_and_meets_at_all_four_corners() {
        let colors = [[0, 40, 200], [240, 120, 0]];
        let start = Rgb::new(0, 40, 200);
        let end = Rgb::new(240, 120, 0);
        assert_eq!(palette_color(&colors, 0.5), Rgb::new(120, 80, 100));
        assert_eq!(outline_color(&colors, 0., 0.), start);
        assert_eq!(outline_color(&colors, 1., 0.), end);
        assert_eq!(outline_color(&colors, 1., 1.), start);
        assert_eq!(outline_color(&colors, 0., 1.), end);
        for t in [0.25, 0.5, 0.75] {
            let color = palette_color(&colors, t);
            assert_eq!(outline_color(&colors, t, 0.), color);
            assert_eq!(outline_color(&colors, 0., t), color);
            assert_eq!(outline_color(&colors, 1. - t, 1.), color);
            assert_eq!(outline_color(&colors, 1., 1. - t), color);
        }
    }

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
        assert_eq!(chrome.mouse_input(ElementState::Pressed, MouseButton::Left), (true, None));
        chrome.move_pointer(250., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Released, MouseButton::Left), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Pressed, MouseButton::Left), (true, None));
        assert_eq!(
            chrome.mouse_input(ElementState::Released, MouseButton::Left),
            (true, Some(CaptionButton::Maximize))
        );
    }

    #[test]
    fn release_follows_press_across_title_boundary() {
        let mut chrome = Chrome::new(true);
        chrome.layout.set(TitleLayout { width: 300., height: 32., button_width: 40. });
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            chrome.move_pointer(290., 16.);
            assert!(chrome.mouse_input(ElementState::Pressed, button).0);
            chrome.move_pointer(200., 60.);
            assert_eq!(chrome.mouse_input(ElementState::Released, button), (true, None));
            assert!(!chrome.mouse_input(ElementState::Pressed, button).0);
            chrome.move_pointer(290., 16.);
            assert_eq!(chrome.mouse_input(ElementState::Released, button), (false, None));
        }
    }

    #[test]
    fn title_does_not_shrink_grid_or_shift_bottom_padding() {
        let grid = SizeInfo::new(803., 607., 10., 20., 3., 4., true);
        let framed = grid.with_title_bar(40.);
        assert_eq!(framed.screen_lines, grid.screen_lines);
        assert_eq!(framed.columns, grid.columns);
        assert_eq!(framed.height(), grid.height() + 40.);
        assert_eq!(framed.padding_y(), grid.padding_y() + 40.);
        assert_eq!(framed.padding_bottom(), grid.padding_bottom());
    }
}
