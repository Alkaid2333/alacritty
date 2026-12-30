use std::time::Instant;

use winit::window::ResizeDirection;

use super::{FrameBackend, inset};
use crate::config::window::Borderless;
use crate::display::SizeInfo;
use crate::display::color::Rgb;
use crate::display::window::Window;
use crate::input::CLICK_THRESHOLD;
use crate::renderer::rects::RenderRect;
use crate::renderer::{GlyphCache, Renderer};

#[derive(Default)]
pub(super) struct PlatformFrame {
    width: f64,
    height: f64,
    grip: f64,
    radius: i32,
    mask: Vec<RenderRect>,
    last_click: Option<(Instant, f64, f64)>,
}

impl FrameBackend for PlatformFrame {
    fn configure(
        &mut self,
        window: &Window,
        _: &Borderless,
        radius: i32,
        size: &SizeInfo,
        normal: bool,
    ) {
        self.grip = if normal { 4. * window.scale_factor } else { 0. };
        self.update_mask(size.width(), size.height(), radius);
    }

    fn reset(&mut self, _: &Window) {
        *self = Self::default();
    }

    fn clip(&self, renderer: &mut Renderer, size: &SizeInfo, glyphs: &GlyphCache) {
        renderer.clear_corners(size, &glyphs.font_metrics(), &self.mask);
    }

    fn resize_edge(&self, x: f64, y: f64) -> Option<ResizeDirection> {
        if !(0. ..self.width).contains(&x) || !(0. ..self.height).contains(&y) {
            return None;
        }

        let horizontal = (x < self.grip, self.width - x <= self.grip);
        let vertical = (y < self.grip, self.height - y <= self.grip);
        match (horizontal, vertical) {
            ((true, _), (true, _)) => Some(ResizeDirection::NorthWest),
            ((true, _), (_, true)) => Some(ResizeDirection::SouthWest),
            ((_, true), (true, _)) => Some(ResizeDirection::NorthEast),
            ((_, true), (_, true)) => Some(ResizeDirection::SouthEast),
            ((true, _), _) => Some(ResizeDirection::West),
            ((_, true), _) => Some(ResizeDirection::East),
            (_, (true, _)) => Some(ResizeDirection::North),
            (_, (_, true)) => Some(ResizeDirection::South),
            _ => None,
        }
    }

    fn start_drag(&mut self, window: &Window, edge: Option<ResizeDirection>, (x, y): (f64, f64)) {
        if edge.is_some() {
            self.last_click = None;
        } else if self.double_click(Instant::now(), x, y, window.scale_factor) {
            window.toggle_maximized();
            return;
        }
        window.drag(edge);
    }
}

impl PlatformFrame {
    fn double_click(&mut self, now: Instant, x: f64, y: f64, scale: f64) -> bool {
        if let Some((time, px, py)) = self.last_click.take() {
            if now.duration_since(time) < CLICK_THRESHOLD && (x - px).hypot(y - py) <= 4. * scale {
                return true;
            }
        }
        self.last_click = Some((now, x, y));
        false
    }

    // Cache all four corners, including when the outline is disabled.
    fn update_mask(&mut self, width: f32, height: f32, radius: i32) {
        let geometry = (f64::from(width), f64::from(height), radius);
        if (self.width, self.height, self.radius) == geometry {
            return;
        }
        (self.width, self.height, self.radius) = geometry;
        self.mask.clear();
        for row in 0..radius {
            let cut = inset(radius as f32, row as f32);
            if cut <= 0. {
                break;
            }
            for y in [row as f32, height - row as f32 - 1.] {
                for x in [0., width - cut] {
                    self.mask.push(RenderRect::new(x, y, cut, 1., Rgb::new(0, 0, 0), 0.));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_grips_follow_edges_and_disappear_when_maximized() {
        let mut frame = PlatformFrame { grip: 6., ..Default::default() };
        frame.update_mask(600., 400., 8);
        assert_eq!(frame.resize_edge(1., 1.), Some(ResizeDirection::NorthWest));
        assert_eq!(frame.resize_edge(594., 395.), Some(ResizeDirection::SouthEast));
        assert_eq!(frame.resize_edge(20., 395.), Some(ResizeDirection::South));
        assert_eq!(frame.resize_edge(597., 15.), Some(ResizeDirection::East));
        assert_eq!(frame.resize_edge(6., 6.), None);
        assert_eq!(frame.resize_edge(-1., 1.), None);
        frame.grip = 0.;
        assert_eq!(frame.resize_edge(0., 0.), None);
    }

    #[test]
    fn corner_mask_tracks_size_and_square_mode() {
        let mut frame = PlatformFrame::default();
        frame.update_mask(600., 400., 8);
        assert!(!frame.mask.is_empty());
        assert_eq!(frame.mask.len() % 4, 0);
        frame.update_mask(300., 150., 8);
        assert!(frame.mask.iter().all(|r| r.x + r.width <= 300. && r.y + r.height <= 150.));
        frame.update_mask(300., 150., 0);
        assert!(frame.mask.is_empty());
    }

    #[test]
    fn double_click_requires_nearby_clicks_within_threshold() {
        let mut frame = PlatformFrame::default();
        let now = Instant::now();
        assert!(!frame.double_click(now, 10., 10., 1.));
        assert!(!frame.double_click(now, 20., 10., 1.));
        assert!(frame.double_click(now, 25., 10., 1.5));
        assert!(!frame.double_click(now, 25., 10., 1.5));
        assert!(!frame.double_click(now + CLICK_THRESHOLD, 25., 10., 1.5));
    }

    #[test]
    fn borderless_replaces_native_decorations_and_allows_transparent_corners() {
        let mut config = crate::config::window::WindowConfig::default();
        assert!(config.native_decorations());
        assert!(!config.needs_transparency());
        config.borderless.enabled = true;
        assert!(!config.native_decorations());
        assert!(config.needs_transparency());
        config.borderless.enabled = false;
        config.decorations = crate::config::window::Decorations::None;
        assert!(!config.native_decorations());
        assert!(!config.needs_transparency());
    }
}
