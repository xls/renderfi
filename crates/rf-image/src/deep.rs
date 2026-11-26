//! High bit depth and HDR output: 16-bit and half-float images, and the
//! tone mapping that turns HDR data into 8-bit sRGB.
//!
//! The default output of every decoder stays 8-bit sRGB ([`ImageBuf`]).
//! Apps that want more ask for a [`DeepImage`] with
//! [`crate::Registry::decode_deep`].

use crate::image::{Error, ImageBuf, Result};
use crate::util::{self, check_size, premul};

/// The sample layout of a [`DeepImage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeepFormat {
    /// 16-bit unsigned RGBA, straight alpha, sRGB encoded (like 8-bit
    /// images, with more steps). PNG, TIFF, PSD and 12-bit JPEG use it.
    Rgba16,
    /// IEEE half-float RGBA, straight alpha, linear light with sRGB
    /// (Rec. 709) primaries. Values above 1.0 are brighter than white.
    /// Radiance HDR, float DDS and BC6H use it.
    RgbaF16,
}

/// An image with more than 8 bits per sample: 4 samples (R, G, B, A) per
/// pixel, rows top to bottom, upright.
#[derive(Clone, Debug, PartialEq)]
pub struct DeepImage {
    width: u32,
    height: u32,
    format: DeepFormat,
    samples: Vec<u16>,
}

impl DeepImage {
    /// Wrap samples. Fails when the size is bad or `samples` does not hold
    /// exactly `4 * width * height` values.
    pub fn new(width: u32, height: u32, format: DeepFormat, samples: Vec<u16>) -> Result<DeepImage> {
        let n = check_size(width, height)?;
        if samples.len() != n * 4 {
            return Err(Error::Invalid(format!("{} samples given for {width} x {height} RGBA", samples.len())));
        }
        Ok(DeepImage { width, height, format, samples })
    }

    /// A 16-bit copy of an 8-bit image (for decoders without deep output).
    pub fn from_image(image: &ImageBuf) -> DeepImage {
        let samples = image.pixels().iter().flat_map(|&p| crate::image::unpremul(p).map(|c| c as u16 * 257)).collect();
        DeepImage { width: image.width(), height: image.height(), format: DeepFormat::Rgba16, samples }
    }

    /// Linear-light RGBA f32 samples (4 per pixel) as a half-float image.
    pub fn from_linear(width: u32, height: u32, linear: &[f32]) -> Result<DeepImage> {
        let n = check_size(width, height)?;
        let mut samples = util::alloc::<u16>(n * 4, width, height)?;
        util::parallel_rows(&mut samples, width as usize * 4, |y0, band| {
            let src = &linear[(y0 * width as usize * 4).min(linear.len())..];
            for (o, &v) in band.iter_mut().zip(src) {
                *o = f32_to_f16(v);
            }
        });
        Ok(DeepImage { width, height, format: DeepFormat::RgbaF16, samples })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn format(&self) -> DeepFormat {
        self.format
    }

    /// R, G, B, A samples, 4 per pixel. Half floats are raw bits (see
    /// [`f16_to_f32`]).
    pub fn samples(&self) -> &[u16] {
        &self.samples
    }

    pub fn samples_mut(&mut self) -> &mut [u16] {
        &mut self.samples
    }

    /// Straight-alpha [r, g, b, a] at (x, y) as f32: 0..1 for `Rgba16`,
    /// linear values for `RgbaF16`.
    pub fn rgba_f32(&self, x: u32, y: u32) -> [f32; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let s = [self.samples[i], self.samples[i + 1], self.samples[i + 2], self.samples[i + 3]];
        match self.format {
            DeepFormat::Rgba16 => s.map(|v| v as f32 / 65535.0),
            DeepFormat::RgbaF16 => s.map(f16_to_f32),
        }
    }

    /// Down to 8-bit sRGB. Half floats go through `tone`.
    pub fn to_image(&self, tone: ToneMap) -> Result<ImageBuf> {
        let (w, h) = (self.width, self.height);
        match self.format {
            DeepFormat::Rgba16 => {
                let n = check_size(w, h)?;
                let mut px = util::alloc::<u32>(n, w, h)?;
                let c = |v: u16| ((u32::from(v) * 255 + 32767) / 65535) as u8;
                util::parallel_rows(&mut px, w as usize, |y0, band| {
                    let src = &self.samples[y0 * w as usize * 4..];
                    for (o, s) in band.iter_mut().zip(src.as_chunks::<4>().0) {
                        *o = premul(c(s[0]), c(s[1]), c(s[2]), c(s[3]));
                    }
                });
                ImageBuf::new(w, h, px)
            }
            DeepFormat::RgbaF16 => {
                let linear: Vec<f32> = self.samples.iter().map(|&v| f16_to_f32(v)).collect();
                linear_to_image(w, h, &linear, tone)
            }
        }
    }
}

/// How HDR data (linear values above 1.0) becomes 8-bit sRGB.
///
/// Images whose values all lie in 0..1 are never tone mapped, so plain
/// float textures keep their exact colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToneMap {
    /// Cut values above 1.0 (the old behaviour).
    Clip,
    /// Reinhard, per channel: `c / (1 + c)`.
    Reinhard,
    /// The ACES filmic curve fitted by Krzysztof Narkowicz: soft
    /// highlights, deeper shadows.
    #[default]
    Aces,
}

