//! GPU texture pixel formats for the DDS decoder: BC1 to BC5 (DXT1 to
//! DXT5, ATI1/ATI2) block compression and the common uncompressed layouts.
//! BC6H and BC7 blocks are decoded by `bptc`. ETC, EAC and ASTC are
//! recognized but not decoded yet. Float formats are tone mapped to 8-bit sRGB, or kept as half floats by
//! [`decode_deep`].

use crate::util::{self, check_size, corrupt, unsupported};
use crate::deep::{DeepFormat, DeepImage, ToneMap, f16_to_f32};
use crate::image::{Error, ImageBuf, Result};

/// A texel layout the decoders can convert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tex {
    Bc1,
    Bc2,
    Bc3,
    Bc4 {
        signed: bool,
    },
    Bc5 {
        signed: bool,
    },
    Bc6h {
        signed: bool,
    },
    Bc7,
    Etc1,
    /// Uncompressed integer pixels: bytes per pixel and one bit mask per
    /// channel (red, green, blue, alpha; zero when absent).
    Masked {
        bytes: u8,
        masks: [u32; 4],
        luminance: bool,
    },
    Rgba16Unorm,
    Rgba16Float,
    Rgba32Float,
    Rgb32Float,
    R16Float,
    Rg16Float,
    R32Float,
    Rg32Float,
    R11G11B10Float,
    Rgb9E5,
}

impl Tex {
    /// Block width, block height and bytes per block (1 x 1 blocks for
    /// uncompressed formats).
    fn block(self) -> (usize, usize, usize) {
        match self {
            Tex::Bc1
            | Tex::Bc4 { .. }
            | Tex::Etc1 => (4, 4, 8),
            Tex::Bc2
            | Tex::Bc3
            | Tex::Bc5 { .. }
            | Tex::Bc6h { .. }
            | Tex::Bc7
            => (4, 4, 16),
            Tex::Masked { bytes, .. } => (1, 1, usize::from(bytes)),
            Tex::Rgba16Unorm | Tex::Rgba16Float | Tex::Rg32Float => (1, 1, 8),
            Tex::Rgba32Float => (1, 1, 16),
            Tex::Rgb32Float => (1, 1, 12),
            Tex::R16Float => (1, 1, 2),
            Tex::Rg16Float | Tex::R32Float | Tex::R11G11B10Float | Tex::Rgb9E5 => (1, 1, 4),
        }
    }

    /// True for formats that decode to linear floating point.
    pub(crate) fn is_hdr(self) -> bool {
        matches!(
            self,
            Tex::Bc6h { .. }
                | Tex::Rgba16Float
                | Tex::Rgba32Float
                | Tex::Rgb32Float
                | Tex::R16Float
                | Tex::Rg16Float
                | Tex::R32Float
                | Tex::Rg32Float
                | Tex::R11G11B10Float
                | Tex::Rgb9E5
        )
    }

    /// True when the format can carry alpha.
    pub(crate) fn has_alpha(self) -> bool {
        match self {
            Tex::Bc1 | Tex::Bc2 | Tex::Bc3 | Tex::Bc7 => true,
            Tex::Rgba16Unorm | Tex::Rgba16Float | Tex::Rgba32Float => true,
            Tex::Masked { masks, .. } => masks[3] != 0,
            _ => false,
        }
    }

    /// Bytes needed for one `w` x `h` image.
    pub(crate) fn size(self, w: u32, h: u32) -> Option<usize> {
        let (bw, bh, bb) = self.block();
        (w as usize)
            .div_ceil(bw)
            .checked_mul((h as usize).div_ceil(bh))?
            .checked_mul(bb)
    }
}

