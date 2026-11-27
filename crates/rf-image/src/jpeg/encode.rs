//! A baseline JPEG encoder: YCbCr with 4:2:0 chroma (4:4:4 from quality
//! 90 up), or one gray channel when every pixel is gray; the standard
//! quantization tables scaled by the quality (as libjpeg does) and the
//! standard Huffman tables. JPEG has no alpha: a transparent pixel is
//! stored over black.

use super::ZIGZAG;
use crate::image::{Error, ImageBuf, Result};
use crate::provider::{EncodeOptions, EncoderProvider};
use std::io::Write;

/// Writes baseline JPEG files.
#[derive(Clone, Copy, Debug, Default)]
pub struct JpegEncoder;

impl EncoderProvider for JpegEncoder {
    fn id(&self) -> &'static str {
        "jpeg"
    }
    fn name(&self) -> &'static str {
        "JPEG image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["jpg", "jpeg"]
    }
    fn supports_alpha(&self) -> bool {
        false
    }
    fn has_quality(&self) -> bool {
        true
    }
    fn encode(&self, image: &ImageBuf, options: &EncodeOptions, out: &mut dyn Write) -> Result<()> {
        out.write_all(&encode(image, options.quality)?)?;
        Ok(())
    }
}

/// The luminance table of the JPEG standard (Annex K), natural order.
const LUMA_Q: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37,
    56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// The chrominance table of the JPEG standard, natural order.
const CHROMA_Q: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_LUMA_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1,
    0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56,
    0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85,
    0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa,
    0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6,
    0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9,
    0xfa,
];
const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHROMA_VALS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42,
    0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19,
    0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55,
    0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83,
    0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8,
    0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4,
    0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9,
    0xfa,
];

/// A Huffman table as codes by symbol: (code, length).
struct Codes([(u16, u8); 256]);

impl Codes {
    fn new(bits: &[u8; 16], vals: &[u8]) -> Codes {
        let mut out = [(0u16, 0u8); 256];
        let (mut code, mut k) = (0u16, 0);
        for (len, &n) in bits.iter().enumerate() {
            for _ in 0..n {
                out[vals[k] as usize] = (code, len as u8 + 1);
                code += 1;
                k += 1;
            }
            code <<= 1;
        }
        Codes(out)
    }
}

/// Bits to bytes, with a 0 after each 0xFF byte.
struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u32, len: u32) {
        if len == 0 {
            return;
        }
        self.acc = (self.acc << len) | (value & ((1 << len) - 1));
        self.n += len;
        while self.n >= 8 {
            self.n -= 8;
            let b = (self.acc >> self.n) as u8;
            self.out.push(b);
            if b == 0xFF {
                self.out.push(0);
            }
        }
    }

    fn code(&mut self, codes: &Codes, symbol: u8) {
        let (c, l) = codes.0[symbol as usize];
        self.put(c as u32, l as u32);
    }

    /// Pad the last byte with 1 bits.
    fn flush(&mut self) {
        let pad = (8 - self.n % 8) % 8;
        self.put((1 << pad) - 1, pad);
    }
}

/// The bit count of `v` and its bits as JPEG stores them.
fn magnitude(v: i32) -> (u32, u32) {
    let size = 32 - v.unsigned_abs().leading_zeros();
    let bits = if v < 0 { (v - 1) as u32 } else { v as u32 };
    (size, bits & ((1u32 << size) - 1))
}

/// One component's tables and DC prediction.
struct Channel<'a> {
    q: [f32; 64],
    dc: &'a Codes,
    ac: &'a Codes,
    pred: i32,
}

/// `cos[u][x]`: C(u) / 2 * cos((2x + 1) u pi / 16).
fn dct_table() -> [[f32; 8]; 8] {
    std::array::from_fn(|u| {
        std::array::from_fn(|x| {
            let c = if u == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
            (c / 2.0 * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos()) as f32
        })
    })
}

