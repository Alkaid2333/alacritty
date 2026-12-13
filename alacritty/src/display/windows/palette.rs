use crate::display::color::Rgb;

pub(super) fn luminance(color: Rgb) -> f32 {
    0.2126 * f32::from(color.r) + 0.7152 * f32::from(color.g) + 0.0722 * f32::from(color.b)
}

/// Hue is measured in sixths of a turn. Saturation and value are normalized.
#[derive(Clone, Copy, Default)]
struct Hsv {
    hue: f32,
    saturation: f32,
    value: f32,
}

impl Hsv {
    fn from_rgb(color: Rgb) -> Option<Self> {
        let [r, g, b] = [color.r, color.g, color.b].map(f32::from);
        let max = r.max(g).max(b);
        let range = max - r.min(g).min(b);
        // Near-neutral pixels contribute to contrast, but their hue is unreliable.
        if range < 10. {
            return None;
        }
        let hue = if max == r {
            (g - b) / range
        } else if max == g {
            (b - r) / range + 2.
        } else {
            (r - g) / range + 4.
        };
        Some(Self { hue: hue.rem_euclid(6.), saturation: range / max, value: max / 255. })
    }

    fn neutral(lightness: f32) -> Self {
        Self { hue: 3. + lightness / 510., saturation: 0., value: lightness / 255. }
    }

    fn distance(self, other: Self) -> f32 {
        (self.hue - other.hue).abs()
            + 0.5 * (self.saturation - other.saturation).abs()
            + 0.5 * (self.value - other.value).abs()
    }

    fn mix(self, other: Self, t: f32) -> Self {
        let lerp = |a, b| a + (b - a) * t;
        Self {
            hue: lerp(self.hue, other.hue),
            saturation: lerp(self.saturation, other.saturation),
            value: lerp(self.value, other.value),
        }
    }

    fn accent(self, lightness: f32, position: f32) -> Rgb {
        let channel = |offset: f32| ((self.hue - offset + 3.).rem_euclid(6.) - 3.).abs();
        let primary = [channel(0.), channel(2.), channel(4.)].map(|d| (2. - d).clamp(0., 1.));
        let [red, green, blue] = primary;
        let [r, g, b] = if lightness < 160. {
            let luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
            let target = (lightness + 72.).max(180.) / 255.;
            let floor = 0.32 + 0.12 * (1. - self.saturation) + 0.06 * self.value;
            let white = ((target - luma) / (1. - luma)).max(floor);
            primary.map(|v| ((white + (1. - white) * v) * 255.).round() as u8)
        } else {
            // Boost blue continuously as green is limited on light backgrounds.
            let blue = blue.max(green);
            let contrast = 60. + 24. * position;
            let limit = ((lightness - contrast) / 255. - 0.2126 * red - 0.0722 * blue) / 0.7152;
            [red, green.min(limit), blue].map(|v| (v * 255.).round() as u8)
        };
        Rgb::new(r, g, b)
    }
}

#[derive(Clone, Copy, Default)]
struct Cluster {
    center: Hsv,
    count: usize,
}

/// A bounded HSV histogram keeps clustering deterministic on every redraw.
fn clusters(width: f32, height: f32, sample: impl Fn(f32, f32) -> Rgb) -> (Vec<Hsv>, f32) {
    let mut bins = [Cluster::default(); 12 * 2 * 2];
    let mut lightness = 0.;
    for row in 0..6 {
        for col in 0..12 {
            let bg = sample(width * (col as f32 + 0.5) / 12., height * (row as f32 + 0.5) / 6.);
            lightness += luminance(bg);
            let Some(mut hsv) = Hsv::from_rgb(bg) else { continue };
            // Center the red bin on zero so 359° and 1° have a red mean.
            if hsv.hue >= 5.75 {
                hsv.hue -= 6.;
            }
            let hue = (hsv.hue * 2.).round() as usize;
            let bin = &mut bins
                [hue * 4 + usize::from(hsv.saturation >= 0.5) * 2 + usize::from(hsv.value >= 0.5)];
            bin.count += 1;
            bin.center = bin.center.mix(hsv, 1. / bin.count as f32);
        }
    }
    lightness /= 72.;
    let peak = bins.iter().map(|bin| bin.count).max().unwrap_or_default();
    let mut colors: Vec<_> = bins
        .iter()
        .filter(|bin| bin.count > 0 && bin.count * 8 >= peak)
        .map(|bin| bin.center)
        .collect();
    if colors.is_empty() {
        colors.push(Hsv::neutral(lightness));
    }

    // Open the hue circle at its largest empty arc and unwrap the remaining hues.
    colors.sort_by(|a, b| {
        a.hue
            .total_cmp(&b.hue)
            .then(a.saturation.total_cmp(&b.saturation))
            .then(a.value.total_cmp(&b.value))
    });
    let mut gap = colors[0].hue + 6. - colors.last().unwrap().hue;
    let mut split = 0;
    for (i, pair) in colors.windows(2).enumerate() {
        let delta = pair[1].hue - pair[0].hue;
        if delta > gap {
            gap = delta;
            split = i + 1;
        }
    }
    for color in &mut colors[..split] {
        color.hue += 6.;
    }
    colors.rotate_left(split);
    (colors, lightness)
}

