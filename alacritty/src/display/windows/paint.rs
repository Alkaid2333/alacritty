use unicode_width::UnicodeWidthChar;

use alacritty_terminal::index::{Column, Point};

use crate::config::UiConfig;
use crate::display::SizeInfo;
use crate::display::color::Rgb;
use crate::display::window::Window;
use crate::renderer::rects::RenderRect;
use crate::renderer::{GlyphCache, Renderer};

use super::geometry::inset;
use super::palette::{Palette, luminance};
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
        let width = size.width();
        let scale = window.scale_factor as f32;
        let mut layout = TitleLayout::for_window(window, config_frame, (width, size.height()));
        // Use available padding to make thin borders easier to grab.
        let padding = size.padding_x().min(size.padding_bottom());
        layout.grip = layout.grip.max(padding.min(layout.top_grip));
        let height = layout.height;
        let edge = layout.edge;
        if layout != self.layout.get() {
            self.layout.set(layout);
            self.hovered = None;
            self.pressed = None;
        }

        self.configure_frame(window, layout);
        if height == 0. && edge == 0. {
            return;
        }
        let backdrop =
            |x, y| renderer.background_color(&config.window.background, size, background, x, y);
        let palette = Palette::new(width, size.height(), backdrop);
        let title_base = backdrop(width * 0.5, edge + height * 0.5);
        let colors = match config_frame.gradient_mode {
            crate::config::window::GradientMode::Palette => {
                renderer.frame_palette(&config.window.background, size)
            },
            crate::config::window::GradientMode::Spatial => None,
        };
        let tint = |x, y| match (colors, title.color, title.gradient) {
            (Some(c), None, true) => super::super::frame_colors::palette_color(c, x / width) * 0.56,
            _ => palette.color(title.color, title.gradient, x, y),
        };
        let opacity = title.opacity.as_f32();
        let center = tint(width * 0.5, edge + height * 0.5);
        let blended = center * opacity + title_base * (1. - opacity);
        let fg = title.foreground.unwrap_or_else(|| {
            if luminance(blended) > 145. { Rgb::new(20, 20, 20) } else { Rgb::new(245, 245, 245) }
        });
        let mut rects = Vec::new();
        if height > 0. && width > 0. && opacity > 0. {
            let gradient = title.color.is_none() && title.gradient;
            layout.fill_title(&mut rects, 0. ..width, opacity, gradient, &tint);
        }

        let maximized = window.is_maximized();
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
                layout.fill_title(
                    &mut rects,
                    left..left + layout.button_width,
                    alpha,
                    false,
                    &|_, _| color,
                );
            }
            let icon_color = if hovered && button == CaptionButton::Close {
                Rgb::new(255, 255, 255)
            } else {
                fg
            };
            let side = (10. * scale).round().min(height / 2.).min(layout.button_width / 2.);
            let x = (left + (layout.button_width - side) / 2.).floor();
            let y = edge + ((height - side) / 2.).floor();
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
        if edge > 0. {
            let stroke =
                |x, y| match (colors, config_frame.border_color, config_frame.border_gradient) {
                    (Some(c), None, true) => {
                        super::super::frame_colors::outline_color(c, x / width, y / size.height())
                    },
                    _ => {
                        palette.color(config_frame.border_color, config_frame.border_gradient, x, y)
                    },
                };
            push_outline(
                &mut rects,
                size,
                layout.radius as i32,
                edge,
                config_frame.border_opacity.as_f32(),
                &stroke,
            );
        }
        renderer.draw_chrome(size, &glyph_cache.font_metrics(), rects);

        if title.show_title && height >= size.cell_height() {
            let available =
                (width - 2. * layout.control_margin - 6. * layout.button_width - 2. * scale)
                    .max(0.);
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
                let top = edge + ((height - size.cell_height()) / 2.).floor();
                let left = ((width - glyphs.len() as f32 * size.cell_width()) / 2.).floor();
                let title_size = size.title_row(left, top);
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
    }
}

