//! Colour management, minimal and fast: matrix/TRC ICC profiles (sRGB,
//! Display P3, Adobe RGB, ProPhoto, gray) and the PNG colour chunks
//! (`gAMA`, `cHRM`, `iCCP`, `sRGB`), converted to sRGB on decode.
//!
//! A [`Profile`] says how stored values map to CIE XYZ (D50): one transfer
//! curve per channel, then a 3x3 matrix. A [`Transform`] goes from a
//! profile to sRGB. It is built once per image with small tables, so the
//! per-pixel work is three table reads, a 3x3 multiply and three more
//! table reads, on all cores. When the profile is sRGB (the common case)
//! there is no transform at all; when only the curves differ (a PNG with
//! `gAMA` alone) it is one table read per channel.
//!
//! LUT-based ICC profiles (A2B0 only), CMYK and Lab profiles are not
//! handled: `Profile::from_icc` gives `None` and the pixels stay as they
//! are. [`ColorMode::Raw`] keeps the stored values always.

use crate::deep::{DeepFormat, DeepImage, f16_to_f32, f32_to_f16};
use crate::image::{ImageBuf, unpremul};
use crate::provider::DecodeOptions;
use crate::util::{be16, be32, linear_to_srgb, parallel_rows, premul};

/// What decoders do with colour profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    /// Convert to sRGB when the file has a profile that is not sRGB.
    #[default]
    Srgb,
    /// Keep the stored values (ignore profiles and gamma).
    Raw,
}

type Mat = [[f64; 3]; 3];

/// A transfer curve: stored value (0..1) to linear light.
#[derive(Clone, Debug, PartialEq)]
enum Curve {
    /// `x >= d ? (a x + b)^g + e : c x + f`: the ICC parametric curve,
    /// which also covers plain gamma and the sRGB curve.
    Param { g: f64, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64 },
    /// Samples spread evenly over 0..1, linearly interpolated.
    Table(Vec<f64>),
}

impl Curve {
    fn gamma(g: f64) -> Curve {
        Curve::Param { g, a: 1.0, b: 0.0, c: 0.0, d: 0.0, e: 0.0, f: 0.0 }
    }

    fn srgb() -> Curve {
        Curve::Param { g: 2.4, a: 1.0 / 1.055, b: 0.055 / 1.055, c: 1.0 / 12.92, d: 0.04045, e: 0.0, f: 0.0 }
    }

    fn eval(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Curve::Param { g, a, b, c, d, e, f } => {
                if x >= *d {
                    (a * x + b).max(0.0).powf(*g) + e
                } else {
                    c * x + f
                }
            }
            Curve::Table(t) => {
                let p = x * (t.len() - 1) as f64;
                let i = (p as usize).min(t.len() - 2);
                t[i] + (t[i + 1] - t[i]) * (p - i as f64)
            }
        }
    }
}

/// The colour space of a file: one transfer curve per channel and a matrix
/// from linear RGB to CIE XYZ relative to D50 (the ICC connection space).
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    curves: [Curve; 3],
    to_xyz: Mat,
}

/// sRGB primaries adapted to D50 (Bradford), as in every sRGB ICC profile.
const SRGB_D50: Mat = [
    [0.436_074_7, 0.385_064_9, 0.143_080_4],
    [0.222_504_5, 0.716_878_6, 0.060_616_9],
    [0.013_932_2, 0.097_104_5, 0.714_173_3],
];

impl Profile {
    /// The sRGB profile.
    pub fn srgb() -> Profile {
        Profile { curves: [Curve::srgb(), Curve::srgb(), Curve::srgb()], to_xyz: SRGB_D50 }
    }

    /// sRGB primaries with a plain power curve: stored = linear^(1/gamma).
    /// A PNG `gAMA` of 45455 is gamma 2.2.
    pub fn from_gamma(gamma: f64) -> Profile {
        let c = Curve::gamma(gamma);
        Profile { curves: [c.clone(), c.clone(), c], to_xyz: SRGB_D50 }
    }