impl ToneMap {
    /// Map one linear value to 0..1.
    #[inline]
    pub fn apply(self, v: f32) -> f32 {
        let v = if v.is_nan() { 0.0 } else { v.max(0.0) };
        match self {
            ToneMap::Clip => v.min(1.0),
            ToneMap::Reinhard => v / (1.0 + v),
            ToneMap::Aces => (v * (2.51 * v + 0.03) / (v * (2.43 * v + 0.59) + 0.14)).min(1.0),
        }
    }
}

/// Linear-light RGBA f32 samples (4 per pixel) to an 8-bit sRGB image.
/// Colour goes through `tone` when some value is above 1.0; alpha is
/// clamped.
pub(crate) fn linear_to_image(width: u32, height: u32, samples: &[f32], tone: ToneMap) -> Result<ImageBuf> {
    let n = check_size(width, height)?;
    let mut px = util::alloc::<u32>(n, width, height)?;
    let hdr = samples.as_chunks::<4>().0.iter().any(|s| s[0] > 1.0 || s[1] > 1.0 || s[2] > 1.0);
    let tone = if hdr { tone } else { ToneMap::Clip };
    // A 4096-entry table for the transfer function: much faster than powf.
    let lut = srgb_table();
    let enc = |v: f32| lut[(tone.apply(v) * 4095.0 + 0.5) as usize];
    let alpha = |v: f32| ((if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }) * 255.0 + 0.5) as u8;
    util::parallel_rows(&mut px, width as usize, |y0, band| {
        let src = &samples[(y0 * width as usize * 4).min(samples.len())..];
        for (o, s) in band.iter_mut().zip(src.as_chunks::<4>().0) {
            *o = premul(enc(s[0]), enc(s[1]), enc(s[2]), alpha(s[3]));
        }
    });
    ImageBuf::new(width, height, px)
}

/// Linear 0..1 in 4096 steps to 8-bit sRGB.
pub(crate) fn srgb_table() -> &'static [u8; 4096] {
    static T: std::sync::OnceLock<[u8; 4096]> = std::sync::OnceLock::new();
    T.get_or_init(|| std::array::from_fn(|i| (util::linear_to_srgb(i as f32 / 4095.0) * 255.0 + 0.5) as u8))
}

/// IEEE half-float bits to f32.
#[inline]
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = u32::from((h >> 10) & 0x1F);
    let man = u32::from(h & 0x3FF);
    match exp {
        0 => {
            // zero or subnormal: man * 2^-24
            let v = man as f32 * (1.0 / 16_777_216.0);
            if sign != 0 { -v } else { v }
        }
        31 => f32::from_bits(sign | 0x7F80_0000 | man << 13),
        _ => f32::from_bits(sign | (exp + 112) << 23 | man << 13),
    }
}

/// f32 to IEEE half-float bits, rounded to nearest even. Too large values
/// become infinity.
#[inline]
pub fn f32_to_f16(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xFF) as i32;
    let man = x & 0x7F_FFFF;
    if exp == 255 {
        return sign | 0x7C00 | if man != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 31 {
        return sign | 0x7C00;
    }
    let round = |v: u32, rem: u32, mid: u32| if rem > mid || (rem == mid && v & 1 == 1) { v + 1 } else { v };
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = man | 0x80_0000;
        let shift = (14 - e) as u32;
        return sign | round(m >> shift, m & ((1 << shift) - 1), 1 << (shift - 1)) as u16;
    }
    // a carry out of the mantissa moves into the exponent, as it should
    sign | round((e as u32) << 10 | man >> 13, man & 0x1FFF, 0x1000) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_round_trip() {
        assert_eq!(f16_to_f32(0x3C00), 1.0);
        assert_eq!(f16_to_f32(0xC000), -2.0);
        assert_eq!(f16_to_f32(0x3800), 0.5);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
        assert!(f16_to_f32(0x7C00).is_infinite());
        assert!(f16_to_f32(0x7E00).is_nan());
        for bits in 0..0x7C00u16 {
            assert_eq!(f32_to_f16(f16_to_f32(bits)), bits, "{bits:04X}");
            assert_eq!(f32_to_f16(-f16_to_f32(bits)), bits | 0x8000, "-{bits:04X}");
        }
        assert_eq!(f32_to_f16(1e6), 0x7C00);
        assert_eq!(f32_to_f16(1e-9), 0);
        // halfway between 1.0 and the next half: rounds to even (1.0)
        assert_eq!(f32_to_f16(1.0 + 2f32.powi(-11)), 0x3C00);
    }

    #[test]
    fn tone_maps_keep_order_and_range() {
        for t in [ToneMap::Clip, ToneMap::Reinhard, ToneMap::Aces] {
            let mut last = -1.0;
            for i in 0..100 {
                let v = t.apply(i as f32 * 0.25);
                assert!((0.0..=1.0).contains(&v) && v >= last, "{t:?}");
                last = v;
            }
            assert_eq!(t.apply(f32::NAN), 0.0);
        }
        assert_eq!(ToneMap::Reinhard.apply(1.0), 0.5);
        assert!(ToneMap::Aces.apply(1000.0) > 0.99);
    }

    #[test]
    fn plain_range_is_not_tone_mapped() {
        let img = linear_to_image(2, 1, &[1.0, 0.5, 0.0, 1.0, 0.2, 0.2, 0.2, 1.0], ToneMap::Aces).unwrap();
        assert_eq!(img.rgba(0, 0), [255, 188, 0, 255]);
        let hdr = linear_to_image(2, 1, &[4.0, 0.5, 0.0, 1.0, 0.2, 0.2, 0.2, 1.0], ToneMap::Aces).unwrap();
        assert!(hdr.rgba(0, 0)[0] < 255 && hdr.rgba(0, 0)[1] != 188);
    }
}
