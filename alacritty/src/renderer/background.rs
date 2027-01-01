use std::error::Error;
use std::fs::File;
use std::io::BufReader;
use std::mem;
use std::path::{Path, PathBuf};
use std::ptr;

use log::warn;

use crate::config::window::{Background, BackgroundEffect, BackgroundFit};
use crate::display::SizeInfo;
use crate::display::color::Rgb;
use crate::gl;
use crate::gl::types::{GLint, GLuint};
use crate::logging::LOG_TARGET_CONFIG;
use crate::renderer::shader::{ShaderError, ShaderProgram, ShaderVersion};

#[cfg(any(windows, target_os = "linux"))]
mod samples;

#[cfg(any(windows, target_os = "linux"))]
use self::samples::Samples;

const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct BackgroundRenderer {
    path: Option<PathBuf>,
    image: Option<Image>,
    pipeline: Option<Pipeline>,
    invalidated: bool,
}

impl BackgroundRenderer {
    #[cfg(any(windows, target_os = "linux"))]
    pub fn frame_palette(&self, config: &Background, size: &SizeInfo) -> Option<&[[u8; 3]]> {
        let image = self.image.as_ref()?;
        let viewport = (size.width(), size.height());
        let bounds = BackgroundBounds::new(config, viewport, (image.width, image.height));
        if self.pipeline.is_none() || config.opacity.as_f32() == 0. || !bounds.visible(viewport) {
            return None;
        }
        image.samples.palette()
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn sample_color(
        &self,
        config: &Background,
        size: &SizeInfo,
        base: Rgb,
        x: f32,
        y: f32,
    ) -> Rgb {
        let Some(image) = self.image.as_ref().filter(|_| self.pipeline.is_some()) else {
            return base;
        };
        let Mask { dim, tint, .. } = Mask::new(config);
        let opacity = config.opacity.as_f32();
        let viewport = (size.width(), size.height());
        let bounds = BackgroundBounds::new(config, viewport, (image.width, image.height));
        let Some(sample) = bounds.frame_sample(&image.samples, viewport, x, y) else {
            return base;
        };
        let alpha = sample[3] / 255.;
        let blend = |index: usize, component: u8| {
            let base = f32::from(component);
            let image = sample[index] * (1. - dim) * (1. - tint) + base * alpha * tint;
            (image * opacity + base * (1. - alpha * opacity)).round() as u8
        };
        Rgb::new(blend(0, base.r), blend(1, base.g), blend(2, base.b))
    }

    pub fn invalidate(&mut self) {
        self.invalidated = true;
    }

    pub fn draw(
        &mut self,
        config: &Background,
        size: &SizeInfo,
        color: Rgb,
        version: ShaderVersion,
    ) -> bool {
        let path = config.path.as_deref().filter(|path| !path.as_os_str().is_empty());
        if mem::take(&mut self.invalidated) || self.path.as_deref() != path {
            self.path = path.map(Path::to_path_buf);
            self.image = None;
            if let Some(path) = path {
                match Image::load(path) {
                    Ok(image) => self.image = Some(image),
                    Err(err) => warn!(target: LOG_TARGET_CONFIG, "Background {path:?}: {err}"),
                }
                if self.image.is_some() && self.pipeline.is_none() {
                    match Pipeline::new(version) {
                        Ok(pipeline) => self.pipeline = Some(pipeline),
                        Err(err) => warn!(target: LOG_TARGET_CONFIG, "Background shader: {err}"),
                    }
                }
            }
        }

        if let (Some(image), Some(pipeline)) = (&self.image, &self.pipeline) {
            pipeline.draw(image, config, size, color);
            true
        } else {
            false
        }
    }
}

#[derive(Debug)]
struct Image {
    texture: GLuint,
    #[cfg(any(windows, target_os = "linux"))]
    samples: Samples,
    width: f32,
    height: f32,
}

impl Image {
    fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let mut max_texture_size = 0;
        unsafe { gl::GetIntegerv(gl::MAX_TEXTURE_SIZE, &mut max_texture_size) };