    /// Primaries and white point as CIE xy chromaticities (the PNG `cHRM`
    /// chunk) with a power curve. `None` for degenerate values.
    pub fn from_chromaticities(white: [f64; 2], red: [f64; 2], green: [f64; 2], blue: [f64; 2], gamma: f64) -> Option<Profile> {
        let xyz = |c: [f64; 2]| -> Option<[f64; 3]> {
            (c[1] > 1e-6 && c[0] >= 0.0 && c[1] <= 1.0).then(|| [c[0] / c[1], 1.0, (1.0 - c[0] - c[1]) / c[1]])
        };
        let (r, g, b, w) = (xyz(red)?, xyz(green)?, xyz(blue)?, xyz(white)?);
        let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
        // scale the primaries so that RGB (1, 1, 1) is the white point
        let s = mul_vec(&invert(&m)?, w);
        let to_xyz = std::array::from_fn(|i| std::array::from_fn(|j| m[i][j] * s[j]));
        let to_xyz = mul(&bradford(w, D50)?, &to_xyz);
        let c = Curve::gamma(gamma);
        Some(Profile { curves: [c.clone(), c.clone(), c], to_xyz })
    }

    /// The same primaries with the sRGB curve.
    pub(crate) fn with_srgb_curves(self) -> Profile {
        Profile { curves: [Curve::srgb(), Curve::srgb(), Curve::srgb()], ..self }
    }

    /// Parse an ICC profile (version 2 or 4). `None` for profiles that are
    /// not RGB or gray matrix/TRC profiles (CMYK, Lab, LUT-only), or broken
    /// ones.
    pub fn from_icc(data: &[u8]) -> Option<Profile> {
        if data.len() < 132 || data.get(36..40)? != b"acsp" || data.get(20..24)? != b"XYZ " {
            return None;
        }
        let space = data.get(16..20)?;
        let count = be32(data, 128)? as usize;
        let tag = |sig: &[u8; 4]| -> Option<&[u8]> {
            (0..count.min(256)).find_map(|i| {
                let e = 132 + 12 * i;
                if data.get(e..e + 4)? != sig {
                    return None;
                }
                let (off, len) = (be32(data, e + 4)? as usize, be32(data, e + 8)? as usize);
                data.get(off..off.checked_add(len)?)
            })
        };
        match space {
            b"RGB " => {
                let col = |sig| xyz_tag(tag(sig)?);
                let (r, g, b) = (col(b"rXYZ")?, col(b"gXYZ")?, col(b"bXYZ")?);
                let to_xyz = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
                invert(&to_xyz)?;
                let curves = [curve_tag(tag(b"rTRC")?)?, curve_tag(tag(b"gTRC")?)?, curve_tag(tag(b"bTRC")?)?];
                Some(Profile { curves, to_xyz })
            }
            b"GRAY" => {
                // gray maps to the white point's axis: keep R = G = B
                let k = curve_tag(tag(b"kTRC")?)?;
                Some(Profile { curves: [k.clone(), k.clone(), k], to_xyz: SRGB_D50 })
            }
            _ => None,
        }
    }

    /// True when the profile is sRGB (within 8-bit rounding), so no
    /// conversion is needed.
    pub fn is_srgb(&self) -> bool {
        matrix_is_srgb(&self.to_xyz) && self.curves.iter().all(curve_is_srgb)
    }
}

/// One s15Fixed16 number.
fn s15(d: &[u8], at: usize) -> Option<f64> {
    Some(be32(d, at)? as i32 as f64 / 65536.0)
}

fn xyz_tag(d: &[u8]) -> Option<[f64; 3]> {
    (d.get(..4)? == b"XYZ ").then_some(())?;
    Some([s15(d, 8)?, s15(d, 12)?, s15(d, 16)?])
}

