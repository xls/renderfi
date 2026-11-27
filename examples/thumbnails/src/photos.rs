//! The pictures: made at run time, so the repository holds no image files.
//!
//! [`Photos::generate`] paints a few dozen "landscapes" (a sky, a sun,
//! hills, fine grain) at camera-like sizes and stores them as JPEG files
//! in memory with rf-image's encoder. [`Photos`] is an asset source that
//! serves `photos/<n>.jpg` for any `n` from those files, so 10,000
//! pictures cost only the memory of the few dozen files. Every name is a
//! picture of its own to the UI: it is read, decoded and cached on its own.

use renderfi::rf_image::{ImageBuf, jpeg};
use renderfi::AssetSource;
use std::borrow::Cow;

/// JPEG files that stand for any number of photos.
pub struct Photos {
    files: Vec<Vec<u8>>,
}

/// Camera-like sizes: landscape, portrait and wide.
const SIZES: [(u32, u32); 3] = [(1600, 1200), (1200, 1600), (1920, 1080)];

/// A small hash for grain and colours.
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// One landscape: `seed` picks the colours, the hills and the sun.
pub fn landscape(seed: u32, w: u32, h: u32) -> ImageBuf {
    let r = |k: u32| (hash(seed.wrapping_mul(97).wrapping_add(k)) % 1000) as f32 / 1000.0;
    let (sky_top, sky_low) = ([0.15 + 0.3 * r(1), 0.3 + 0.3 * r(2), 0.55 + 0.4 * r(3)], [0.8 + 0.2 * r(4), 0.55 + 0.3 * r(5), 0.4 + 0.3 * r(6)]);
    let sun = (0.2 + 0.6 * r(7), 0.15 + 0.3 * r(8), 0.04 + 0.05 * r(9));
    let hills: Vec<([f32; 3], f32, f32, f32)> = (0..3)
        .map(|i| {
            let k = 10 + i * 5;
            let shade = 0.25 + 0.2 * i as f32;
            ([shade * (0.3 + 0.4 * r(k)), shade * (0.5 + 0.5 * r(k + 1)), shade * (0.2 + 0.3 * r(k + 2))], 0.45 + 0.15 * i as f32 + 0.1 * r(k + 3), 3.0 + 9.0 * r(k + 4), r(k + 5) * 6.0)
        })
        .collect();
    // the top edge of each hill in each column
    let tops: Vec<[f32; 3]> = (0..w)
        .map(|x| {
            let fx = x as f32 / w as f32;
            std::array::from_fn(|i| {
                let (_, base, freq, phase) = hills[i];
                base - 0.06 * (fx * freq + phase).sin() - 0.03 * (fx * freq * 2.7 + phase * 1.3).sin()
            })
        })
        .collect();
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let fy = y as f32 / h as f32;
        for x in 0..w {
            let fx = x as f32 / w as f32;
            let t = fy.min(1.0);
            let mut c = [0f32; 3];
            for i in 0..3 {
                c[i] = sky_top[i] + (sky_low[i] - sky_top[i]) * t;
            }
            let (dx, dy) = (fx - sun.0, (fy - sun.1) * h as f32 / w as f32);
            let d = (dx * dx + dy * dy).sqrt();
            if d < sun.2 {
                c = [1.0, 0.95, 0.8];
            } else if d < sun.2 * 3.0 {
                let glow = 1.0 - (d - sun.2) / (sun.2 * 2.0);
                for v in &mut c {
                    *v += 0.25 * glow * glow;
                }
            }
            for ((color, ..), &top) in hills.iter().zip(&tops[x as usize]) {
                if fy > top {
                    let depth = ((fy - top) * 4.0).min(1.0);
                    c = [color[0] * (1.0 - 0.3 * depth), color[1] * (1.0 - 0.3 * depth), color[2] * (1.0 - 0.3 * depth)];
                }
            }
            // grain: the fine detail of a real photo (and its file size)
            let g = (hash(x.wrapping_mul(7919) ^ y.wrapping_mul(104_729) ^ seed) & 31) as f32 / 31.0 - 0.5;
            let ch = |v: f32| ((v + g * 0.06).clamp(0.0, 1.0) * 255.0) as u32;
            px.push(0xFF00_0000 | (ch(c[0]) << 16) | (ch(c[1]) << 8) | ch(c[2]));
        }
    }
    ImageBuf::new(w, h, px).expect("a valid size")
}

impl Photos {
    /// `kinds` different files, made on a few threads.
    pub fn generate(kinds: usize) -> Photos {
        // (a few threads: each holds a whole picture and its planes while it works)
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(4);
        let mut files: Vec<Vec<u8>> = vec![Vec::new(); kinds];
        std::thread::scope(|s| {
            for (t, chunk) in files.chunks_mut(kinds.div_ceil(threads).max(1)).enumerate() {
                let first = t * kinds.div_ceil(threads).max(1);
                s.spawn(move || {
                    for (i, f) in chunk.iter_mut().enumerate() {
                        let n = (first + i) as u32;
                        let (w, h) = SIZES[n as usize % SIZES.len()];
                        *f = jpeg::encode(&landscape(n, w, h), 82).expect("encode");
                    }
                });
            }
        });
        Photos { files }
    }

    /// Bytes of all files.
    pub fn bytes(&self) -> usize {
        self.files.iter().map(Vec::len).sum()
    }

    /// The file of photo `n`.
    pub fn file(&self, n: usize) -> &[u8] {
        &self.files[n % self.files.len()]
    }

    fn number(path: &str) -> Option<usize> {
        path.strip_prefix("photos/")?.strip_suffix(".jpg")?.parse().ok()
    }
}

impl AssetSource for Photos {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        Photos::number(path).map(|n| Cow::Borrowed(self.file(n)))
    }

    fn exists(&self, path: &str) -> bool {
        Photos::number(path).is_some()
    }
}