        let file = File::open(path)?;
        #[cfg(any(windows, target_os = "linux"))]
        let cache = samples::Cache::new(path, &file);
        let file = BufReader::new(file);
        let mut decoder =
            png::Decoder::new_with_limits(file, png::Limits { bytes: MAX_IMAGE_BYTES });
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info()?;
        let (width, height) = reader.info().size();
        let pixel_count = u64::from(width) * u64::from(height);
        if max_texture_size <= 0
            || width > max_texture_size as u32
            || height > max_texture_size as u32
            || pixel_count > (MAX_IMAGE_BYTES / 4) as u64
        {
            return Err("image exceeds the texture size or decoded pixel limit".into());
        }

        let mut pixels = vec![0; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut pixels)?;
        let mut rgba = Vec::with_capacity(frame.width as usize * frame.height as usize * 4);
        let channels = frame.color_type.samples();
        for pixel in pixels[..frame.buffer_size()].chunks_exact(channels) {
            let (r, g, b, a) = match *pixel {
                [l] => (l, l, l, 255),
                [l, a] => (l, l, l, a),
                [r, g, b] => (r, g, b, 255),
                [r, g, b, a] => (r, g, b, a),
                _ => unreachable!(),
            };

            // Premultiply before texture filtering to avoid fringes around transparent pixels.
            let premultiply =
                |component: u8| ((u16::from(component) * u16::from(a) + 127) / 255) as u8;
            rgba.extend_from_slice(&[premultiply(r), premultiply(g), premultiply(b), a]);
        }

        #[cfg(any(windows, target_os = "linux"))]
        let samples = Samples::load(cache, &rgba, frame.width as usize, frame.height as usize);
        let mut image = Self {
            texture: 0,
            width: frame.width as f32,
            height: frame.height as f32,
            #[cfg(any(windows, target_os = "linux"))]
            samples,
        };
        unsafe {
            let mut binding = 0;
            gl::GetIntegerv(gl::TEXTURE_BINDING_2D, &mut binding);
            gl::GenTextures(1, &mut image.texture);
            gl::BindTexture(gl::TEXTURE_2D, image.texture);
            for parameter in [gl::TEXTURE_MIN_FILTER, gl::TEXTURE_MAG_FILTER] {
                gl::TexParameteri(gl::TEXTURE_2D, parameter, gl::LINEAR as GLint);
            }
            for parameter in [gl::TEXTURE_WRAP_S, gl::TEXTURE_WRAP_T] {
                gl::TexParameteri(gl::TEXTURE_2D, parameter, gl::CLAMP_TO_EDGE as GLint);
            }
            gl::TexImage2D(
                gl::TEXTURE_2D,
                0,
                gl::RGBA as GLint,
                frame.width as GLint,
                frame.height as GLint,
                0,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                rgba.as_ptr().cast(),
            );
            gl::BindTexture(gl::TEXTURE_2D, binding as GLuint);
            let error = gl::GetError();
            if error != gl::NO_ERROR {
                return Err(format!("OpenGL could not upload the image (error {error:#x})").into());
            }
        }
        Ok(image)
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        crate::renderer::delete_gl_objects(|| {
            unsafe { gl::DeleteTextures(1, &self.texture) };
        });
    }
}

/// Shared parameters for the wallpaper shader and CPU color sampling.
struct Mask {
    dim: f32,
    radius: f32,
    tint: f32,
}

impl Mask {
    fn new(config: &Background) -> Self {
        let (dim, radius, tint) = match config.mask.effect {
            BackgroundEffect::None => (0., 0., 0.),
            BackgroundEffect::FrostedGlass => (0.35, 8., 0.),
            BackgroundEffect::Mica => (0.45, 24., 0.55),
        };
        let dim =
            config.mask.dim.map(|dim| dim.as_f32()).filter(|dim| dim.is_finite()).unwrap_or(dim);
        let radius = config.mask.blur_radius.filter(|radius| radius.is_finite()).unwrap_or(radius);
        let radius = radius.clamp(0., 64.);
        Self { dim, radius, tint }
    }
}