/// Decode one `w` x `h` image stored in `fmt`.
/// `premultiplied`: the colour is stored premultiplied already (DXT2, DXT4).
/// `tone` maps float formats with values above 1.0.
pub(crate) fn decode(fmt: Tex, data: &[u8], w: u32, h: u32, what: &str, premultiplied: bool, tone: ToneMap) -> Result<ImageBuf> {
    let data = texels(fmt, data, w, h, what)?;
    if fmt == Tex::Rgba16Unorm {
        check_size(w, h)?;
        let samples: Vec<u16> = data
            .as_chunks::<2>().0.iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return util::rgba16_image(w, h, &samples);
    }
    if fmt.is_hdr() {
        check_size(w, h)?;
        let px = decode_float(fmt, data, w as usize, h as usize)?;
        crate::deep::linear_to_image(w, h, &px, tone)
    } else {
        let len = check_size(w, h)? * 4;
        let mut out = util::alloc(len, w, h)?;
        decode_ldr(fmt, data, w as usize, &mut out, what)?;
        if premultiplied {
            let px = out.as_chunks::<4>().0.iter().map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]])).collect();
            return ImageBuf::new(w, h, px);
        }
        util::rgba8_image(w, h, out)
    }
}

/// The `w` x `h` image's bytes at the start of `data`.
fn texels<'a>(fmt: Tex, data: &'a [u8], w: u32, h: u32, what: &str) -> Result<&'a [u8]> {
    let need = fmt.size(w, h).ok_or(Error::TooLarge { width: w, height: h })?;
    data.get(..need).ok_or_else(|| corrupt(what, "truncated texture data"))
}

/// Decode keeping deep samples: float formats as half floats, 16-bit
/// unorm as `Rgba16`. `None` for 8-bit formats.
pub(crate) fn decode_deep(fmt: Tex, data: &[u8], w: u32, h: u32, what: &str) -> Result<Option<DeepImage>> {
    if fmt == Tex::Rgba16Unorm {
        let data = texels(fmt, data, w, h, what)?;
        check_size(w, h)?;
        let samples = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return DeepImage::new(w, h, DeepFormat::Rgba16, samples).map(Some);
    }
    if !fmt.is_hdr() {
        return Ok(None);
    }
    let data = texels(fmt, data, w, h, what)?;
    check_size(w, h)?;
    let px = decode_float(fmt, data, w as usize, h as usize)?;
    DeepImage::from_linear(w, h, &px).map(Some)
}

/// Run `f` for each block on several threads; `f` fills a scratch tile of
/// `bw * bh` texels (4 values each) which is then clipped into the image.
fn for_blocks<T: Copy + Default + Send>(
    data: &[u8],
    w: usize,
    (bw, bh, bb): (usize, usize, usize),
    out: &mut [T],
    f: impl Fn(&[u8], &mut [T]) + Sync,
) {
    let bx = w.div_ceil(bw);
    // One band row is one row of blocks.
    util::parallel_rows(out, w * 4 * bh, |by0, band| {
        let mut tile = vec![T::default(); bw * bh * 4];
        let rows = band.len() / (w * 4);
        for by in 0..rows.div_ceil(bh) {
            let y0 = by * bh;
            let blocks = data.chunks_exact(bb).skip((by0 + by) * bx).take(bx);
            for (i, block) in blocks.enumerate() {
                let x0 = i * bw;
                f(block, &mut tile);
                let cols = bw.min(w - x0);
                for ty in 0..bh.min(rows - y0) {
                    let src = &tile[ty * bw * 4..(ty * bw + cols) * 4];
                    let o = ((y0 + ty) * w + x0) * 4;
                    band[o..o + cols * 4].copy_from_slice(src);
                }
            }
        }
    });
}

fn snorm_to_u8(v: f32) -> u8 {
    ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0 + 0.5) as u8
}

