//! QOI ("Quite OK Image") decoder, written from the QOI 1.0 specification.

use crate::image::{ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{DecodeOptions, DecoderProvider, Source};
use crate::util::{self, be32, corrupt, premul};

const FORMAT: &str = "qoi";

/// Decodes QOI files.
#[derive(Clone, Copy, Debug, Default)]
pub struct QoiDecoder;

fn header(d: &[u8]) -> Result<(u32, u32, u8)> {
    if d.len() < 14 || &d[..4] != b"qoif" {
        return Err(corrupt(FORMAT, "bad header"));
    }
    let (w, h, channels) = (be32(d, 4).unwrap_or(0), be32(d, 8).unwrap_or(0), d[12]);
    if !matches!(channels, 3 | 4) {
        return Err(corrupt(FORMAT, "bad channel count"));
    }
    Ok((w, h, channels))
}

impl DecoderProvider for QoiDecoder {
    fn id(&self) -> &'static str {
        FORMAT
    }
    fn name(&self) -> &'static str {
        "QOI image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["qoi"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"qoif")
    }
    fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        let (width, height, channels) = header(source.bytes())?;
        Ok(ImageMeta { width, height, format: FORMAT, has_alpha: channels == 4, orientation: Orientation::Normal })
    }
    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf> {
        options.cancel.check()?;
        decode(source.bytes())
    }
}

fn decode(d: &[u8]) -> Result<ImageBuf> {
    let (w, h, _) = header(d)?;
    let n = util::check_size(w, h)?;
    // Every pixel costs at least 1/62 of a byte (a run): refuse files far
    // too short for their size before allocating.
    if (d.len() - 14).saturating_mul(62) < n {
        return Err(corrupt(FORMAT, "truncated data"));
    }
    let mut px = util::alloc::<u32>(n, w, h)?;
    let mut index = [[0u8; 4]; 64];
    let mut c = [0u8, 0, 0, 255];
    let mut p = 14;
    let mut i = 0;
    let byte = |p: usize| d.get(p).copied().ok_or_else(|| corrupt(FORMAT, "truncated data"));
    while i < n {
        let b = byte(p)?;
        p += 1;
        let mut run = 1;
        match b {
            0xFE => {
                c[..3].copy_from_slice(d.get(p..p + 3).ok_or_else(|| corrupt(FORMAT, "truncated data"))?);
                p += 3;
            }
            0xFF => {
                c.copy_from_slice(d.get(p..p + 4).ok_or_else(|| corrupt(FORMAT, "truncated data"))?);
                p += 4;
            }
            _ => match b >> 6 {
                0 => c = index[b as usize],
                1 => {
                    c[0] = c[0].wrapping_add((b >> 4) & 3).wrapping_sub(2);
                    c[1] = c[1].wrapping_add((b >> 2) & 3).wrapping_sub(2);
                    c[2] = c[2].wrapping_add(b & 3).wrapping_sub(2);
                }
                2 => {
                    let b2 = byte(p)?;
                    p += 1;
                    let dg = (b & 0x3F).wrapping_sub(32);
                    c[0] = c[0].wrapping_add(dg).wrapping_add(b2 >> 4).wrapping_sub(8);
                    c[1] = c[1].wrapping_add(dg);
                    c[2] = c[2].wrapping_add(dg).wrapping_add(b2 & 15).wrapping_sub(8);
                }
                _ => run = (b & 0x3F) as usize + 1,
            },
        }
        let slot = (c[0] as usize * 3 + c[1] as usize * 5 + c[2] as usize * 7 + c[3] as usize * 11) % 64;
        index[slot] = c;
        let v = premul(c[0], c[1], c[2], c[3]);
        let end = (i + run).min(n);
        px[i..end].fill(v);
        i = end;
    }
    ImageBuf::new(w, h, px)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(w: u32, h: u32, ops: &[u8]) -> Vec<u8> {
        let mut v = b"qoif".to_vec();
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&[4, 0]);
        v.extend_from_slice(ops);
        v.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        v
    }

    #[test]
    fn decodes_every_op() {
        // RGBA red, run of 2, DIFF (+1,+0,-1), LUMA (dg +4, dr-dg 0, db-dg 0),
        // INDEX back to red, RGB green.
        let red_slot = (255 * 3 + 255 * 11) % 64;
        let ops = [0xFF, 255, 0, 0, 255, 0xC1, 0x40 | (3 << 4) | (2 << 2) | 1, 0x80 | 36, 0x88, red_slot as u8, 0xFE, 0, 255, 0];
        let img = decode(&file(7, 1, &ops)).unwrap();
        let px: Vec<[u8; 4]> = (0..7).map(|x| img.rgba(x, 0)).collect();
        assert_eq!(px[0], [255, 0, 0, 255]);
        assert_eq!(px[2], [255, 0, 0, 255]);
        assert_eq!(px[3], [0, 0, 255, 255]);
        assert_eq!(px[4], [4, 4, 3, 255]);
        assert_eq!(px[5], [255, 0, 0, 255]);
        assert_eq!(px[6], [0, 255, 0, 255]);
    }

    #[test]
    fn broken_files_fail() {
        assert!(decode(b"qoif").is_err());
        assert!(decode(&file(1000, 1000, &[0xFF])).is_err());
        assert!(decode(&file(0, 5, &[])).is_err());
    }
}