impl TitleLayout {
    /// Keep both the tint and hover overlays inside the inner arc.
    fn fill_title(
        self,
        rects: &mut Vec<RenderRect>,
        bounds: std::ops::Range<f32>,
        alpha: f32,
        gradient: bool,
        sample: &impl Fn(f32, f32) -> Rgb,
    ) {
        let inner = (self.radius - self.edge).max(0.);
        let mut row = 0.;
        while row < self.height {
            let remaining = self.outer_height - 2. * self.edge - row;
            let cut = self.edge + inset(inner, row.min(remaining - 1.));
            let left = bounds.start.max(cut);
            let right = bounds.end.min(self.width - cut);
            let rows = if row >= inner && remaining > inner {
                (remaining - inner).min(self.height - row)
            } else {
                1.
            };
            if right > left {
                let area = [left, self.edge + row, right - left, rows];
                let fill =
                    if gradient { Gradient::Horizontal(self.width) } else { Gradient::Solid };
                push_gradient(rects, area, alpha, fill, sample);
            }
            row += rows;
        }
    }
}

enum Gradient {
    Solid,
    Horizontal(f32),
    Vertical,
}

fn push_gradient(
    rects: &mut Vec<RenderRect>,
    [x, y, width, height]: [f32; 4],
    alpha: f32,
    gradient: Gradient,
    sample: &impl Fn(f32, f32) -> Rgb,
) {
    let mut push = |left, right, top, bottom| {
        let colors =
            [sample(left, top), sample(left, bottom), sample(right, top), sample(right, bottom)];
        rects.push(
            RenderRect::new(left, top, right - left, bottom - top, colors[0], alpha)
                .with_corner_colors(colors),
        );
    };

    match gradient {
        Gradient::Solid => rects.push(RenderRect::new(x, y, width, height, sample(x, y), alpha)),
        Gradient::Horizontal(viewport) => {
            // Clip a shared grid instead of stretching it to each rounded scanline.
            let step = (viewport / 32.).ceil().max(1.);
            let mut left = x;
            let mut boundary = ((x / step).floor() + 1.) * step;
            while left < x + width {
                let right = boundary.min(x + width);
                push(left, right, y, y + height);
                left = right;
                boundary += step;
            }
        },
        Gradient::Vertical => {
            for i in 0..16 {
                push(x, x + width, y + height * i as f32 / 16., y + height * (i + 1) as f32 / 16.);
            }
        },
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
                    Gradient::Horizontal(width),
                    sample,
                );
            } else if inner > outer {
                push_gradient(
                    rects,
                    [outer, top, inner - outer, 1.],
                    alpha,
                    Gradient::Horizontal(width),
                    sample,
                );
                push_gradient(
                    rects,
                    [width - inner, top, inner - outer, 1.],
                    alpha,
                    Gradient::Horizontal(width),
                    sample,
                );
            }
        }
    }
    let band = band as f32;
    if height > 2. * band {
        for x in [0., width - thickness] {
            push_gradient(
                rects,
                [x, band, thickness, height - 2. * band],
                alpha,
                Gradient::Vertical,
                sample,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_scanlines_clip_the_same_gradient_grid() {
        let row = |cut: f32| {
            let mut rects = Vec::new();
            push_gradient(
                &mut rects,
                [cut, 0., 640. - 2. * cut, 1.],
                1.,
                Gradient::Horizontal(640.),
                &|x, _| Rgb::new(x as u8, 0, 0),
            );
            assert_eq!(rects[0].x, cut);
            let last = rects.last().unwrap();
            assert_eq!(last.x + last.width, 640. - cut);
            for pair in rects.windows(2) {
                assert_eq!(pair[0].x + pair[0].width, pair[1].x);
            }
            rects.iter().skip(1).map(|rect| rect.x).collect::<Vec<_>>()
        };
        assert_eq!(row(15.), row(2.));
        assert_eq!(row(20.), row(22.));
    }
}
