use windows_sys::Win32::UI::WindowsAndMessaging::{
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT,
};

use crate::config::window::{Borderless, BorderlessCorners};
use crate::display::window::Window;

use super::{CaptionButton, Chrome, TitleLayout};

impl Chrome {
    pub fn insets(window: &Window, config: &Borderless, size: (f32, f32)) -> (f32, f32) {
        let layout = TitleLayout::for_window(window, config, size);
        (layout.height, layout.edge)
    }
}

/// Horizontal cut at the pixel center, shared by clipping and the outline.
pub(super) fn inset(radius: f32, row: f32) -> f32 {
    let dy = (radius - row - 0.5).max(0.);
    let cut = (radius - (radius * radius - dy * dy).sqrt()).round();
    if radius > 0. && row == 0. { cut.max(1.) } else { cut }
}

impl TitleLayout {
    pub(super) fn for_window(window: &Window, config: &Borderless, size: (f32, f32)) -> Self {
        if !config.enabled || window.is_fullscreen() {
            return Self::default();
        }
        Self::new(config, window.scale_factor as f32, size, !window.is_maximized())
    }

    fn new(
        config: &Borderless,
        scale: f32,
        (width, outer_height): (f32, f32),
        normal: bool,
    ) -> Self {
        let px = |value: u16| (f32::from(value) * scale).round();
        let half = ((width.min(outer_height) - 1.).max(0.) / 2.).floor();
        let edge =
            if normal && config.border { px(config.border_width.min(16)).min(half) } else { 0. };
        let preset = match config.corners {
            BorderlessCorners::Square => 0,
            BorderlessCorners::Small => 4,
            BorderlessCorners::Round => 8,
        };
        let inner = px(config.corner_radius.unwrap_or(preset).min(128));
        let radius = if normal && inner > 0. && half >= 1. {
            (inner + edge).min((width.min(outer_height) / 2.).floor())
        } else {
            0.
        };
        let title = &config.title_bar;
        let height = px(title.height.clamp(24, 96)).min((outer_height - 2. * edge - 1.).max(0.));
        // Keep the resize zone out of the first and last cells. The caption has
        // room for a larger grip even with a one-pixel border.
        let grip = if normal { edge.max(1.).min(half) } else { 0. };
        let top_grip = if normal { px(6).min(edge + height).max(grip).min(half) } else { 0. };
        let control_margin = edge + inset((radius - edge).max(0.), height * 0.25);
        let button_width = if title.show_buttons {
            px(title.button_width.clamp(16, 128)).min((width - 2. * control_margin).max(0.) / 3.)
        } else {
            0.
        };
        Self {
            width,
            height,
            button_width,
            outer_height,
            edge,
            radius,
            grip,
            top_grip,
            control_margin,
        }
    }

    pub(super) fn controls_start(self) -> f32 {
        self.width - self.control_margin - 3. * self.button_width
    }

    pub(super) fn control_at(self, x: f64, y: f64) -> Option<CaptionButton> {
        let start = f64::from(self.controls_start());
        if !(f64::from(self.edge)..f64::from(self.edge + self.height)).contains(&y)
            || !(start..f64::from(self.width - self.control_margin)).contains(&x)
        {
            return None;
        }
        let index = ((x - start) / f64::from(self.button_width)) as usize;
        CaptionButton::ALL.get(index).copied()
    }

    pub(super) fn hit(self, x: f32, y: f32) -> u32 {
        if !(0. ..self.width).contains(&x) || !(0. ..self.outer_height).contains(&y) {
            return HTCLIENT;
        }
        let left = x < self.width / 2.;
        let top = y < self.outer_height / 2.;
        let dx = x.min(self.width - 1. - x);
        let dy = y.min(self.outer_height - 1. - y);
        let grip = if y < self.edge + self.height { self.top_grip } else { self.grip };
        let inner = (self.radius - grip).max(0.);
        if grip > 0. && (dy < grip || dx < grip + inset(inner, dy - grip)) {
            let corner = self.radius.max(self.top_grip * 2.);
            return match (dx < corner && dy < corner, left, top) {
                (true, true, true) => HTTOPLEFT,
                (true, false, true) => HTTOPRIGHT,
                (true, true, false) => HTBOTTOMLEFT,
                (true, false, false) => HTBOTTOMRIGHT,
                (false, true, _) if dx < grip => HTLEFT,
                (false, false, _) if dx < grip => HTRIGHT,
                (false, _, true) => HTTOP,
                (false, _, false) => HTBOTTOM,
            };
        }
        if y < self.edge + self.height && self.control_at(x.into(), y.into()).is_none() {
            HTCAPTION
        } else {
            HTCLIENT
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(scale: f32, normal: bool) -> TitleLayout {
        let config = Borderless { corner_radius: Some(12), border_width: 16, ..Default::default() };
        TitleLayout::new(&config, scale, (632., 432.), normal)
    }

    #[test]
    fn thick_border_grows_outwards() {
        let frame = layout(1., true);
        assert_eq!((frame.edge, frame.radius), (16., 28.));
        assert_eq!(layout(1.25, true).radius, 35.);
        assert_eq!(frame.control_at(600., 32.), Some(CaptionButton::Close));
        assert_eq!(frame.control_at(620., 32.), None);
        assert_eq!(frame.hit(600., 32.), HTCLIENT);
        assert_eq!(frame.hit(300., 32.), HTCAPTION);
        assert_eq!(frame.hit(300., 64.), HTCLIENT);
    }

    #[test]
    fn resize_on_all_edges_and_arcs() {
        let frame = layout(1., true);
        for (x, y, expected) in [
            (9., 9., HTTOPLEFT),
            (622., 9., HTTOPRIGHT),
            (9., 422., HTBOTTOMLEFT),
            (622., 422., HTBOTTOMRIGHT),
            (300., 0., HTTOP),
            (0., 200., HTLEFT),
            (300., 431., HTBOTTOM),
            (631., 200., HTRIGHT),
        ] {
            assert_eq!(frame.hit(x, y), expected);
        }
        assert_eq!(layout(1., false).hit(0., 200.), HTCLIENT);
        assert_eq!(TitleLayout::default().hit(0., 0.), HTCLIENT);
    }

    #[test]
    fn resize_does_not_steal_grid_input() {
        let frame = TitleLayout::new(&Borderless::default(), 1., (642., 434.), true);
        for x in [1., 5., 637., 640.] {
            assert_eq!(frame.hit(x, 100.), HTCLIENT);
        }
        assert_eq!(frame.hit(320., 432.), HTCLIENT);
        assert_eq!(frame.hit(320., 433.), HTBOTTOM);
        assert_eq!(frame.hit(0., 100.), HTLEFT);
        assert_eq!(frame.hit(641., 100.), HTRIGHT);
    }

    #[test]
    fn smallest_window_keeps_visible_pixels() {
        let frame = TitleLayout::new(&Borderless::default(), 1., (2., 2.), true);
        assert!(2. * inset(frame.radius, 0.) < frame.width);
    }

    #[test]
    fn tiny_and_square_frames() {
        let cfg = Borderless { corner_radius: Some(0), border_width: 16, ..Default::default() };
        let tiny = TitleLayout::new(&cfg, 2., (10., 7.), true);
        assert_eq!(tiny.radius, 0.);
        assert!(tiny.edge * 2. + tiny.height < 7.);
        assert_eq!(TitleLayout::new(&cfg, 1., (600., 400.), true).radius, 0.);
    }
}
