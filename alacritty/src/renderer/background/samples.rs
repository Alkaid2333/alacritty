use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const GRID: usize = 16;
const CHANNELS: usize = 4;
const BYTES: usize = GRID * GRID * CHANNELS;
const HUES: usize = 12;
const CACHE_VERSION: u8 = 2;

/// Premultiplied RGBA samples in image coordinates, independent of window size and background effects.
#[derive(Debug)]
pub(super) struct Samples {
    grid: [u8; BYTES],
    accents: [[u8; 3]; HUES],
}

impl Samples {
    pub(super) fn load(cache: Option<Cache>, pixels: &[u8], width: usize, height: usize) -> Self {
        if let Some(samples) = cache.as_ref().and_then(Cache::read) {
            return samples;
        }

        let mut samples = [0; BYTES];
        // Stratified sampling smooths out fine detail while keeping preprocessing bounded.
        const TAPS: usize = 4;
        for y in 0..GRID {
            for x in 0..GRID {
                let mut sums = [0u16; CHANNELS];
                for dy in 0..TAPS {
                    let row = ((2 * (y * TAPS + dy) + 1) * height) / (2 * GRID * TAPS);
                    for dx in 0..TAPS {
                        let col = ((2 * (x * TAPS + dx) + 1) * width) / (2 * GRID * TAPS);
                        let index = (row * width + col) * CHANNELS;
                        for (sum, value) in sums.iter_mut().zip(&pixels[index..index + CHANNELS]) {
                            *sum += u16::from(*value);
                        }
                    }
                }
                let index = (y * GRID + x) * CHANNELS;
                for (target, sum) in samples[index..index + CHANNELS].iter_mut().zip(sums) {
                    *target = (usize::from(sum) / (TAPS * TAPS)) as u8;
                }
            }
        }

        let samples = Self { grid: samples, accents: ordered_accents(&samples) };
        if let Some(cache) = cache {
            cache.write(&samples);
        }
        samples
    }

    pub(super) fn palette(&self) -> Option<&[[u8; 3]]> {
        let len = self.accents.iter().position(|rgb| *rgb == [0; 3]).unwrap_or(HUES);
        (len >= 2).then_some(&self.accents[..len])
    }

    pub(super) fn at(&self, u: f32, v: f32) -> [f32; CHANNELS] {
        let grid_coordinate =
            |coordinate: f32| (coordinate * GRID as f32 - 0.5).clamp(0., (GRID - 1) as f32);
        let (x, y) = (grid_coordinate(u), grid_coordinate(v));
        let (left, top) = (x as usize, y as usize);
        let (right, bottom) = ((left + 1).min(GRID - 1), (top + 1).min(GRID - 1));
        let read = |x, y, channel| f32::from(self.grid[(y * GRID + x) * CHANNELS + channel]);
        let lerp = |a: f32, b: f32, weight| a + (b - a) * weight;
        std::array::from_fn(|channel| {
            lerp(
                lerp(read(left, top, channel), read(right, top, channel), x.fract()),
                lerp(read(left, bottom, channel), read(right, bottom, channel), x.fract()),
                y.fract(),
            )
        })
    }
}

/// Keep the most chromatic sample per hue sector. Premultiplication gives faint
/// pixels less weight. Skip near-grays instead of amplifying tiny color casts.
fn ordered_accents(grid: &[u8; BYTES]) -> [[u8; 3]; HUES] {
    let mut sectors = [[0; 3]; HUES];
    let mut strengths = [0; HUES];
    for pixel in grid.chunks_exact(CHANNELS) {
        let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
        let low = r.min(g).min(b);
        let chroma = r.max(g).max(b) - low;
        if chroma < 20 {
            continue;
        }
        let [red, green, blue] = [r, g, b].map(f32::from);
        let hue = (3_f32.sqrt() * (green - blue)).atan2(2. * red - green - blue);
        let sector = (hue * HUES as f32 / std::f32::consts::TAU).round() as i32;
        let index = sector.rem_euclid(HUES as i32) as usize;
        if chroma > strengths[index] {
            strengths[index] = chroma;
            // Equalize the range so dark and light regions yield equally legible accents.
            sectors[index] =
                [r, g, b].map(|c| 96 + (u16::from(c - low) * 148 / u16::from(chroma)) as u8);
        }
    }

    // Cut the hue circle at its widest gap, keeping neighboring reds together.
    let mut indices: Vec<_> = (0..HUES).filter(|&i| strengths[i] > 0).collect();
    let len = indices.len();
    if let Some(start) =
        (0..len).max_by_key(|&i| (indices[i] + HUES - indices[(i + len - 1) % len]) % HUES)
    {
        indices.rotate_left(start);
    }
    let mut accents = [[0; 3]; HUES];
    for (accent, index) in accents.iter_mut().zip(indices) {
        *accent = sectors[index];
    }
    accents
}