fn curve_tag(d: &[u8]) -> Option<Curve> {
    match d.get(..4)? {
        b"curv" => {
            let n = be32(d, 8)? as usize;
            match n {
                0 => Some(Curve::gamma(1.0)),
                1 => Some(Curve::gamma(be16(d, 12)? as f64 / 256.0)),
                _ => {
                    let t: Option<Vec<f64>> = (0..n.min(65536)).map(|i| Some(be16(d, 12 + 2 * i)? as f64 / 65535.0)).collect();
                    Some(Curve::Table(t?))
                }
            }
        }
        b"para" => {
            let kind = be16(d, 8)?;
            let p = |i: usize| s15(d, 12 + 4 * i);
            let g = p(0)?;
            let curve = match kind {
                0 => Curve::gamma(g),
                1 | 2 => {
                    let (a, b) = (p(1)?, p(2)?);
                    let c = if kind == 2 { p(3)? } else { 0.0 };
                    if a == 0.0 {
                        return None;
                    }
                    Curve::Param { g, a, b, c: 0.0, d: -b / a, e: c, f: c }
                }
                3 => Curve::Param { g, a: p(1)?, b: p(2)?, c: p(3)?, d: p(4)?, e: 0.0, f: 0.0 },
                4 => Curve::Param { g, a: p(1)?, b: p(2)?, c: p(3)?, d: p(4)?, e: p(5)?, f: p(6)? },
                _ => return None,
            };
            Some(curve)
        }
        _ => None,
    }
}

fn matrix_is_srgb(m: &Mat) -> bool {
    m.iter().flatten().zip(SRGB_D50.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.003)
}

fn curve_is_srgb(c: &Curve) -> bool {
    let s = Curve::srgb();
    (0..=64).all(|i| {
        let x = i as f64 / 64.0;
        (c.eval(x) - s.eval(x)).abs() * 255.0 < 0.5
    })
}

const D50: [f64; 3] = [0.9642, 1.0, 0.8249];

/// The Bradford chromatic adaptation from white point `from` to `to` (XYZ).
fn bradford(from: [f64; 3], to: [f64; 3]) -> Option<Mat> {
    const B: Mat = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
    let (s, d) = (mul_vec(&B, from), mul_vec(&B, to));
    if s.iter().any(|v| v.abs() < 1e-9) {
        return None;
    }
    let scale = [[d[0] / s[0], 0.0, 0.0], [0.0, d[1] / s[1], 0.0], [0.0, 0.0, d[2] / s[2]]];
    Some(mul(&invert(&B)?, &mul(&scale, &B)))
}

