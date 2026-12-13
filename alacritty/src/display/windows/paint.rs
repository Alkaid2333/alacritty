use unicode_width::UnicodeWidthChar;

use alacritty_terminal::index::{Column, Point};

use crate::config::UiConfig;
use crate::display::SizeInfo;
use crate::display::color::Rgb;
use crate::display::window::Window;
use crate::renderer::rects::RenderRect;
use crate::renderer::{GlyphCache, Renderer};

use super::{CaptionButton, Chrome, TitleLayout};

impl Chrome {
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
                let title_size = size.title_row(left, top);
                renderer.resize(&title_size);
                renderer.draw_string_with_alpha(
                    Point::new(0, Column(0)), fg, center, 0., glyphs.into_iter(), &title_size,
                    glyph_cache,
                );
                renderer.resize(size);
            }
        }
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
