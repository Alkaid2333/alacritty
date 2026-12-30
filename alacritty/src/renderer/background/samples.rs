use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const GRID: usize = 16;
const CHANNELS: usize = 4;
const BYTES: usize = GRID * GRID * CHANNELS;
const CACHE_VERSION: u8 = 1;

/// Premultiplied RGBA samples in image coordinates, independent of window size and background effects.
#[derive(Debug)]
pub(super) struct Samples([u8; BYTES]);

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

        if let Some(cache) = cache {
            cache.write(&samples);
        }
        Self(samples)
    }

    pub(super) fn at(&self, u: f32, v: f32) -> [f32; CHANNELS] {
        let grid_coordinate =
            |coordinate: f32| (coordinate * GRID as f32 - 0.5).clamp(0., (GRID - 1) as f32);
        let (x, y) = (grid_coordinate(u), grid_coordinate(v));
        let (left, top) = (x as usize, y as usize);
        let (right, bottom) = ((left + 1).min(GRID - 1), (top + 1).min(GRID - 1));
        let read = |x, y, channel| f32::from(self.0[(y * GRID + x) * CHANNELS + channel]);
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
        if file.metadata().ok()?.len() != (self.stamp.len() + BYTES) as u64 {
            return None;
        }

        let mut stamp = [0; 8];
        file.read_exact(&mut stamp).ok()?;
        if stamp != self.stamp {
            return None;
        }

        let mut samples = [0; BYTES];
        file.read_exact(&mut samples).ok()?;
        Some(Samples(samples))
    }

    fn write(&self, samples: &[u8; BYTES]) {
        let Some(directory) = self.path.parent() else { return };
        if fs::create_dir_all(directory).is_err() {
            return;
        }
        if let Ok(mut file) = tempfile::NamedTempFile::new_in(directory) {
            if file.write_all(&self.stamp).and_then(|_| file.write_all(samples)).is_ok() {
                let _ = file.persist(&self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        cache.write(&[32; BYTES]);
        assert_eq!(cache.read().unwrap().0, [32; BYTES]);
        cache.stamp = [2; 8];
        assert!(cache.read().is_none());
        cache.write(&[64; BYTES]);
        assert_eq!(cache.read().unwrap().0, [64; BYTES]);
        fs::write(path, [2; 8]).unwrap();
        assert!(cache.read().is_none());
    }
}