fn decode_ldr(fmt: Tex, data: &[u8], w: usize, out: &mut [u8], what: &str) -> Result<()> {
    let block = fmt.block();
    match fmt {
        Tex::Bc1 => for_blocks(data, w, block, out, |b, t| bc1(b, t, true)),
        Tex::Bc2 => for_blocks(data, w, block, out, |b, t| {
            bc1(&b[8..], t, false);
            let bits = u64::from_le_bytes(b[..8].try_into().unwrap_or([0; 8]));
            for (i, px) in t.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px[3] = ((bits >> (4 * i)) & 15) as u8 * 17;
            }
        }),
        Tex::Bc3 => for_blocks(data, w, block, out, |b, t| {
            bc1(&b[8..], t, false);
            let a = bc4(&b[..8], false);
            for (px, v) in t.as_chunks_mut::<4>().0.iter_mut().zip(a) {
                px[3] = v;
            }
        }),
        Tex::Bc4 { signed } => for_blocks(data, w, block, out, |b, t| {
            for (px, g) in t.as_chunks_mut::<4>().0.iter_mut().zip(bc4(b, signed)) {
                px.copy_from_slice(&[g, g, g, 255]);
            }
        }),
        Tex::Bc5 { signed } => for_blocks(data, w, block, out, |b, t| {
            let (r, g) = (bc4(&b[..8], signed), bc4(&b[8..], signed));
            for (i, px) in t.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px.copy_from_slice(&[r[i], g[i], 0, 255]);
            }
        }),
        Tex::Bc7 => for_blocks(data, w, block, out, crate::bptc::bc7),
        Tex::Masked {
            bytes,
            masks,
            luminance,
        } => {
            let fields: Vec<(u32, u32, u32)> = masks
                .iter()
                .map(|&m| {
                    if m == 0 {
                        (0, 0, 0)
                    } else {
                        let s = m.trailing_zeros();
                        (m, s, m >> s)
                    }
                })
                .collect();
            let get = |v: u32, k: usize| {
                let (m, s, max) = fields[k];
                util::scale_to_u8((v & m) >> s, max)
            };
            for (o, p) in out
                .as_chunks_mut::<4>().0.iter_mut()
                .zip(data.chunks_exact(usize::from(bytes)))
            {
                let mut b4 = [0u8; 4];
                b4[..p.len()].copy_from_slice(p);
                let v = u32::from_le_bytes(b4);
                let a = if masks[3] != 0 { get(v, 3) } else { 255 };
                if luminance {
                    let l = get(v, 0);
                    o.copy_from_slice(&[l, l, l, a]);
                } else if masks[0] == 0 && masks[1] == 0 && masks[2] == 0 {
                    o.copy_from_slice(&[255, 255, 255, a]);
                } else {
                    o.copy_from_slice(&[get(v, 0), get(v, 1), get(v, 2), a]);
                }
            }
        }
        other => return Err(unsupported(what, format!("{other:?}"))),
    }
    Ok(())
}

/// Decode a BC1 colour block (8 bytes) into a 4x4 RGBA8 tile. `bc1_alpha`
/// allows the 3-colour mode with transparent black (BC1 only; BC2 and BC3
/// always use 4 colours).
fn bc1(b: &[u8], tile: &mut [u8], bc1_alpha: bool) {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let rgb = |c: u16| {
        let (r, g, bl) = ((c >> 11) as u32 & 31, (c >> 5) as u32 & 63, c as u32 & 31);
        [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (bl << 3) | (bl >> 2)]
    };
    let (a, z) = (rgb(c0), rgb(c1));
    let mix = |wa: u32, wb: u32, d: u32| -> [u8; 4] {
        [((a[0] * wa + z[0] * wb) / d) as u8, ((a[1] * wa + z[1] * wb) / d) as u8, ((a[2] * wa + z[2] * wb) / d) as u8, 255]
    };
    let colors = if c0 > c1 || !bc1_alpha {
        [mix(1, 0, 1), mix(0, 1, 1), mix(2, 1, 3), mix(1, 2, 3)]
    } else {
        [mix(1, 0, 1), mix(0, 1, 1), mix(1, 1, 2), [0, 0, 0, 0]]
    };
    let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, px) in tile.as_chunks_mut::<4>().0.iter_mut().take(16).enumerate() {
        px.copy_from_slice(&colors[((idx >> (2 * i)) & 3) as usize]);
    }
}

/// Decode a BC4 block (8 bytes, also the BC3 alpha block) into 16 values.
fn bc4(b: &[u8], signed: bool) -> [u8; 16] {
    let (e0, e1) = if signed { (b[0] as i8 as i32, b[1] as i8 as i32) } else { (b[0] as i32, b[1] as i32) };
    let mut pal = [0i32; 8];
    pal[0] = e0;
    pal[1] = e1;
    if e0 > e1 {
        for k in 1..7 {
            pal[k + 1] = ((7 - k as i32) * e0 + k as i32 * e1) / 7;
        }
    } else {
        for k in 1..5 {
            pal[k + 1] = ((5 - k as i32) * e0 + k as i32 * e1) / 5;
        }
        (pal[6], pal[7]) = if signed { (-127, 127) } else { (0, 255) };
    }
    let to_u8 = |v: i32| if signed { snorm_to_u8(v.max(-127) as f32 / 127.0) } else { v as u8 };
    let bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = to_u8(pal[((bits >> (3 * i)) & 7) as usize]);
    }
    out
}