/// Forward DCT, quantization and Huffman coding of one block of samples
/// (level shifted: -128 to 127).
fn block(bits: &mut Bits, ch: &mut Channel<'_>, cos: &[[f32; 8]; 8], s: &[[f32; 8]; 8]) {
    let mut rows = [[0f32; 8]; 8];
    for y in 0..8 {
        for u in 0..8 {
            rows[y][u] = (0..8).map(|x| cos[u][x] * s[y][x]).sum();
        }
    }
    let mut q = [0i32; 64];
    for v in 0..8 {
        for u in 0..8 {
            let f: f32 = (0..8).map(|y| cos[v][y] * rows[y][u]).sum();
            q[v * 8 + u] = (f / ch.q[v * 8 + u]).round() as i32;
        }
    }
    let dc = q[0];
    let (size, v) = magnitude(dc - ch.pred);
    ch.pred = dc;
    bits.code(ch.dc, size as u8);
    bits.put(v, size);
    let mut run = 0;
    for &z in &ZIGZAG[1..] {
        let c = q[z as usize];
        if c == 0 {
            run += 1;
            continue;
        }
        while run >= 16 {
            bits.code(ch.ac, 0xF0);
            run -= 16;
        }
        let (size, v) = magnitude(c);
        bits.code(ch.ac, (run << 4) as u8 | size as u8);
        bits.put(v, size);
        run = 0;
    }
    if run > 0 {
        bits.code(ch.ac, 0);
    }
}

/// A quantization table for `quality` (1 to 100), as libjpeg scales it.
fn scaled(base: &[u8; 64], quality: u8) -> [u8; 64] {
    let q = quality.clamp(1, 100) as u32;
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    base.map(|b| ((b as u32 * scale + 50) / 100).clamp(1, 255) as u8)
}

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
    out.extend_from_slice(body);
}

