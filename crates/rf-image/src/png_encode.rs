//! PNG encoder: 8-bit RGB for opaque images, 8-bit RGBA otherwise. Each row
//! gets the filter that makes it smallest by the usual guess (the least sum
//! of absolute values), and the rows are packed with the deflate compressor
//! in its fast setting.

use crate::deflate;
use crate::image::{ImageBuf, Result};
use crate::png::{SIGNATURE, paeth};
use crate::provider::{EncodeOptions, EncoderProvider};
use crate::util;
use std::io::Write;

/// Writes PNG files.
#[derive(Clone, Copy, Debug, Default)]
pub struct PngEncoder;

impl EncoderProvider for PngEncoder {
    fn id(&self) -> &'static str {
        "png"
    }
    fn name(&self) -> &'static str {
        "PNG image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["png"]
    }
    fn supports_alpha(&self) -> bool {
        true
    }
    fn has_quality(&self) -> bool {
        false
    }
    fn encode(&self, image: &ImageBuf, _options: &EncodeOptions, out: &mut dyn Write) -> Result<()> {
        out.write_all(&encode(image))?;
        Ok(())
    }
}

/// The bytes of a PNG file of `image`.
pub fn encode(image: &ImageBuf) -> Vec<u8> {
    let rgba = util::to_rgba8(image);
    let (w, h) = (image.width() as usize, image.height() as usize);
    let alpha = rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
    let bpp = if alpha { 4 } else { 3 };
    let samples: Vec<u8> = if alpha { rgba } else { rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect() };
    let stride = w * bpp;

    let filtered = filter_rows(&samples, stride, h, bpp);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&(w as u32).to_be_bytes());
    ihdr[4..8].copy_from_slice(&(h as u32).to_be_bytes());
    ihdr[8] = 8; // bits per sample
    ihdr[9] = if alpha { 6 } else { 2 }; // RGBA or RGB
    let zdata = deflate::zlib(&filtered, deflate::FAST);
    let mut out = Vec::with_capacity(zdata.len() + 64);
    out.extend_from_slice(&SIGNATURE);
    chunk(&mut out, b"IHDR", &ihdr);
    // no colour chunks: untagged files are sRGB, and readers then convert nothing
    for part in zdata.chunks(1 << 20) {
        chunk(&mut out, b"IDAT", part);
    }
    chunk(&mut out, b"IEND", &[]);
    out
}

/// The rows of an image with the best filter for each: one filter byte,
/// then the filtered row.
fn filter_rows(samples: &[u8], stride: usize, h: usize, bpp: usize) -> Vec<u8> {
    let mut filtered = Vec::with_capacity((stride + 1) * h);
    let zero = vec![0u8; stride];
    let mut tries: [Vec<u8>; 5] = std::array::from_fn(|_| vec![0u8; stride]);
    for y in 0..h {
        let row = &samples[y * stride..(y + 1) * stride];
        let up = if y == 0 { &zero[..] } else { &samples[(y - 1) * stride..y * stride] };
        let mut best = (u64::MAX, 0);
        for (kind, t) in tries.iter_mut().enumerate() {
            filter_row(kind as u8, row, up, bpp, t);
            // the bytes as signed values: small ones pack best
            let cost: u64 = t.iter().map(|&b| u64::from((b as i8).unsigned_abs())).sum();
            if cost < best.0 {
                best = (cost, kind);
            }
        }
        filtered.push(best.1 as u8);
        filtered.extend_from_slice(&tries[best.1]);
    }

    filtered
}

/// Filter one row (PNG filter types 0 to 4) into `out`.
fn filter_row(kind: u8, row: &[u8], up: &[u8], bpp: usize, out: &mut [u8]) {
    for i in 0..row.len() {
        let a = if i >= bpp { row[i - bpp] } else { 0 };
        let c = if i >= bpp { up[i - bpp] } else { 0 };
        let b = up[i];
        let predict = match kind {
            0 => 0,
            1 => a,
            2 => b,
            3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
            _ => paeth(a, b, c),
        };
        out[i] = row[i].wrapping_sub(predict);
    }
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// CRC-32 (ISO 3309), as PNG chunks need it.
fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|n| {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            c
        })
    });
    !data.iter().fold(!0u32, |c, &b| table[((c ^ u32::from(b)) & 255) as usize] ^ (c >> 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, alpha: bool) -> ImageBuf {
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let a = if alpha { (x * 255 / w.max(1)) & 255 } else { 255 };
                // premultiplied: no channel above alpha
                let c = |v: u32| (v & 255) * a / 255;
                a << 24 | c(x * 7) << 16 | c(y * 5) << 8 | c(x ^ y)
            })
            .collect();
        ImageBuf::new(w, h, px).unwrap()
    }

    #[test]
    fn opaque_and_alpha_images_decode_back() {
        for (w, h, alpha) in [(1, 1, false), (37, 19, false), (64, 33, true), (3, 200, true)] {
            let img = image(w, h, alpha);
            let file = encode(&img);
            let back = crate::png::decode(&file).unwrap();
            assert_eq!((back.width(), back.height()), (w, h));
            if alpha {
                // straight alpha in the file: the round trip can move a channel by one step
                for (a, b) in img.pixels().iter().zip(back.pixels()) {
                    for s in [0, 8, 16, 24] {
                        let (x, y) = ((a >> s) & 255, (b >> s) & 255);
                        assert!(x.abs_diff(y) <= 1, "{a:08x} {b:08x}");
                    }
                }
            } else {
                assert_eq!(img.pixels(), back.pixels());
            }
        }
    }

    #[test]
    fn the_registry_picks_encoders_by_format_and_extension() {
        use crate::{ImageFormat, Registry};
        use std::path::Path;
        let r = Registry::standard();
        assert_eq!(r.encoder_for(ImageFormat::Auto, None).unwrap().id(), "png");
        assert_eq!(r.encoder_for(ImageFormat::Auto, Some(Path::new("a.PNG"))).unwrap().id(), "png");
        assert_eq!(r.encoder_for(ImageFormat::RawRgba8, Some(Path::new("a.png"))).unwrap().id(), "rgba8");
        assert!(matches!(r.encoder_for(ImageFormat::Auto, Some(Path::new("a.xyz"))), Err(crate::Error::Unsupported(_))));
        assert!(matches!(Registry::new().encoder_for(ImageFormat::Png, None), Err(crate::Error::Unsupported(_))));
        let bytes = r.encode(&image(4, 4, true), "png", &EncodeOptions::default()).unwrap();
        assert!(bytes.starts_with(&SIGNATURE));
    }

    #[test]
    fn crc_matches_the_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