pub(super) struct Cache {
    path: PathBuf,
    stamp: [u8; 8],
}

impl Cache {
    pub(super) fn new(path: &Path, file: &File) -> Option<Self> {
        let root = env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| crate::config::config_home_dir().map(|home| home.join(".cache")))?;
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        let file_name = format!("{:016x}.bin", hasher.finish());
        let metadata = file.metadata().ok()?;
        metadata.modified().ok()?.hash(&mut hasher);
        metadata.len().hash(&mut hasher);
        CACHE_VERSION.hash(&mut hasher);
        Some(Self {
            path: root.join("alacritty").join("wallpaper-samples").join(file_name),
            stamp: hasher.finish().to_le_bytes(),
        })
    }

    fn read(&self) -> Option<Samples> {
        let mut file = File::open(&self.path).ok()?;
        if file.metadata().ok()?.len() != (self.stamp.len() + BYTES + HUES * 3) as u64 {
            return None;
        }

        let mut stamp = [0; 8];
        file.read_exact(&mut stamp).ok()?;
        if stamp != self.stamp {
            return None;
        }

        let mut samples = Samples { grid: [0; BYTES], accents: [[0; 3]; HUES] };
        file.read_exact(&mut samples.grid).ok()?;
        file.read_exact(samples.accents.as_flattened_mut()).ok()?;
        Some(samples)
    }

    fn write(&self, samples: &Samples) {
        let Some(directory) = self.path.parent() else { return };
        if fs::create_dir_all(directory).is_err() {
            return;
        }
        if let Ok(mut file) = tempfile::NamedTempFile::new_in(directory) {
            if file.write_all(&self.stamp).is_ok()
                && file.write_all(&samples.grid).is_ok()
                && file.write_all(samples.accents.as_flattened()).is_ok()
            {
                let _ = file.persist(&self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_orders_hues_across_red_and_survives_a_cache_hit() {
        let temp = tempfile::tempdir().unwrap();
        let cache = || Cache { path: temp.path().join("palette.bin"), stamp: [1; 8] };
        let pixels = [255, 0, 0, 255, 255, 180, 0, 255, 0, 0, 255, 255, 255, 0, 255, 255];
        let samples = Samples::load(Some(cache()), &pixels, 4, 1);
        let palette = samples.palette().unwrap();
        assert_eq!(palette.len(), 4);
        let [blue, pink, red, gold] = palette else { unreachable!() };
        assert!(blue[2] > blue[0]);
        assert!(pink[0] == pink[2] && pink[0] > pink[1]);
        assert!(red[0] > red[1] && red[1] == red[2]);
        assert!(gold[0] > gold[1] && gold[1] > gold[2]);
        let cached = Samples::load(Some(cache()), &[0; 4], 1, 1);
        assert_eq!(cached.palette(), Some(palette));
    }

    #[test]
    fn neutral_or_single_hue_images_keep_spatial_shading() {
        for pixels in [[64, 64, 64, 255, 0, 0, 0, 0], [255, 0, 0, 255, 80, 0, 0, 255]] {
            assert!(Samples::load(None, &pixels, 2, 1).palette().is_none());
        }
    }

    #[test]
    fn samples_follow_image_coordinates_and_interpolate() {
        let pixels = [255, 0, 0, 255, 0, 0, 255, 255];
        let samples = Samples::load(None, &pixels, 2, 1);
        assert_eq!(samples.at(0., 1.), [255., 0., 0., 255.]);
        assert_eq!(samples.at(1., 0.), [0., 0., 255., 255.]);
        assert_eq!(samples.at(0.5, 0.5), [127.5, 0., 127.5, 255.]);
    }

    #[test]
    fn cache_replaces_stale_data_and_ignores_truncated_entries() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("samples.bin");
        let mut cache = Cache { path: path.clone(), stamp: [1; 8] };
        cache.write(&Samples::load(None, &[32; 4], 1, 1));
        assert_eq!(cache.read().unwrap().grid, [32; BYTES]);
        cache.stamp = [2; 8];
        assert!(cache.read().is_none());
        cache.write(&Samples::load(None, &[64; 4], 1, 1));
        assert_eq!(cache.read().unwrap().grid, [64; BYTES]);
        fs::write(path, [2; 8]).unwrap();
        assert!(cache.read().is_none());
    }
}
