//! Helpers shared by the decoders: errors, limit checks, byte readers and
//! pixel conversions.

use crate::image::{Error, ImageBuf, Result};
use std::fmt::Display;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// An `Error::Corrupt` that names the format.
pub(crate) fn corrupt(format: &str, err: impl Display) -> Error {
    Error::Corrupt(format!("{format}: {err}"))
}

/// An `Error::Unsupported` that names the format.
pub(crate) fn unsupported(format: &str, what: impl Display) -> Error {
    Error::Unsupported(format!("{format}: {what}"))
}

/// Run decoder code and turn a panic into `Error::Corrupt`. The built-in
/// decoders do not panic; this is a safety net for app decoders.
pub(crate) fn guard<T>(format: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(result) => result,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_owned());
            Err(Error::Corrupt(format!("{format}: decoder failed: {msg}")))
        }
    }
}

/// The pixel count of a `width x height` image, or an error when it is
/// empty or too large.
pub(crate) fn check_size(width: u32, height: u32) -> Result<usize> {
    ImageBuf::pixel_count(width, height)
}

/// A zeroed buffer that reports a failed allocation instead of aborting.
pub(crate) fn alloc<T: Clone + Default>(len: usize, width: u32, height: u32) -> Result<Vec<T>> {
    let mut v: Vec<T> = Vec::new();
    v.try_reserve_exact(len).map_err(|_| Error::TooLarge { width, height })?;
    v.resize(len, T::default());
    Ok(v)
}

/// A zeroed buffer like [`alloc`] with its pages made present on several
/// threads. For big buffers a single thread then fills in random order:
/// the page faults are taken in parallel instead of inside the decoder.
pub(crate) fn alloc_touched<T: Clone + Default + Send>(len: usize, width: u32, height: u32) -> Result<Vec<T>> {
    let mut v = alloc::<T>(len, width, height)?;
    let page = (4096 / std::mem::size_of::<T>().max(1)).max(1);
    if len >= 4 << 20 {
        parallel_rows(&mut v, page, |_, band| {
            for p in band.chunks_mut(page) {
                p[0] = T::default();
            }
        });
    }
    Ok(v)
}

/// A zeroed RGBA8 byte buffer for a `width x height` image.
pub(crate) fn alloc_rgba8(width: u32, height: u32) -> Result<Vec<u8>> {
    let n = check_size(width, height)?;
    alloc(n * 4, width, height)
}