fn mul(a: &Mat, b: &Mat) -> Mat {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn mul_vec(m: &Mat, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn invert(m: &Mat) -> Option<Mat> {
    let c = |i: usize, j: usize| m[(i + 1) % 3][(j + 1) % 3] * m[(i + 2) % 3][(j + 2) % 3] - m[(i + 1) % 3][(j + 2) % 3] * m[(i + 2) % 3][(j + 1) % 3];
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    // the inverse is the transposed cofactor matrix over the determinant
    Some(std::array::from_fn(|i| std::array::from_fn(|j| c(j, i) / det)))
}

/// Linear light in this many steps for the output table.
const OUT_STEPS: usize = 4096;

/// A conversion to sRGB, built once per image (or animation).
pub struct Transform {
    /// Stored value to linear light, per channel (256 entries each).
    input: [[f32; 256]; 3],
    /// Linear sRGB primaries from the source's linear RGB; `None` when the
    /// primaries are the same and only the curves change.
    matrix: Option<[[f32; 3]; 3]>,
    /// Linear 0..1 to sRGB 8-bit.
    output: Box<[u8; OUT_STEPS + 1]>,
    /// Only the curves change: stored 8-bit value to sRGB 8-bit.
    direct: [[u8; 256]; 3],
    profile: Profile,
}

impl Transform {
    /// The conversion from `profile` to sRGB. `None` when there is nothing
    /// to do: no profile, an sRGB profile, or `ColorMode::Raw`.
    pub fn new(profile: Option<&Profile>, options: &DecodeOptions) -> Option<Transform> {
        let profile = profile?;
        if options.color == ColorMode::Raw || profile.is_srgb() {
            return None;
        }
        let input: [[f32; 256]; 3] = std::array::from_fn(|c| std::array::from_fn(|i| profile.curves[c].eval(i as f64 / 255.0) as f32));
        let matrix = (!matrix_is_srgb(&profile.to_xyz)).then(|| {
            let to_srgb = invert(&SRGB_D50).map(|inv| mul(&inv, &profile.to_xyz)).unwrap_or(IDENTITY);
            to_srgb.map(|row| row.map(|v| v as f32))
        });
        let output: Box<[u8; OUT_STEPS + 1]> = Box::new(std::array::from_fn(|i| (linear_to_srgb(i as f32 / OUT_STEPS as f32) * 255.0 + 0.5) as u8));
        let direct = std::array::from_fn(|c| std::array::from_fn(|i| output[lin_index(input[c][i])]));
        Some(Transform { input, matrix, output, direct, profile: profile.clone() })
    }

    /// Convert an 8-bit image in place.
    pub fn apply(&self, image: &mut ImageBuf) {
        let w = image.width() as usize;
        parallel_rows(image.pixels_mut(), w, |_, band| {
            for p in band.iter_mut() {
                let a = *p >> 24;
                if a == 0 {
                    continue;
                }
                let [r, g, b, _] = if a == 255 { [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, 255] } else { unpremul(*p) };
                let [r, g, b] = self.rgb(r, g, b);
                *p = premul(r, g, b, a as u8);
            }
        });
    }

    #[inline]
    fn rgb(&self, r: u8, g: u8, b: u8) -> [u8; 3] {
        let Some(m) = &self.matrix else {
            return [self.direct[0][r as usize], self.direct[1][g as usize], self.direct[2][b as usize]];
        };
        let v = [self.input[0][r as usize], self.input[1][g as usize], self.input[2][b as usize]];
        let o = |row: &[f32; 3]| self.output[lin_index(row[0] * v[0] + row[1] * v[1] + row[2] * v[2])];
        [o(&m[0]), o(&m[1]), o(&m[2])]
    }

    /// Convert a deep image in place. `Rgba16` samples go through the
    /// curves at full precision; `RgbaF16` samples are linear already, so
    /// only the primaries change.
    pub fn apply_deep(&self, image: &mut DeepImage) {
        let format = image.format();
        let w = image.width() as usize;
        let m = self.matrix.unwrap_or(IDENTITY.map(|row| row.map(|v| v as f32)));
        let curves = &self.profile.curves;
        parallel_rows(image.samples_mut(), w * 4, |_, band| {
            for s in band.as_chunks_mut::<4>().0 {
                let lin: [f32; 3] = match format {
                    DeepFormat::Rgba16 => std::array::from_fn(|c| curves[c].eval(s[c] as f64 / 65535.0) as f32),
                    DeepFormat::RgbaF16 => std::array::from_fn(|c| f16_to_f32(s[c])),
                };
                for (c, row) in m.iter().enumerate() {
                    let v = row[0] * lin[0] + row[1] * lin[1] + row[2] * lin[2];
                    s[c] = match format {
                        DeepFormat::Rgba16 => (linear_to_srgb(v) * 65535.0 + 0.5) as u16,
                        DeepFormat::RgbaF16 => f32_to_f16(v),
                    };
                }
            }
        });
    }
}

const IDENTITY: Mat = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[inline(always)]
fn lin_index(v: f32) -> usize {
    // NaN and negatives go to 0 (the cast saturates), large values to the end
    ((v * OUT_STEPS as f32 + 0.5) as usize).min(OUT_STEPS)
}

/// Convert `image` from `profile` to sRGB (see [`Transform::new`]).
pub(crate) fn convert(mut image: ImageBuf, profile: Option<&Profile>, options: &DecodeOptions) -> ImageBuf {
    if let Some(t) = Transform::new(profile, options) {
        t.apply(&mut image);
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Display P3 primaries adapted to D50.
    const P3_D50: Mat = [[0.515_1, 0.292_0, 0.157_0], [0.241_2, 0.692_2, 0.066_6], [-0.001_1, 0.041_9, 0.784_1]];

    fn p3() -> Profile {
        Profile { curves: [Curve::srgb(), Curve::srgb(), Curve::srgb()], to_xyz: P3_D50 }
    }

    #[test]
    fn srgb_needs_no_transform() {
        let opts = DecodeOptions::default();
        assert!(Profile::srgb().is_srgb());
        let chrm = Profile::from_chromaticities([0.3127, 0.329], [0.64, 0.33], [0.3, 0.6], [0.15, 0.06], 2.4).unwrap();
        assert!(matrix_is_srgb(&chrm.to_xyz), "{:?}", chrm.to_xyz);
        assert!(chrm.with_srgb_curves().is_srgb());
        assert!(Transform::new(None, &opts).is_none());
        assert!(Transform::new(Some(&Profile::srgb()), &opts).is_none());
        // a table curve sampled from the sRGB curve is sRGB too
        let t: Vec<f64> = (0..1024).map(|i| Curve::srgb().eval(i as f64 / 1023.0)).collect();
        assert!(curve_is_srgb(&Curve::Table(t)));
    }

    #[test]
    fn display_p3_to_srgb() {
        let t = Transform::new(Some(&p3()), &DecodeOptions::default()).unwrap();
        // P3 red is redder than sRGB red: green and blue go below 0 (clipped)
        assert_eq!(t.rgb(255, 0, 0), [255, 0, 0]);
        // white and gray stay neutral
        assert_eq!(t.rgb(255, 255, 255), [255, 255, 255]);
        let g = t.rgb(128, 128, 128);
        assert!(g.iter().all(|&v| v.abs_diff(128) <= 1), "{g:?}");
        // a mid P3 green gets more saturated in sRGB
        let [r, g, b] = t.rgb(100, 180, 100);
        assert!(r < 100 && g > 180 && b < 100, "{r} {g} {b}");
        let raw = DecodeOptions { color: ColorMode::Raw, ..Default::default() };
        assert!(Transform::new(Some(&p3()), &raw).is_none());
    }

    #[test]
    fn gamma_only_uses_the_direct_tables() {
        // stored with gamma 1.0 (linear): mid values get brighter in sRGB
        let t = Transform::new(Some(&Profile::from_gamma(1.0)), &DecodeOptions::default()).unwrap();
        assert!(t.matrix.is_none());
        assert_eq!(t.rgb(0, 255, 51), [0, 255, (linear_to_srgb(0.2) * 255.0 + 0.5) as u8]);
        let mut img = ImageBuf::new(2, 1, vec![0xFF33_3333, 0x8019_1919]).unwrap();
        t.apply(&mut img);
        assert_eq!(img.rgba(0, 0)[0], 124);
        assert!(img.rgba(1, 0)[0].abs_diff(124) <= 2 && img.rgba(1, 0)[3] == 128);
    }

    #[test]
    fn deep_images_convert_too() {
        let t = Transform::new(Some(&p3()), &DecodeOptions::default()).unwrap();
        let mut d = DeepImage::new(1, 1, DeepFormat::Rgba16, vec![65535, 0, 0, 65535]).unwrap();
        t.apply_deep(&mut d);
        assert_eq!((d.samples()[0], d.samples()[3]), (65535, 65535));
        let mut f = DeepImage::new(1, 1, DeepFormat::RgbaF16, vec![f32_to_f16(1.0); 4]).unwrap();
        t.apply_deep(&mut f);
        let v = f.rgba_f32(0, 0);
        assert!(v.iter().all(|c| (c - 1.0).abs() < 0.01), "{v:?}");
    }
}