const STEPS: usize = 32;

pub(super) struct Palette {
    width: f32,
    height: f32,
    uniform: Rgb,
    stops: [Rgb; STEPS + 1],
}

impl Palette {
    pub(super) fn new(width: f32, height: f32, sample: impl Fn(f32, f32) -> Rgb) -> Self {
        let (width, height) = (width.max(1.), height.max(1.));
        let center = sample(width / 2., height / 2.);
        let level = luminance(center);
        let uniform =
            Hsv::from_rgb(center).unwrap_or_else(|| Hsv::neutral(level)).accent(level, 0.5);
        let (colors, lightness) = clusters(width, height, sample);
        // Give distant clusters more room to blend. Keep a hue sweep for solid backdrops.
        let length: f32 = colors.windows(2).map(|pair| pair[0].distance(pair[1])).sum();
        let sweep = (1.6 - (colors.last().unwrap().hue - colors[0].hue)).max(0.);
        let stops = std::array::from_fn(|i| {
            let t = i as f32 / STEPS as f32;
            let mut remaining = t * length;
            let mut color = colors[0];
            for &next in &colors[1..] {
                let distance = color.distance(next);
                if remaining < distance {
                    color = color.mix(next, remaining / distance);
                    break;
                }
                remaining -= distance;
                color = next;
            }
            color.hue += sweep * (t - 0.5);
            color.accent(lightness, t)
        });
        Self { width, height, uniform, stops }
    }

    pub(super) fn color(&self, fixed: Option<Rgb>, gradient: bool, x: f32, y: f32) -> Rgb {
        if let Some(color) = fixed {
            return color;
        }
        if !gradient {
            return self.uniform;
        }
        let t = (0.75 * x / self.width + 0.25 * y / self.height).clamp(0., 1.) * STEPS as f32;
        let index = (t as usize).min(STEPS - 1);
        let (a, b) = (self.stops[index], self.stops[index + 1]);
        let mix = |a: u8, b: u8| {
            (f32::from(a) + (f32::from(b) - f32::from(a)) * (t - index as f32)).round() as u8
        };
        Rgb::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accent(bg: Rgb, position: f32) -> Rgb {
        let palette = Palette::new(1., 1., |_, _| bg);
        palette.color(None, true, position, position)
    }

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

    #[test]
    fn shuffled_hues_and_contrast_boundaries_produce_smooth_gradients() {
        let samples = [
            Rgb::new(200, 38, 40),
            Rgb::new(0, 240, 255),
            Rgb::new(200, 40, 38),
            Rgb::new(60, 20, 240),
            Rgb::new(159, 159, 159),
            Rgb::new(160, 160, 160),
        ];
        let palette = Palette::new(1200., 600., |x, _| samples[(x as usize / 100) % samples.len()]);
        for y in [0., 4., 36., 600.] {
            let mut prev = palette.color(None, true, 0., y);
            for x in 1..=1200 {
                let next = palette.color(None, true, x as f32, y);
                assert!(
                    prev.r
                        .abs_diff(next.r)
                        .max(prev.g.abs_diff(next.g))
                        .max(prev.b.abs_diff(next.b))
                        <= 4,
                    "x={x}: {prev:?} -> {next:?}"
                );
                prev = next;
            }
        }
    }

    #[test]
    fn hue_wrap_and_achromatic_patches_do_not_split_a_red_palette() {
        let palette = Palette::new(600., 400., |x, _| match x as u32 / 200 {
            0 => Rgb::new(180, 10, 15),
            1 => Rgb::new(28, 28, 28),
            _ => Rgb::new(180, 15, 10),
        });
        for x in 0..600 {
            let c = palette.color(None, true, x as f32, 0.);
            assert!(c.r >= c.g && c.r >= c.b, "x={x}: {c:?}");
        }
    }

    #[test]
    fn clusters_follow_the_short_arc_independent_of_sample_order() {
        let colors = [Rgb::new(255, 0, 0), Rgb::new(255, 255, 0), Rgb::new(255, 0, 255)];
        for offset in 0..3 {
            let (sorted, _) = clusters(12., 6., |x, _| colors[(x as usize + offset) % 3]);
            let hues = sorted.iter().map(|c| c.hue).collect::<Vec<_>>();
            assert_eq!(hues, [5., 6., 7.]);
        }
    }

    #[test]
    fn saturation_and_value_distinguish_similar_hues() {
        let colors = [Rgb::new(240, 0, 0), Rgb::new(90, 0, 0), Rgb::new(240, 180, 180)];
        let (sorted, _) = clusters(12., 6., |x, _| colors[x as usize % 3]);
        assert_eq!(sorted.len(), 3);
        assert!(sorted[0].saturation < sorted[1].saturation);
        assert!(sorted[1].value < sorted[2].value);
    }
}