/// The fitted rectangle in physical pixels from the viewport's top-left corner.
#[derive(Debug, PartialEq)]
struct BackgroundBounds {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl BackgroundBounds {
    #[cfg(any(windows, target_os = "linux"))]
    fn visible(&self, (width, height): (f32, f32)) -> bool {
        self.left < width
            && self.top < height
            && self.left + self.width > 0.
            && self.top + self.height > 0.
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn frame_sample(
        &self,
        samples: &Samples,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> Option<[f32; 4]> {
        if !self.visible(viewport) {
            return None;
        }

        // Samples::at clamps both axes, extending the nearest wallpaper edge across any gap.
        let u = (x - self.left) / self.width;
        let v = (y - self.top) / self.height;
        Some(samples.at(u, v))
    }

    fn new(config: &Background, (width, height): (f32, f32), (iw, ih): (f32, f32)) -> Self {
        let (sx, sy) = (width / iw, height / ih);
        let (image_width, image_height) = match config.fit {
            BackgroundFit::Stretch => (width, height),
            BackgroundFit::Cover => (iw * sx.max(sy), ih * sx.max(sy)),
            BackgroundFit::Contain => (iw * sx.min(sy), ih * sx.min(sy)),
            BackgroundFit::FitWidth => {
                let image_width = width * Self::scale(config.scale);
                (image_width, image_width * (ih / iw))
            },
            BackgroundFit::FitHeight => {
                let image_height = height * Self::scale(config.scale);
                (image_height * (iw / ih), image_height)
            },
            BackgroundFit::Custom => {
                let scale = Self::scale(config.scale);
                (
                    iw * Self::scale(config.stretch.x) * scale,
                    ih * Self::scale(config.stretch.y) * scale,
                )
            },
            BackgroundFit::Center => {
                let scale = Self::scale(config.scale);
                (iw * scale, ih * scale)
            },
        };
        let (left, top) = if matches!(
            config.fit,
            BackgroundFit::FitWidth | BackgroundFit::FitHeight | BackgroundFit::Center
        ) {
            ((width - image_width) / 2., (height - image_height) / 2.)
        } else {
            (0., 0.)
        };
        Self {
            left: left + config.offset.x as f32,
            top: top + config.offset.y as f32,
            width: image_width,
            height: image_height,
        }
    }

    fn scale(value: f32) -> f32 {
        if value.is_finite() && value > 0. { value.clamp(0.01, 100.) } else { 1. }
    }
}

#[derive(Debug)]
struct Pipeline {
    program: ShaderProgram,
    vao: GLuint,
    vbo: GLuint,
    bounds: GLint,
    blur: GLint,
    brightness: GLint,
    opacity: GLint,
    tint: GLint,
    sampler: GLint,
}

impl Pipeline {
    fn new(version: ShaderVersion) -> Result<Self, ShaderError> {
        let program = ShaderProgram::new(
            version,
            None,
            include_str!("../../res/background.v.glsl"),
            include_str!("../../res/background.f.glsl"),
        )?;
        let mut pipeline = Self {
            vao: 0,
            vbo: 0,
            bounds: program.get_uniform_location(c"bounds")?,
            blur: program.get_uniform_location(c"blur")?,
            brightness: program.get_uniform_location(c"brightness")?,
            opacity: program.get_uniform_location(c"opacity")?,
            tint: program.get_uniform_location(c"tint")?,
            sampler: program.get_uniform_location(c"wallpaper_texture")?,
            program,
        };
        let corners = [[0f32, 0.], [0., 1.], [1., 0.], [1., 1.]];
        unsafe {
            let corner = gl::GetAttribLocation(pipeline.program.id(), c"corner".as_ptr()) as GLuint;
            gl::GenVertexArrays(1, &mut pipeline.vao);
            gl::GenBuffers(1, &mut pipeline.vbo);
            gl::BindVertexArray(pipeline.vao);
            gl::BindBuffer(gl::ARRAY_BUFFER, pipeline.vbo);
            gl::BufferData(
                gl::ARRAY_BUFFER,
                mem::size_of_val(&corners) as isize,
                corners.as_ptr().cast(),
                gl::STATIC_DRAW,
            );
            gl::VertexAttribPointer(corner, 2, gl::FLOAT, gl::FALSE, 0, ptr::null());
            gl::EnableVertexAttribArray(corner);
            gl::BindVertexArray(0);
            gl::BindBuffer(gl::ARRAY_BUFFER, 0);
        }
        Ok(pipeline)
    }

    fn draw(&self, image: &Image, config: &Background, size: &SizeInfo, color: Rgb) {
        let (width, height) = (size.width(), size.height());
        let BackgroundBounds { left, top, width: image_width, height: image_height } =
            BackgroundBounds::new(config, (width, height), (image.width, image.height));
        let Mask { dim, radius, tint } = Mask::new(config);
        let opacity = config.opacity.as_f32();
        if width <= 0. || height <= 0. || opacity == 0. {
            return;
        }

        unsafe {
            let mut blend = [0; 4];
            for (factor, name) in blend.iter_mut().zip([
                gl::BLEND_SRC_RGB,
                gl::BLEND_DST_RGB,
                gl::BLEND_SRC_ALPHA,
                gl::BLEND_DST_ALPHA,
            ]) {
                gl::GetIntegerv(name, factor);
            }
            let mut active_texture = 0;
            let mut binding = 0;
            gl::GetIntegerv(gl::ACTIVE_TEXTURE, &mut active_texture);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::GetIntegerv(gl::TEXTURE_BINDING_2D, &mut binding);

            gl::Viewport(0, 0, width as GLint, height as GLint);
            gl::BlendFunc(gl::ONE, gl::ONE_MINUS_SRC_ALPHA);
            gl::UseProgram(self.program.id());
            gl::BindVertexArray(self.vao);
            gl::BindTexture(gl::TEXTURE_2D, image.texture);
            gl::Uniform1i(self.sampler, 0);
            gl::Uniform4f(
                self.bounds,
                2. * left / width - 1.,
                1. - 2. * top / height,
                2. * image_width / width,
                -2. * image_height / height,
            );
            gl::Uniform2f(self.blur, radius / image_width, radius / image_height);
            gl::Uniform1f(self.brightness, 1. - dim);
            gl::Uniform1f(self.opacity, if opacity.is_finite() { opacity } else { 1. });
            gl::Uniform4f(
                self.tint,
                f32::from(color.r) / 255.,
                f32::from(color.g) / 255.,
                f32::from(color.b) / 255.,
                tint,
            );
            gl::DrawArrays(gl::TRIANGLE_STRIP, 0, 4);

            gl::BindTexture(gl::TEXTURE_2D, binding as GLuint);
            gl::ActiveTexture(active_texture as GLuint);
            gl::BindVertexArray(0);
            gl::UseProgram(0);
            gl::BlendFuncSeparate(
                blend[0] as GLuint,
                blend[1] as GLuint,
                blend[2] as GLuint,
                blend[3] as GLuint,
            );
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        crate::renderer::delete_gl_objects(|| unsafe {
            gl::DeleteVertexArrays(1, &self.vao);
            gl::DeleteBuffers(1, &self.vbo);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::config::ui_config::Delta;
    use crate::config::window::BackgroundStretch;

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn frame_gradient_extends_the_nearest_visible_wallpaper_edge() {
        let samples = Samples::load(None, &[255, 0, 0, 255, 0, 0, 255, 255], 2, 1);
        let config = Background {
            fit: BackgroundFit::FitWidth,
            offset: Delta { x: 0, y: 200 },
            ..Default::default()
        };
        let viewport = (1073., 1378.);
        let bounds = BackgroundBounds::new(&config, viewport, (1024., 1536.));
        let sample = |x, y| bounds.frame_sample(&samples, viewport, x, y);
        assert_eq!(sample(0., 0.), Some([255., 0., 0., 255.]));
        assert_eq!(sample(1073., 39.), Some([0., 0., 255., 255.]));
        assert_eq!(sample(536.5, 0.), sample(536.5, bounds.top));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn frame_ignores_wallpaper_entirely_outside_the_viewport() {
        let samples = Samples::load(None, &[0, 0, 255, 255], 1, 1);
        for (left, top) in [(-100., 0.), (100., 0.), (0., -100.), (0., 100.)] {
            let bounds = BackgroundBounds { left, top, width: 100., height: 100. };
            assert_eq!(bounds.frame_sample(&samples, (100., 100.), 50., 50.), None);
        }
    }

    #[test]
    fn mica_mask_limits_blur_and_uses_consistent_defaults() {
        let mut config = Background::default();
        config.mask.effect = BackgroundEffect::Mica;
        config.mask.blur_radius = Some(128.);
        let mask = Mask::new(&config);
        assert_eq!((mask.dim, mask.radius, mask.tint), (0.45, 64., 0.55));
    }

    #[test]
    fn standard_modes_fit_the_resized_viewport_from_the_top_left() {
        let image = (400., 200.);
        for (fit, first, resized) in [
            (BackgroundFit::Stretch, (200., 300.), (800., 150.)),
            (BackgroundFit::Cover, (600., 300.), (800., 400.)),
            (BackgroundFit::Contain, (200., 100.), (300., 150.)),
        ] {
            let config = Background { fit, offset: Delta { x: -12, y: 24 }, ..Default::default() };
            for (viewport, (width, height)) in [((200., 300.), first), ((800., 150.), resized)] {
                let bounds = BackgroundBounds::new(&config, viewport, image);
                assert_eq!(bounds, BackgroundBounds { left: -12., top: 24., width, height });
            }
        }
    }

    #[test]
    fn axis_fit_matches_the_selected_dimension_and_centers_after_resize() {
        let image = (400., 200.);
        for (fit, first, resized) in [
            (BackgroundFit::FitWidth, (0., 80., 160., 80.), (0., -20., 480., 240.)),
            (BackgroundFit::FitHeight, (-160., 0., 480., 240.), (40., 0., 400., 200.)),
        ] {
            let config = Background { fit, ..Default::default() };
            for (viewport, (left, top, width, height)) in
                [((160., 240.), first), ((480., 200.), resized)]
            {
                let bounds = BackgroundBounds::new(&config, viewport, image);
                assert_eq!(bounds, BackgroundBounds { left, top, width, height });
            }
        }
    }

    #[test]
    fn axis_fit_scales_around_the_center_before_applying_offset() {
        let image = (400., 200.);
        let viewport = (160., 240.);
        for (fit, scale, expected) in [
            (BackgroundFit::FitWidth, 1.5, (-52., 84., 240., 120.)),
            (BackgroundFit::FitHeight, 0.5, (-52., 84., 240., 120.)),
        ] {
            let config =
                Background { fit, scale, offset: Delta { x: -12, y: 24 }, ..Default::default() };
            let (left, top, width, height) = expected;
            let bounds = BackgroundBounds::new(&config, viewport, image);
            assert_eq!(bounds, BackgroundBounds { left, top, width, height });
        }
    }

    #[test]
    fn custom_mode_stretches_the_native_size_and_keeps_it_on_resize() {
        let mut config = Background {
            fit: BackgroundFit::Custom,
            stretch: BackgroundStretch { x: 2., y: 0.5 },
            scale: 1.25,
            offset: Delta { x: 10, y: -30 },
            ..Default::default()
        };
        let expected = BackgroundBounds { left: 10., top: -30., width: 1000., height: 125. };
        for viewport in [(200., 300.), (600., 100.)] {
            assert_eq!(BackgroundBounds::new(&config, viewport, (400., 200.)), expected);
        }

        config.scale = f32::INFINITY;
        config.stretch.x = 0.;
        config.stretch.y = -1.;
        let bounds = BackgroundBounds::new(&config, (600., 100.), (400., 200.));
        assert_eq!((bounds.width, bounds.height), (400., 200.));
    }
}
