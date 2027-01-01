use crate::display::color::Rgb;
pub(super) fn palette_color(colors: &[[u8; 3]], position: f32) -> Rgb {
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
pub(super) fn outline_color(colors: &[[u8; 3]], u: f32, v: f32) -> Rgb {
    palette_color(colors, u * (1. - v) + (1. - u) * v)
}
