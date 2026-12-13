use crate::display::color::Rgb;

pub(super) fn luminance(color: Rgb) -> f32 {
    0.2126 * f32::from(color.r) + 0.7152 * f32::from(color.g) + 0.0722 * f32::from(color.b)
}

/// Rotate the sampled hue across the window. A cool hue anchors achromatic samples.
/// Keep the brightest channel fully lit and separate perceived brightness from the backdrop.
fn accent(bg: Rgb, position: f32) -> Rgb {
    let [r, g, b] = [bg.r, bg.g, bg.b].map(f32::from);
    let max = r.max(g).max(b);
    let range = max - r.min(g).min(b);
    let lightness = luminance(bg);
    let hue = if range < 10. {
        3. + lightness / 510.
    } else if max == r {
        (g - b) / range
    } else if max == g {
        (b - r) / range + 2.
    } else {
        (r - g) / range + 4.
    };
    let hue = hue + (position - 0.5) * 1.6;
    let channel = |offset: f32| ((hue - offset + 3.).rem_euclid(6.) - 3.).abs();
    let primary = [channel(0.), channel(2.), channel(4.)].map(|d| (2. - d).clamp(0., 1.));
    let [red, green, blue] = primary;
    let luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    let [r, g, b] = if lightness < 160. {
        let target = (lightness + 72.).max(180.) / 255.;
        let white = ((target - luma) / (1. - luma)).max(0.32);
        primary.map(|v| ((white + (1. - white) * v) * 255.).round() as u8)
    } else {
        // Limit green on light backgrounds where a bright yellow would disappear.
        let blue = if green == 1. { 1. } else { blue };
        // Vary the contrast as well as hue so clipped greens still form a gradient.
        let contrast = 60. + 24. * position;
        let limit = ((lightness - contrast) / 255. - 0.2126 * red - 0.0722 * blue) / 0.7152;
        [red, green.min(limit), blue].map(|v| (v * 255.).round() as u8)
    };
    Rgb::new(r, g, b)
}

pub(super) struct Palette<F> {
    width: f32,
    height: f32,
    sample: F,
}

impl<F: Fn(f32, f32) -> Rgb> Palette<F> {
    pub(super) fn new(width: f32, height: f32, sample: F) -> Self {
        Self { width: width.max(1.), height: height.max(1.), sample }
    }

    pub(super) fn color(&self, fixed: Option<Rgb>, gradient: bool, x: f32, y: f32) -> Rgb {
        if let Some(color) = fixed {
            return color;
        }
        let (x, y) = if gradient { (x, y) } else { (self.width / 2., self.height / 2.) };
        accent((self.sample)(x, y), 0.75 * x / self.width + 0.25 * y / self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bright_accents_on_solid_backgrounds() {
        for level in 0..=255 {
            let bg = Rgb::new(level, level, level);
            let left = accent(bg, 0.);
            let right = accent(bg, 1.);
            assert_ne!(left, right);
            for color in [left, right] {
                assert!(color.r.max(color.g).max(color.b) >= 240);
                assert!((luminance(color) - f32::from(level)).abs() >= 55.);
            }
        }
        assert_ne!(accent(Rgb::new(200, 0, 0), 0.), accent(Rgb::new(0, 200, 0), 0.));
    }

    #[test]
    fn vivid_backgrounds_keep_a_gradient_on_every_edge() {
        for bg in [Rgb::new(255, 255, 0), Rgb::new(0, 255, 0), Rgb::new(0, 255, 255)] {
            let palette = Palette::new(600., 400., |_, _| bg);
            for x in [0., 600.] {
                assert_ne!(
                    palette.color(None, true, x, 0.),
                    palette.color(None, true, x, 400.),
                    "{bg:?}"
                );
            }
        }
    }

    #[test]
    fn explicit_color_and_uniform_mode_take_precedence() {
        let palette = Palette::new(600., 400., |x, _| Rgb::new(x as u8, 0, 0));
        let fixed = Rgb::new(12, 34, 56);
        assert_eq!(palette.color(Some(fixed), true, 0., 0.), fixed);
        assert_eq!(palette.color(None, false, 0., 0.), palette.color(None, false, 600., 0.));
    }
}