/// Encode `image` as a baseline JPEG file.
pub fn encode(image: &ImageBuf, quality: u8) -> Result<Vec<u8>> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    if w > 65535 || h > 65535 {
        return Err(Error::Invalid("image too large for JPEG".into()));
    }
    let px = image.pixels();
    let gray = px.iter().all(|&p| {
        let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
        r == g && g == b
    });
    // samples per component, full size, level shifted
    let rgb = |p: u32| (((p >> 16) & 255) as f32, ((p >> 8) & 255) as f32, (p & 255) as f32);
    let plane = |f: &dyn Fn(f32, f32, f32) -> f32| -> Vec<f32> {
        px.iter().map(|&p| {
            let (r, g, b) = rgb(p);
            f(r, g, b) - 128.0
        }).collect()
    };
    let y = plane(&|r, g, b| 0.299 * r + 0.587 * g + 0.114 * b);
    let (cb, cr) = if gray {
        (Vec::new(), Vec::new())
    } else {
        (plane(&|r, g, b| -0.168_736 * r - 0.331_264 * g + 0.5 * b + 128.0), plane(&|r, g, b| 0.5 * r - 0.418_688 * g - 0.081_312 * b + 128.0))
    };
    let sub = !gray && quality < 90;
    let lq = scaled(&LUMA_Q, quality);
    let cq = scaled(&CHROMA_Q, quality);

    let mut out = Vec::with_capacity(w * h / 4 + 1024);
    out.extend_from_slice(&[0xFF, 0xD8]);
    segment(&mut out, 0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    let mut dqt = vec![0u8];
    dqt.extend(ZIGZAG.iter().map(|&z| lq[z as usize]));
    if !gray {
        dqt.push(1);
        dqt.extend(ZIGZAG.iter().map(|&z| cq[z as usize]));
    }
    segment(&mut out, 0xDB, &dqt);
    let nc: u8 = if gray { 1 } else { 3 };
    let mut sof = vec![8];
    sof.extend_from_slice(&(h as u16).to_be_bytes());
    sof.extend_from_slice(&(w as u16).to_be_bytes());
    sof.push(nc);
    sof.extend_from_slice(&[1, if sub { 0x22 } else { 0x11 }, 0]);
    if !gray {
        sof.extend_from_slice(&[2, 0x11, 1, 3, 0x11, 1]);
    }
    segment(&mut out, 0xC0, &sof);
    let mut dht = Vec::new();
    let mut table = |class_id: u8, bits: &[u8; 16], vals: &[u8]| {
        dht.push(class_id);
        dht.extend_from_slice(bits);
        dht.extend_from_slice(vals);
    };
    table(0x00, &DC_LUMA_BITS, &DC_VALS);
    table(0x10, &AC_LUMA_BITS, &AC_LUMA_VALS);
    if !gray {
        table(0x01, &DC_CHROMA_BITS, &DC_VALS);
        table(0x11, &AC_CHROMA_BITS, &AC_CHROMA_VALS);
    }
    segment(&mut out, 0xC4, &dht);
    let mut sos = vec![nc, 1, 0x00];
    if !gray {
        sos.extend_from_slice(&[2, 0x11, 3, 0x11]);
    }
    sos.extend_from_slice(&[0, 63, 0]);
    segment(&mut out, 0xDA, &sos);

    let (dcl, acl) = (Codes::new(&DC_LUMA_BITS, &DC_VALS), Codes::new(&AC_LUMA_BITS, &AC_LUMA_VALS));
    let (dcc, acc) = (Codes::new(&DC_CHROMA_BITS, &DC_VALS), Codes::new(&AC_CHROMA_BITS, &AC_CHROMA_VALS));
    let q = |t: &[u8; 64]| t.map(|v| v as f32);
    let mut chans = [
        Channel { q: q(&lq), dc: &dcl, ac: &acl, pred: 0 },
        Channel { q: q(&cq), dc: &dcc, ac: &acc, pred: 0 },
        Channel { q: q(&cq), dc: &dcc, ac: &acc, pred: 0 },
    ];
    let cos = dct_table();
    let mut bits = Bits { out, acc: 0, n: 0 };
    // an 8 x 8 block of a plane at (x0, y0); `step` samples are averaged
    // per block sample (2 for 4:2:0 chroma); edges repeat the last sample
    let take = |plane: &[f32], x0: usize, y0: usize, step: usize| -> [[f32; 8]; 8] {
        std::array::from_fn(|by| {
            std::array::from_fn(|bx| {
                let mut sum = 0.0;
                for dy in 0..step {
                    for dx in 0..step {
                        let (x, yy) = ((x0 + bx * step + dx).min(w - 1), (y0 + by * step + dy).min(h - 1));
                        sum += plane[yy * w + x];
                    }
                }
                sum / (step * step) as f32
            })
        })
    };
    let mcu = if sub { 16 } else { 8 };
    for my in (0..h).step_by(mcu) {
        for mx in (0..w).step_by(mcu) {
            for by in (0..mcu).step_by(8) {
                for bx in (0..mcu).step_by(8) {
                    block(&mut bits, &mut chans[0], &cos, &take(&y, mx + bx, my + by, 1));
                }
            }
            if !gray {
                let step = mcu / 8;
                block(&mut bits, &mut chans[1], &cos, &take(&cb, mx, my, step));
                block(&mut bits, &mut chans[2], &cos, &take(&cr, mx, my, step));
            }
        }
    }
    bits.flush();
    let mut out = bits.out;
    out.extend_from_slice(&[0xFF, 0xD9]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_files_decode_close_to_the_source() {
        let px: Vec<u32> = (0..61 * 43)
            .map(|i| {
                let (x, y) = (i % 61, i / 61);
                0xFF00_0000 | ((x * 4) << 16) | ((y * 5) << 8) | ((x + y) * 2)
            })
            .collect();
        let img = ImageBuf::new(61, 43, px).unwrap();
        let gray = ImageBuf::new(20, 9, (0..180).map(|i| 0xFF00_0000 | ((i as u32 % 200) * 0x10101)).collect()).unwrap();
        for (img, quality) in [(&img, 75), (&img, 95), (&gray, 85)] {
            let file = encode(img, quality).unwrap();
            let back = crate::decode(&file).unwrap();
            assert_eq!((back.width(), back.height()), (img.width(), img.height()));
            let err: u64 = img.pixels().iter().zip(back.pixels()).map(|(&a, &b)| (0..3).map(|s| ((a >> (s * 8)) & 255).abs_diff((b >> (s * 8)) & 255) as u64).sum::<u64>()).sum();
            let mean = err as f64 / (img.pixels().len() * 3) as f64;
            assert!(mean < 3.0, "quality {quality}: mean error {mean}");
        }
    }
}