pub(crate) fn be16(data: &[u8], pos: usize) -> Option<u16> {
    let b = data.get(pos..pos.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

pub(crate) fn be32(data: &[u8], pos: usize) -> Option<u32> {
    let b = data.get(pos..pos.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

pub(crate) fn le16(data: &[u8], pos: usize) -> Option<u16> {
    let b = data.get(pos..pos.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

pub(crate) fn le32(data: &[u8], pos: usize) -> Option<u32> {
    let b = data.get(pos..pos.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// True CMYK (0 = no ink) to RGB with the simple formula.
pub(crate) fn cmyk_to_rgb(c: u8, m: u8, y: u8, k: u8) -> [u8; 3] {
    let kk = 255 - u32::from(k);
    let f = |v: u8| ((255 - u32::from(v)) * kk + 127) / 255;
    [f(c) as u8, f(m) as u8, f(y) as u8]
}

/// Scale `v` (0 to `max`) to 8 bits.
pub(crate) fn scale_to_u8(v: u32, max: u32) -> u8 {
    if max == 0 {
        return 0;
    }
    ((u64::from(v.min(max)) * 255 + u64::from(max) / 2) / u64::from(max)) as u8
}

/// Encode linear 0..1 with the sRGB transfer function (clamped).
pub(crate) fn linear_to_srgb(v: f32) -> f32 {
    let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Premultiply one channel: `c * a / 255`, rounded.
#[inline(always)]
pub(crate) fn mul255(c: u32, a: u32) -> u32 {
    let t = c * a + 128;
    (t + (t >> 8)) >> 8
}

/// Pack straight-alpha RGBA as premultiplied 0xAARRGGBB.
#[inline(always)]
pub(crate) fn premul(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let a32 = a as u32;
    match a {
        255 => 0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32,
        0 => 0,
        _ => a32 << 24 | mul255(r as u32, a32) << 16 | mul255(g as u32, a32) << 8 | mul255(b as u32, a32),
    }
}

/// Opaque 0xFFRRGGBB.
#[inline(always)]
pub(crate) fn opaque(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// An image from straight-alpha RGBA8 bytes.
pub(crate) fn rgba8_image(width: u32, height: u32, data: Vec<u8>) -> Result<ImageBuf> {
    let n = check_size(width, height)?;
    if data.len() != n * 4 {
        return Err(Error::Invalid(format!("{} bytes given for {width} x {height} RGBA8", data.len())));
    }
    let mut px = alloc::<u32>(n, width, height)?;
    parallel_rows(&mut px, width as usize, |y0, band| {
        let src = &data[y0 * width as usize * 4..];
        for (o, s) in band.iter_mut().zip(src.as_chunks::<4>().0) {
            *o = premul(s[0], s[1], s[2], s[3]);
        }
    });
    ImageBuf::new(width, height, px)
}

/// The image as straight-alpha RGBA8 bytes (for encoders).
pub(crate) fn to_rgba8(image: &ImageBuf) -> Vec<u8> {
    image.pixels().iter().flat_map(|&p| crate::image::unpremul(p)).collect()
}

/// An image from straight-alpha RGBA16 samples (4 per pixel).
pub(crate) fn rgba16_image(width: u32, height: u32, samples: &[u16]) -> Result<ImageBuf> {
    let n = check_size(width, height)?;
    let mut px = alloc::<u32>(n, width, height)?;
    let c = |v: u16| ((u32::from(v) * 255 + 32767) / 65535) as u8;
    for (o, s) in px.iter_mut().zip(samples.as_chunks::<4>().0) {
        *o = premul(c(s[0]), c(s[1]), c(s[2]), c(s[3]));
    }
    ImageBuf::new(width, height, px)
}

/// An image from linear-light RGBA f32 samples (4 per pixel): values are
/// clamped to 0..1 and encoded as sRGB.
pub(crate) fn rgbaf32_image(width: u32, height: u32, samples: &[f32]) -> Result<ImageBuf> {
    let n = check_size(width, height)?;
    let mut px = alloc::<u32>(n, width, height)?;
    // A 4096-entry table for the transfer function: much faster than powf.
    let lut: Vec<u8> = (0..4096).map(|i| (linear_to_srgb(i as f32 / 4095.0) * 255.0 + 0.5) as u8).collect();
    let enc = |v: f32| lut[(if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) } * 4095.0 + 0.5) as usize];
    let alpha = |v: f32| ((if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }) * 255.0 + 0.5) as u8;
    parallel_rows(&mut px, width as usize, |y0, band| {
        let src = &samples[(y0 * width as usize * 4).min(samples.len())..];
        for (o, s) in band.iter_mut().zip(src.as_chunks::<4>().0) {
            *o = premul(enc(s[0]), enc(s[1]), enc(s[2]), alpha(s[3]));
        }
    });
    ImageBuf::new(width, height, px)
}

/// Split `out` (`row_len` values per row) into bands of rows and run
/// `f(first_row, band)` on several threads. Small images use one thread.
pub(crate) fn parallel_rows<T: Send>(out: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = out.len() / row_len.max(1);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16).min(rows * row_len / 65536).max(1);
    if threads == 1 {
        f(0, out);
        return;
    }
    let band = rows.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, chunk) in out.chunks_mut(band * row_len).enumerate() {
            let f = &f;
            s.spawn(move || f(i * band, chunk));
        }
    });
}