/// Unsigned float with `mbits` mantissa bits and a 5-bit exponent (the
/// packed 11 and 10-bit formats).
fn small_float(v: u32, mbits: u32) -> f32 {
    let exp = ((v >> mbits) & 0x1F) as i32;
    let frac = (v & ((1 << mbits) - 1)) as f32;
    let scale = (1u32 << mbits) as f32;
    match exp {
        0 => frac / scale * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + frac / scale) * 2f32.powi(e - 15),
    }
}

fn decode_float(fmt: Tex, data: &[u8], w: usize, h: usize) -> Result<Vec<f32>> {
    let n = w * h;
    let mut out = Vec::new();
    out.try_reserve_exact(n * 4).map_err(|_| Error::TooLarge {
        width: w as u32,
        height: h as u32,
    })?;
    let f32_at = |p: &[u8], i: usize| {
        f32::from_le_bytes([p[4 * i], p[4 * i + 1], p[4 * i + 2], p[4 * i + 3]])
    };
    let h16_at = |p: &[u8], i: usize| f16_to_f32(u16::from_le_bytes([p[2 * i], p[2 * i + 1]]));
    match fmt {
        Tex::Bc6h { signed } => {
            out.resize(n * 4, 0.0);
            for_blocks(data, w, fmt.block(), &mut out, |b, t| crate::bptc::bc6h(b, signed, t));
        }
        Tex::Rgba32Float => {
            for p in data.as_chunks::<16>().0 {
                out.extend_from_slice(&[f32_at(p, 0), f32_at(p, 1), f32_at(p, 2), f32_at(p, 3)]);
            }
        }
        Tex::Rgb32Float => {
            for p in data.as_chunks::<12>().0 {
                out.extend_from_slice(&[f32_at(p, 0), f32_at(p, 1), f32_at(p, 2), 1.0]);
            }
        }
        Tex::Rgba16Float => {
            for p in data.as_chunks::<8>().0 {
                out.extend_from_slice(&[h16_at(p, 0), h16_at(p, 1), h16_at(p, 2), h16_at(p, 3)]);
            }
        }
        Tex::R16Float => {
            for p in data.as_chunks::<2>().0 {
                let v = h16_at(p, 0);
                out.extend_from_slice(&[v, v, v, 1.0]);
            }
        }
        Tex::Rg16Float => {
            for p in data.as_chunks::<4>().0 {
                out.extend_from_slice(&[h16_at(p, 0), h16_at(p, 1), 0.0, 1.0]);
            }
        }
        Tex::R32Float => {
            for p in data.as_chunks::<4>().0 {
                let v = f32_at(p, 0);
                out.extend_from_slice(&[v, v, v, 1.0]);
            }
        }
        Tex::Rg32Float => {
            for p in data.as_chunks::<8>().0 {
                out.extend_from_slice(&[f32_at(p, 0), f32_at(p, 1), 0.0, 1.0]);
            }
        }
        Tex::R11G11B10Float => {
            for p in data.as_chunks::<4>().0 {
                let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                out.extend_from_slice(&[
                    small_float(v & 0x7FF, 6),
                    small_float((v >> 11) & 0x7FF, 6),
                    small_float((v >> 22) & 0x3FF, 5),
                    1.0,
                ]);
            }
        }
        Tex::Rgb9E5 => {
            for p in data.as_chunks::<4>().0 {
                let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                let scale = 2f32.powi((v >> 27) as i32 - 15 - 9);
                out.extend_from_slice(&[
                    (v & 0x1FF) as f32 * scale,
                    ((v >> 9) & 0x1FF) as f32 * scale,
                    ((v >> 18) & 0x1FF) as f32 * scale,
                    1.0,
                ]);
            }
        }
        _ => return Err(unsupported("texture", format!("{fmt:?}"))),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_round_up_to_blocks() {
        assert_eq!(Tex::Bc1.size(5, 5), Some(4 * 8));
        assert_eq!(Tex::Bc7.size(4, 4), Some(16));
        assert_eq!(Tex::Rgba32Float.size(2, 1), Some(32));
    }
}
