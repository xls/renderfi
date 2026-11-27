//! JPEG decoder: baseline, extended and progressive JPEG with Huffman or
//! arithmetic coding, 8 or 12-bit samples, and lossless JPEG (SOF3,
//! through the lossless decoder).
//!
//! - any chroma subsampling (4:4:4, 4:2:2, 4:2:0, 4:4:0, 4:1:1...); 4:2:2,
//!   4:2:0 and 4:4:0 chroma is upsampled smoothly ("fancy" upsampling, as libjpeg
//!   does), other ratios by repeating samples;
//! - restart markers;
//! - grayscale, YCbCr, RGB, CMYK and YCCK (Adobe);
//! - the ICC profile (APP2) is converted to sRGB, the EXIF orientation is
//!   applied;
//! - 12-bit files keep their precision through [`DecoderProvider::decode_deep`].
//!
//! How it runs: the entropy decoder writes quantized coefficients, one MCU
//! row at a time; worker threads turn finished rows into samples (inverse
//! DCT) and finished samples into pixels (upsampling and colour
//! conversion). A sequential file with all components in one scan goes
//! through this pipeline as it is decoded, and when it has restart markers,
//! parts of it are entropy decoded on several threads. Other files
//! (progressive, or one scan per component) are entropy decoded first.
//!
//! The inverse DCT works in f32 (`jpeg/idct.rs`), so it cannot overflow on
//! hostile data; it uses SIMD when the CPU has it (`jpeg/simd.rs`).
//!
//! Decoding at a smaller size (`DecodeOptions::target`): each 8 x 8 block
//! becomes 4 x 4, 2 x 2 or 1 x 1 samples, made from its lowest
//! frequencies (`idct::Reduced`). The entropy decoding is the same, but
//! the inverse DCT, the upsampling, the colour conversion and the memory
//! shrink with the square of the scale.
//! Hierarchical and lossless arithmetic files are not supported.

mod arith;
mod encode;
mod idct;
mod simd;

use crate::color::{Profile, Transform};
use crate::deep::{DeepFormat, DeepImage};
use crate::image::{Error, ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{CancelToken, DecodeOptions, DecoderProvider, Source};
use crate::util::{self, be16, corrupt, opaque, unsupported};
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};

pub use encode::{JpegEncoder, encode};

const FORMAT: &str = "jpeg";

/// Decodes JPEG files.
#[derive(Clone, Copy, Debug, Default)]
pub struct JpegDecoder;

impl DecoderProvider for JpegDecoder {
    fn id(&self) -> &'static str {
        FORMAT
    }
    fn name(&self) -> &'static str {
        "JPEG image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["jpg", "jpeg", "jpe", "jfif"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(&[0xFF, 0xD8, 0xFF])
    }
    fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        let d = source.bytes();
        let mut orientation = Orientation::Normal;
        let mut pos = 2;
        if !d.starts_with(&[0xFF, 0xD8]) {
            return Err(corrupt(FORMAT, "not a JPEG file"));
        }
        while let Some((m, body, next)) = next_segment(d, pos)? {
            match m {
                0xE1 if body.starts_with(b"Exif\0\0") => orientation = crate::exif::orientation_from_exif(body),
                _ if is_sof(m) => {
                    let (h, w) = (be16(body, 1).unwrap_or(0) as u32, be16(body, 3).unwrap_or(0) as u32);
                    let (width, height) = orientation.oriented(w, h);
                    return Ok(ImageMeta { width, height, format: FORMAT, has_alpha: false, orientation });
                }
                _ => {}
            }
            pos = next;
        }
        Err(corrupt(FORMAT, "no frame header"))
    }
    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf> {
        decode_with(source.bytes(), options)
    }
    fn decode_deep(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<Option<DeepImage>> {
        let d = source.bytes();
        if precision(d) <= 8 {
            return Ok(None);
        }
        let img = decode_pixels::<[u16; 4]>(d, &options.cancel, None)?;
        let mut deep = DeepImage::new(img.width as u32, img.height as u32, DeepFormat::Rgba16, img.pixels.into_flattened())?;
        if let Some(t) = transform(img.icc.as_deref(), options) {
            t.apply_deep(&mut deep);
        }
        crate::orient::orient_deep(deep, img.orientation).map(Some)
    }
}

/// Decode a JPEG file.
pub fn decode(data: &[u8]) -> Result<ImageBuf> {
    decode_with(data, &DecodeOptions::default())
}

pub(crate) fn decode_with(d: &[u8], options: &DecodeOptions) -> Result<ImageBuf> {
    let img = decode_pixels::<u32>(d, &options.cancel, options.target)?;
    let mut out = ImageBuf::new(img.width as u32, img.height as u32, img.pixels)?;
    if let Some(t) = transform(img.icc.as_deref(), options) {
        t.apply(&mut out);
    }
    crate::orient::apply_orientation(out, img.orientation)
}

/// The colour conversion for an embedded ICC profile, if one is needed.
fn transform(icc: Option<&[u8]>, options: &DecodeOptions) -> Option<Transform> {
    let profile = icc.and_then(Profile::from_icc);
    Transform::new(profile.as_ref(), options)
}

/// A frame header marker (SOF0 to SOF15).
fn is_sof(m: u8) -> bool {
    matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC)
}

/// The sample precision named by the frame header (0 when there is none).
fn precision(d: &[u8]) -> u8 {
    let mut pos = 2;
    while let Ok(Some((m, body, next))) = next_segment(d, pos) {
        if is_sof(m) {
            return body.first().copied().unwrap_or(0);
        }
        pos = next;
    }
    0
}

/// Natural (row-major) index of each zigzag position.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61,
    54, 47, 55, 62, 63,
];

/// The next marker segment at or after `pos`: (marker, body, position after
/// the segment). Fill bytes and stray data before a marker are skipped.
/// Markers without a body (SOI, EOI, RSTn) come with an empty body.
fn next_segment(d: &[u8], mut pos: usize) -> Result<Option<(u8, &[u8], usize)>> {
    loop {
        // find 0xFF followed by a marker byte
        while pos < d.len() && d[pos] != 0xFF {
            pos += 1;
        }
        while pos < d.len() && d[pos] == 0xFF {
            pos += 1;
        }
        let Some(&m) = d.get(pos) else { return Ok(None) };
        pos += 1;
        match m {
            0x00 => continue,
            0xD0..=0xD9 | 0x01 => return Ok(Some((m, &[], pos))),
            _ => {
                let len = be16(d, pos).ok_or_else(|| corrupt(FORMAT, "truncated segment"))? as usize;
                if len < 2 {
                    return Err(corrupt(FORMAT, "bad segment length"));
                }
                let body = d.get(pos + 2..pos + len).ok_or_else(|| corrupt(FORMAT, "truncated segment"))?;
                return Ok(Some((m, body, pos + len)));
            }
        }
    }
}

/// True when one of the 8 bytes of `v` is 0xFF.
#[inline(always)]
fn has_ff(v: u64) -> bool {
    ((!v).wrapping_sub(0x0101_0101_0101_0101) & v & 0x8080_8080_8080_8080) != 0
}

/// The position after the next restart marker at or after `pos`, and
/// false. When another marker (or the end) comes first: its position, and
/// true (the data is broken; zeros are decoded from then on).
fn find_restart(d: &[u8], pos: usize) -> (usize, bool) {
    let mut p = pos;
    while p + 1 < d.len() {
        // skip 8 bytes at a time while there is no 0xFF
        if let Some(b) = d.get(p..p + 8)
            && !has_ff(u64::from_le_bytes(b.try_into().unwrap_or([0xFF; 8])))
        {
            p += 8;
            continue;
        }
        if d[p] == 0xFF {
            match d[p + 1] {
                0xD0..=0xD7 => return (p + 2, false),
                0x00 | 0xFF => {}
                _ => return (p, true),
            }
        }
        p += 1;
    }
    (d.len(), true)
}

// ---- Huffman decoding --------------------------------------------------

/// Bits of the fast lookup tables.
const FAST_BITS: u32 = 10;

/// A Huffman table with a fast lookup and, for AC tables, a lookup that
/// also decodes small coefficient values.
struct Huffman {
    /// (length << 8 | symbol), 0 = longer code.
    fast: [u16; 1 << FAST_BITS],
    /// AC fast path: value << 8 | run << 4 | (code + value bits), 0 = none.
    fast_ac: [i16; 1 << FAST_BITS],
    maxcode: [i32; 18],
    mincode: [i32; 17],
    valptr: [i32; 17],
    vals: Vec<u8>,
}

impl Huffman {
    fn new(counts: &[u8], vals: &[u8]) -> Result<Huffman> {
        const N: usize = 1 << FAST_BITS;
        let fb = FAST_BITS as usize;
        let mut h = Huffman { fast: [0; N], fast_ac: [0; N], maxcode: [-1; 18], mincode: [0; 17], valptr: [0; 17], vals: vals.to_vec() };
        let mut code = 0u32;
        let mut k = 0usize;
        for len in 1..=16usize {
            let n = counts[len - 1] as usize;
            h.valptr[len] = k as i32;
            h.mincode[len] = code as i32;
            for _ in 0..n {
                if code >= 1 << len {
                    return Err(corrupt(FORMAT, "bad Huffman table"));
                }
                let sym = vals[k];
                if len <= fb {
                    let shift = fb - len;
                    let start = (code as usize) << shift;
                    for e in &mut h.fast[start..start + (1 << shift)] {
                        *e = (len as u16) << 8 | sym as u16;
                    }
                }
                code += 1;
                k += 1;
            }
            if n > 0 {
                h.maxcode[len] = code as i32 - 1;
            }
            code <<= 1;
        }
        h.maxcode[17] = i32::MAX;
        for idx in 0..N {
            let e = h.fast[idx];
            if e == 0 {
                continue;
            }
            let (len, rs) = ((e >> 8) as usize, (e & 0xFF) as usize);
            let (run, s) = (rs >> 4, rs & 15);
            if s != 0 && len + s <= fb {
                let mut v = (((idx << len) & (N - 1)) >> (fb - s)) as i32;
                if v < 1 << (s - 1) {
                    v += (-1 << s) + 1;
                }
                if (-128..=127).contains(&v) {
                    h.fast_ac[idx] = (v * 256 + (run * 16) as i32 + (len + s) as i32) as i16;
                }
            }
        }
        Ok(h)
    }
}

/// Bit reader for entropy-coded data: removes 0xFF00 stuffing and stops at
/// markers (then feeds zeros).
struct Reader<'a> {
    d: &'a [u8],
    pos: usize,
    /// Bits, most significant first.
    buf: u64,
    n: u32,
    marker: bool,
}

impl<'a> Reader<'a> {
    fn new(d: &'a [u8], pos: usize) -> Reader<'a> {
        Reader { d, pos, buf: 0, n: 0, marker: false }
    }

    #[inline]
    fn fill(&mut self) {
        if !self.marker
            && let Some(b) = self.d.get(self.pos..self.pos + 8)
        {
            let v = u64::from_be_bytes(b.try_into().unwrap_or([0; 8]));
            // no 0xFF byte in the next 8: take whole bytes at once
            if !has_ff(v) {
                let nb = (63 - self.n) / 8;
                self.buf |= (v >> (64 - 8 * nb)) << (64 - self.n - 8 * nb);
                self.n += 8 * nb;
                self.pos += nb as usize;
                return;
            }
        }
        while self.n <= 56 {
            let mut b = 0u8;
            if !self.marker && self.pos < self.d.len() {
                b = self.d[self.pos];
                if b == 0xFF {
                    match self.d.get(self.pos + 1) {
                        Some(0) => self.pos += 2,
                        _ => {
                            self.marker = true;
                            b = 0;
                        }
                    }
                } else {
                    self.pos += 1;
                }
            }
            self.buf |= (b as u64) << (56 - self.n);
            self.n += 8;
        }
    }

    #[inline(always)]
    fn peek(&self, k: u32) -> u32 {
        (self.buf >> (64 - k)) as u32
    }

    #[inline(always)]
    fn consume(&mut self, k: u32) {
        self.buf <<= k;
        self.n -= k;
    }

    #[inline]
    fn bits(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        if self.n < k {
            self.fill();
        }
        let v = self.peek(k);
        self.consume(k);
        v
    }

    #[inline]
    fn bit(&mut self) -> bool {
        self.bits(1) == 1
    }

    #[inline]
    fn huff(&mut self, h: &Huffman) -> Result<u8> {
        if self.n < 16 {
            self.fill();
        }
        let e = h.fast[self.peek(FAST_BITS) as usize];
        if e != 0 {
            self.consume((e >> 8) as u32);
            return Ok(e as u8);
        }
        for len in FAST_BITS + 1..=16 {
            let code = self.peek(len) as i32;
            if code <= h.maxcode[len as usize] {
                self.consume(len);
                let i = h.valptr[len as usize] + code - h.mincode[len as usize];
                return h.vals.get(i as usize).copied().ok_or_else(|| corrupt(FORMAT, "bad Huffman code"));
            }
        }
        Err(corrupt(FORMAT, "bad Huffman code"))
    }

    /// Read `s` bits and sign-extend them as a JPEG coefficient value.
    #[inline]
    fn extend(&mut self, s: u32) -> i32 {
        if s == 0 {
            return 0;
        }
        let v = self.bits(s) as i32;
        if v < 1 << (s - 1) { v - (1 << s) + 1 } else { v }
    }

    /// Skip to after the next restart marker.
    fn restart(&mut self) {
        self.buf = 0;
        self.n = 0;
        (self.pos, self.marker) = find_restart(self.d, self.pos);
    }

    /// Where the marker after the data starts (at or after this).
    fn end(&self) -> usize {
        if self.marker { self.pos } else { self.pos.saturating_sub((self.n / 8) as usize) }
    }
}

/// Huffman decoder for one scan.
struct HuffDecoder<'a> {
    r: Reader<'a>,
    kind: Kind,
    ss: usize,
    se: usize,
    al: u32,
    dc: [&'a Huffman; 4],
    ac: [&'a Huffman; 4],
    pred: [i32; 4],
    eobrun: u32,
}

impl<'a> Entropy<'a> for HuffDecoder<'a> {
    fn new(st: &'a State, scan: &ScanInfo, d: &'a [u8], pos: usize) -> Result<Self> {
        let need_dc = matches!(scan.kind, Kind::Sequential | Kind::DcFirst);
        let need_ac = matches!(scan.kind, Kind::Sequential | Kind::AcFirst | Kind::AcRefine);
        let mut dc = [&st.empty; 4];
        let mut ac = [&st.empty; 4];
        for i in 0..scan.comps.len() {
            if need_dc {
                dc[i] = st.dc[scan.dc_tab[i]].as_ref().ok_or_else(|| corrupt(FORMAT, "missing DC Huffman table"))?;
            }
            if need_ac {
                ac[i] = st.ac[scan.ac_tab[i]].as_ref().ok_or_else(|| corrupt(FORMAT, "missing AC Huffman table"))?;
            }
        }
        Ok(HuffDecoder { r: Reader::new(d, pos), kind: scan.kind, ss: scan.ss, se: scan.se, al: scan.al, dc, ac, pred: [0; 4], eobrun: 0 })
    }

    #[inline]
    fn block(&mut self, sc: usize, blk: &mut [i16; 64]) -> Result<()> {
        match self.kind {
            Kind::Sequential => {
                *blk = [0; 64];
                decode_sequential(&mut self.r, blk, self.dc[sc], self.ac[sc], &mut self.pred[sc])
            }
            Kind::DcFirst => {
                let s = self.r.huff(self.dc[sc])? as u32;
                if s > 15 {
                    return Err(corrupt(FORMAT, "bad DC value size"));
                }
                self.pred[sc] = self.pred[sc].wrapping_add(self.r.extend(s));
                blk[0] = self.pred[sc].wrapping_shl(self.al) as i16;
                Ok(())
            }
            Kind::DcRefine => {
                if self.r.bit() {
                    blk[0] |= (1i32 << self.al) as i16;
                }
                Ok(())
            }
            Kind::AcFirst => ac_first(&mut self.r, blk, self.ac[sc], self.ss, self.se, self.al, &mut self.eobrun),
            Kind::AcRefine => ac_refine(&mut self.r, blk, self.ac[sc], self.ss, self.se, self.al, &mut self.eobrun),
        }
    }

    fn restart(&mut self) {
        self.r.restart();
        self.pred = [0; 4];
        self.eobrun = 0;
    }

    fn end(&self) -> usize {
        self.r.end()
    }
}

/// One sequential block: DC and AC coefficients, natural order, not
/// dequantized. `blk` must be zero.
#[inline]
fn decode_sequential(r: &mut Reader<'_>, blk: &mut [i16; 64], dc: &Huffman, ac: &Huffman, pred: &mut i32) -> Result<()> {
    let s = r.huff(dc)? as u32;
    if s > 15 {
        return Err(corrupt(FORMAT, "bad DC value size"));
    }
    *pred = pred.wrapping_add(r.extend(s));
    blk[0] = *pred as i16;
    let mut k = 1usize;
    while k < 64 {
        if r.n < 32 {
            r.fill();
        }
        let f = ac.fast_ac[r.peek(FAST_BITS) as usize];
        if f != 0 {
            k += ((f >> 4) & 15) as usize;
            r.consume((f & 15) as u32);
            let z = *ZIGZAG.get(k).ok_or_else(|| corrupt(FORMAT, "coefficient index past 63"))?;
            blk[z as usize] = f >> 8;
            k += 1;
            continue;
        }
        let rs = r.huff(ac)?;
        let (run, s) = ((rs >> 4) as usize, (rs & 15) as u32);
        if s == 0 {
            if run != 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += run;
        let z = *ZIGZAG.get(k).ok_or_else(|| corrupt(FORMAT, "coefficient index past 63"))?;
        blk[z as usize] = r.extend(s) as i16;
        k += 1;
    }
    Ok(())
}

fn ac_first(r: &mut Reader<'_>, coefs: &mut [i16; 64], ac: &Huffman, ss: usize, se: usize, al: u32, eobrun: &mut u32) -> Result<()> {
    if *eobrun > 0 {
        *eobrun -= 1;
        return Ok(());
    }
    let mut k = ss;
    while k <= se {
        if r.n < 32 {
            r.fill();
        }
        let f = ac.fast_ac[r.peek(FAST_BITS) as usize];
        if f != 0 {
            k += ((f >> 4) & 15) as usize;
            r.consume((f & 15) as u32);
            let z = *ZIGZAG.get(k).ok_or_else(|| corrupt(FORMAT, "coefficient index past 63"))?;
            coefs[z as usize] = ((f >> 8) as i32).wrapping_shl(al) as i16;
            k += 1;
            continue;
        }
        let rs = r.huff(ac)?;
        let (run, s) = ((rs >> 4) as u32, (rs & 15) as u32);
        if s == 0 {
            if run < 15 {
                *eobrun = (1 << run) - 1 + r.bits(run);
                break;
            }
            k += 16;
            continue;
        }
        k += run as usize;
        let z = *ZIGZAG.get(k).ok_or_else(|| corrupt(FORMAT, "coefficient index past 63"))?;
        coefs[z as usize] = r.extend(s).wrapping_shl(al) as i16;
        k += 1;
    }
    Ok(())
}

fn ac_refine(r: &mut Reader<'_>, coefs: &mut [i16; 64], ac: &Huffman, ss: usize, se: usize, al: u32, eobrun: &mut u32) -> Result<()> {
    let bit = (1i32 << al) as i16;
    let refine = |r: &mut Reader<'_>, p: &mut i16| {
        if r.bit() && *p & bit == 0 {
            *p = if *p > 0 { p.wrapping_add(bit) } else { p.wrapping_sub(bit) };
        }
    };
    if *eobrun > 0 {
        *eobrun -= 1;
        for k in ss..=se {
            let p = &mut coefs[ZIGZAG[k] as usize];
            if *p != 0 {
                refine(r, p);
            }
        }
        return Ok(());
    }
    let mut k = ss;
    while k <= se {
        let rs = r.huff(ac)?;
        let (mut run, s) = ((rs >> 4) as i32, (rs & 15) as u32);
        let mut val = 0i16;
        if s == 0 {
            if run < 15 {
                *eobrun = (1 << run) - 1 + r.bits(run as u32);
                run = 64;
            }
        } else {
            if s != 1 {
                return Err(corrupt(FORMAT, "bad refinement value"));
            }
            val = if r.bit() { bit } else { bit.wrapping_neg() };
        }
        while k <= se {
            let p = &mut coefs[ZIGZAG[k] as usize];
            k += 1;
            if *p != 0 {
                refine(r, p);
            } else {
                if run == 0 {
                    *p = val;
                    break;
                }
                run -= 1;
            }
        }
    }
    Ok(())
}

// ---- frame and scans ---------------------------------------------------

/// What a scan adds to each block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// All coefficients (baseline and extended files).
    Sequential,
    DcFirst,
    DcRefine,
    AcFirst,
    AcRefine,
}

/// An entropy decoder (Huffman or arithmetic) for one scan, or for the part
/// of a scan that starts after a restart marker.
trait Entropy<'a>: Sized {
    fn new(st: &'a State, scan: &ScanInfo, d: &'a [u8], pos: usize) -> Result<Self>;
    /// Decode the next block of scan component `sc` into `blk`.
    fn block(&mut self, sc: usize, blk: &mut [i16; 64]) -> Result<()>;
    /// Go past the next restart marker and reset the decoder.
    fn restart(&mut self);
    /// Where to look for the marker after the scan data.
    fn end(&self) -> usize;
}

/// A scan header.
struct ScanInfo {
    /// Frame component indices.
    comps: Vec<usize>,
    dc_tab: Vec<usize>,
    ac_tab: Vec<usize>,
    ss: usize,
    se: usize,
    al: u32,
    kind: Kind,
}

/// Geometry of one frame component.
#[derive(Clone)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// Blocks that hold image data.
    bw: usize,
    bh: usize,
    /// Blocks including the MCU padding (the plane is `pbw*8 x pbh*8`).
    pbw: usize,
    pbh: usize,
    /// Samples that hold image data.
    sw: usize,
    sh: usize,
}

#[derive(Clone)]
struct Frame {
    width: usize,
    height: usize,
    precision: u8,
    progressive: bool,
    arith: bool,
    comps: Vec<Component>,
    hmax: usize,
    vmax: usize,
    mcux: usize,
    mcuy: usize,
}

impl Frame {
    /// Coefficients in one MCU row of component `ci`.
    fn row_len(&self, ci: usize) -> usize {
        self.comps[ci].pbw * self.comps[ci].v * 64
    }

    /// The image size with `bs` samples per block side (8: full size).
    fn scaled_size(&self, bs: usize) -> (usize, usize) {
        ((self.width * bs).div_ceil(8), (self.height * bs).div_ceil(8))
    }

    /// The frame as the sample stage sees it with `bs` samples per block
    /// side: the image and component sizes scaled, the block counts kept.
    fn scaled(&self, bs: usize) -> Frame {
        let mut f = self.clone();
        (f.width, f.height) = self.scaled_size(bs);
        for c in &mut f.comps {
            c.sw = (f.width * c.h).div_ceil(f.hmax);
            c.sh = (f.height * c.v).div_ceil(f.vmax);
        }
        f
    }
}

/// Tables and settings read from the markers.
struct State {
    qt: [Option<[u16; 64]>; 4],
    dc: [Option<Huffman>; 4],
    ac: [Option<Huffman>; 4],
    /// Stands in for tables a scan does not use.
    empty: Huffman,
    /// Arithmetic conditioning: DC `U << 4 | L`, AC Kx.
    dac_dc: [u8; 4],
    dac_ac: [u8; 4],
    restart: usize,
    adobe: Option<u8>,
}

/// A decoded image before orientation and colour management.
struct Pixels<P> {
    width: usize,
    height: usize,
    pixels: Vec<P>,
    orientation: Orientation,
    icc: Option<Vec<u8>>,
}

/// The samples per block side (8, 4, 2 or 1) for an image shown at
/// `target` (upright): the smallest that still covers it.
fn block_size(f: &Frame, orientation: Orientation, target: Option<(u32, u32)>) -> usize {
    let Some(target) = target else { return 8 };
    let target = if orientation.swaps_axes() { (target.1, target.0) } else { target };
    let (cw, ch) = crate::resize::cover_size(f.width as u32, f.height as u32, target);
    [1, 2, 4].into_iter().find(|&bs| (f.width * bs).div_ceil(8) >= cw as usize && (f.height * bs).div_ceil(8) >= ch as usize).unwrap_or(8)
}

/// `target`: decode at a smaller size that still covers it (`block_size`).
fn decode_pixels<P: Pixel>(d: &[u8], cancel: &CancelToken, target: Option<(u32, u32)>) -> Result<Pixels<P>> {
    if !d.starts_with(&[0xFF, 0xD8]) {
        return Err(corrupt(FORMAT, "not a JPEG file"));
    }
    let mut st = State {
        qt: [None; 4],
        dc: [None, None, None, None],
        ac: [None, None, None, None],
        empty: Huffman::new(&[0; 16], &[])?,
        dac_dc: [0x10; 4],
        dac_ac: [5; 4],
        restart: 0,
        adobe: None,
    };
    let mut orientation = Orientation::Normal;
    let mut icc_parts: Vec<(u8, u8, &[u8])> = Vec::new();
    let mut frame: Option<Frame> = None;
    let mut coefs: Vec<Vec<i16>> = Vec::new();
    let mut pos = 2;
    let mut scans = 0;
    while let Some((m, body, next)) = next_segment(d, pos)? {
        pos = next;
        match m {
            0xD9 => break,
            0xDB => read_dqt(&mut st, body)?,
            0xC4 => read_dht(&mut st, body)?,
            0xCC => read_dac(&mut st, body)?,
            0xDD => st.restart = be16(body, 0).ok_or_else(|| corrupt(FORMAT, "short DRI"))? as usize,
            0xE1 if body.starts_with(b"Exif\0\0") => orientation = crate::exif::orientation_from_exif(body),
            0xE2 if body.starts_with(b"ICC_PROFILE\0") && body.len() >= 14 => icc_parts.push((body[12], body[13], &body[14..])),
            0xEE if body.starts_with(b"Adobe") && body.len() >= 12 => st.adobe = Some(body[11]),
            0xC0..=0xC2 | 0xC9 | 0xCA => {
                if frame.is_some() {
                    return Err(corrupt(FORMAT, "two frame headers"));
                }
                let f = read_sof(body, matches!(m, 0xC2 | 0xCA), m >= 0xC9, d.len())?;
                coefs = f.comps.iter().map(|c| zeroed(c.pbw * c.pbh * 64, f.width, f.height)).collect::<Result<_>>()?;
                frame = Some(f);
            }
            0xC3 => return lossless(d, orientation),
            0xC5..=0xC7 | 0xCB | 0xCD..=0xCF => {
                return Err(unsupported(FORMAT, "hierarchical or lossless arithmetic mode"));
            }
            0xDA => {
                let f = frame.as_ref().ok_or_else(|| corrupt(FORMAT, "scan before frame header"))?;
                let scan = read_sos(f, body)?;
                for &ci in &scan.comps {
                    if st.qt[f.comps[ci].tq].is_none() {
                        return Err(corrupt(FORMAT, "missing quantization table"));
                    }
                }
                if scans == 0 && !f.progressive && scan.comps.len() == f.comps.len() {
                    // the whole image in one scan: decode it in the pipeline
                    let bs = block_size(f, orientation, target);
                    let pixels = if f.arith {
                        decode_stream::<arith::ArithDecoder<'_>, P>(&st, f, &scan, &mut coefs, d, next, bs, cancel)?
                    } else {
                        decode_stream::<HuffDecoder<'_>, P>(&st, f, &scan, &mut coefs, d, next, bs, cancel)?
                    };
                    let (width, height) = f.scaled_size(bs);
                    return Ok(Pixels { width, height, pixels, orientation, icc: icc(&icc_parts, f) });
                }
                pos = if f.arith {
                    decode_scan::<arith::ArithDecoder<'_>>(&st, f, &scan, &mut coefs, d, next, cancel)?
                } else {
                    decode_scan::<HuffDecoder<'_>>(&st, f, &scan, &mut coefs, d, next, cancel)?
                };
                scans += 1;
            }
            _ => {}
        }
    }
    let f = frame.ok_or_else(|| corrupt(FORMAT, "no frame header"))?;
    if scans == 0 {
        return Err(corrupt(FORMAT, "no image data"));
    }
    let ready = coef_rows(&f, &mut coefs).into_iter().map(|r| r.map(|c| &*c)).collect();
    let none: &DecodeFn<'_, '_> = &|_, _| Ok(());
    let bs = block_size(&f, orientation, target);
    let pixels = render::<P>(&st, &f, ready, Vec::new(), none, bs, cancel)?;
    let (width, height) = f.scaled_size(bs);
    Ok(Pixels { width, height, pixels, orientation, icc: icc(&icc_parts, &f) })
}

/// The ICC profile of an RGB or gray image (profiles of CMYK images are
/// not used).
fn icc(parts: &[(u8, u8, &[u8])], f: &Frame) -> Option<Vec<u8>> {
    if f.comps.len() == 4 { None } else { join_icc(parts) }
}

/// Join the chunks of an ICC profile: (sequence number from 1, chunk
/// count, data), in any order. `None` when a chunk is missing or repeated.
fn join_icc(parts: &[(u8, u8, &[u8])]) -> Option<Vec<u8>> {
    let count = parts.first()?.1;
    if count == 0 || parts.len() != count as usize || parts.iter().any(|p| p.1 != count) {
        return None;
    }
    let mut out = Vec::new();
    for seq in 1..=count {
        out.extend_from_slice(parts.iter().find(|p| p.0 == seq)?.2);
    }
    Some(out)
}

/// A zeroed buffer. Large buffers come from the system already zeroed, so
/// their pages are only touched (and faulted in) by the threads that fill
/// them. A failed allocation is an error.
fn zeroed<T: Clone + Default>(len: usize, width: usize, height: usize) -> Result<Vec<T>> {
    let mut probe: Vec<T> = Vec::new();
    probe.try_reserve_exact(len).map_err(|_| Error::TooLarge { width: width as u32, height: height as u32 })?;
    drop(probe);
    Ok(vec![T::default(); len])
}

fn read_dqt(st: &mut State, mut b: &[u8]) -> Result<()> {
    while let Some(&pq_tq) = b.first() {
        let (pq, tq) = (pq_tq >> 4, (pq_tq & 15) as usize);
        if tq > 3 || pq > 1 {
            return Err(corrupt(FORMAT, "bad quantization table"));
        }
        let size = if pq == 0 { 64 } else { 128 };
        let vals = b.get(1..1 + size).ok_or_else(|| corrupt(FORMAT, "short quantization table"))?;
        let mut q = [0u16; 64];
        for i in 0..64 {
            q[ZIGZAG[i] as usize] = if pq == 0 { vals[i] as u16 } else { u16::from_be_bytes([vals[2 * i], vals[2 * i + 1]]) };
        }
        st.qt[tq] = Some(q);
        b = &b[1 + size..];
    }
    Ok(())
}

fn read_dht(st: &mut State, mut b: &[u8]) -> Result<()> {
    while let Some(&tc_th) = b.first() {
        let (tc, th) = (tc_th >> 4, (tc_th & 15) as usize);
        if tc > 1 || th > 3 {
            return Err(corrupt(FORMAT, "bad Huffman table id"));
        }
        let counts = b.get(1..17).ok_or_else(|| corrupt(FORMAT, "short Huffman table"))?;
        let total: usize = counts.iter().map(|&c| c as usize).sum();
        if total > 256 {
            return Err(corrupt(FORMAT, "bad Huffman table"));
        }
        let vals = b.get(17..17 + total).ok_or_else(|| corrupt(FORMAT, "short Huffman table"))?;
        let h = Huffman::new(counts, vals)?;
        if tc == 0 {
            st.dc[th] = Some(h);
        } else {
            st.ac[th] = Some(h);
        }
        b = &b[17 + total..];
    }
    Ok(())
}

/// Arithmetic conditioning tables (DAC).
fn read_dac(st: &mut State, b: &[u8]) -> Result<()> {
    for p in b.chunks(2) {
        let &[tc_tb, cs] = p else { return Err(corrupt(FORMAT, "short DAC segment")) };
        let (tc, tb) = (tc_tb >> 4, (tc_tb & 15) as usize);
        match (tc, tb) {
            (0, 0..=3) if cs & 15 <= cs >> 4 => st.dac_dc[tb] = cs,
            (1, 0..=3) if (1..=63).contains(&cs) => st.dac_ac[tb] = cs,
            _ => return Err(corrupt(FORMAT, "bad DAC segment")),
        }
    }
    Ok(())
}

/// `file_len` bounds the image size: every block costs at least one bit.
fn read_sof(b: &[u8], progressive: bool, arith: bool, file_len: usize) -> Result<Frame> {
    if b.len() < 6 {
        return Err(corrupt(FORMAT, "short frame header"));
    }
    let precision = b[0];
    if precision != 8 && precision != 12 {
        return Err(unsupported(FORMAT, format!("{precision}-bit precision")));
    }
    let height = be16(b, 1).unwrap_or(0) as usize;
    let width = be16(b, 3).unwrap_or(0) as usize;
    if height == 0 {
        return Err(unsupported(FORMAT, "height given by a DNL marker"));
    }
    util::check_size(width as u32, height as u32)?;
    let n = b[5] as usize;
    if !matches!(n, 1 | 3 | 4) || b.len() < 6 + 3 * n {
        return Err(corrupt(FORMAT, "bad component count"));
    }
    let mut comps = Vec::with_capacity(n);
    for i in 0..n {
        let c = &b[6 + 3 * i..9 + 3 * i];
        let (h, v) = ((c[1] >> 4) as usize, (c[1] & 15) as usize);
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) || c[2] > 3 {
            return Err(corrupt(FORMAT, "bad component sampling"));
        }
        comps.push(Component { id: c[0], h, v, tq: c[2] as usize, bw: 0, bh: 0, pbw: 0, pbh: 0, sw: 0, sh: 0 });
    }
    if n == 1 {
        comps[0].h = 1;
        comps[0].v = 1;
    }
    let hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
    let mcux = width.div_ceil(8 * hmax);
    let mcuy = height.div_ceil(8 * vmax);
    let blocks: usize = comps.iter().map(|c| mcux * c.h * mcuy * c.v).sum();
    if blocks / 8 > file_len {
        return Err(corrupt(FORMAT, "too little data for the image size"));
    }
    for c in &mut comps {
        c.sw = (width * c.h).div_ceil(hmax);
        c.sh = (height * c.v).div_ceil(vmax);
        c.bw = c.sw.div_ceil(8);
        c.bh = c.sh.div_ceil(8);
        c.pbw = mcux * c.h;
        c.pbh = mcuy * c.v;
    }
    Ok(Frame { width, height, precision, progressive, arith, comps, hmax, vmax, mcux, mcuy })
}

fn read_sos(frame: &Frame, b: &[u8]) -> Result<ScanInfo> {
    let ns = *b.first().ok_or_else(|| corrupt(FORMAT, "short scan header"))? as usize;
    if !(1..=4).contains(&ns) || b.len() < 4 + 2 * ns {
        return Err(corrupt(FORMAT, "bad scan header"));
    }
    let mut scan = ScanInfo { comps: Vec::new(), dc_tab: Vec::new(), ac_tab: Vec::new(), ss: 1, se: 63, al: 0, kind: Kind::Sequential };
    for i in 0..ns {
        let (cid, tabs) = (b[1 + 2 * i], b[2 + 2 * i]);
        let ci = frame.comps.iter().position(|c| c.id == cid).ok_or_else(|| corrupt(FORMAT, "scan names an unknown component"))?;
        if scan.comps.contains(&ci) {
            return Err(corrupt(FORMAT, "component twice in a scan"));
        }
        let (dt, at) = ((tabs >> 4) as usize, (tabs & 15) as usize);
        if dt > 3 || at > 3 {
            return Err(corrupt(FORMAT, "bad table selector"));
        }
        scan.comps.push(ci);
        scan.dc_tab.push(dt);
        scan.ac_tab.push(at);
    }
    let p = 1 + 2 * ns;
    let (ss, se, ah, al) = (b[p] as usize, b[p + 1] as usize, (b[p + 2] >> 4) as u32, (b[p + 2] & 15) as u32);
    if frame.progressive {
        if ss > se || se > 63 || (ss == 0 && se != 0) || (ss > 0 && ns != 1) || al > 13 || ah > 13 {
            return Err(corrupt(FORMAT, "bad progressive scan"));
        }
        scan.kind = match (ss, ah) {
            (0, 0) => Kind::DcFirst,
            (0, _) => Kind::DcRefine,
            (_, 0) => Kind::AcFirst,
            _ => Kind::AcRefine,
        };
        (scan.ss, scan.se, scan.al) = (ss, se, al);
    }
    // A sequential scan is always 1..63 after the DC (some encoders write
    // odd values in the header).
    Ok(scan)
}

/// How a scan walks its blocks: per scan component (blocks across and
/// down in one MCU, row stride in blocks), units per row, rows.
struct Layout {
    shape: Vec<(usize, usize, usize)>,
    units: usize,
    rows: usize,
}

fn layout(f: &Frame, scan: &ScanInfo) -> Layout {
    if let [ci] = scan.comps[..] {
        // one component: its own blocks in raster order, one block row at a time
        let c = &f.comps[ci];
        Layout { shape: vec![(1, 1, c.pbw)], units: c.bw, rows: c.bh }
    } else {
        let shape = scan.comps.iter().map(|&ci| (f.comps[ci].h, f.comps[ci].v, f.comps[ci].pbw)).collect();
        Layout { shape, units: f.mcux, rows: f.mcuy }
    }
}

/// Decode one row of MCUs (or of blocks, for a scan with one component).
/// `count` is the number of MCUs since the last restart.
fn decode_row<'a, E: Entropy<'a>>(e: &mut E, row: &mut [&mut [i16]], l: &Layout, restart: usize, count: &mut usize) -> Result<()> {
    for u in 0..l.units {
        if restart > 0 && *count == restart {
            e.restart();
            *count = 0;
        }
        *count += 1;
        for (sc, (dst, &(h, v, stride))) in row.iter_mut().zip(&l.shape).enumerate() {
            for y in 0..v {
                for x in 0..h {
                    let i = (y * stride + u * h + x) * 64;
                    let blk = dst.get_mut(i..i + 64).and_then(|b| <&mut [i16; 64]>::try_from(b).ok());
                    e.block(sc, blk.ok_or_else(|| corrupt(FORMAT, "block out of range"))?)?;
                }
            }
        }
    }
    Ok(())
}

/// Decode one scan of a file that is entropy decoded before the pipeline
/// runs. Returns the position to look for the next marker.
fn decode_scan<'a, E: Entropy<'a>>(
    st: &'a State,
    f: &Frame,
    scan: &ScanInfo,
    coefs: &mut [Vec<i16>],
    d: &'a [u8],
    pos: usize,
    cancel: &CancelToken,
) -> Result<usize> {
    let l = layout(f, scan);
    let mut e = E::new(st, scan, d, pos)?;
    // the row chunks of each scan component, in scan order
    let mut bufs: Vec<Option<&mut Vec<i16>>> = coefs.iter_mut().map(Some).collect();
    let mut chunks: Vec<_> = scan
        .comps
        .iter()
        .map(|&ci| {
            let len = if l.shape.len() == 1 { f.comps[ci].pbw * 64 } else { f.row_len(ci) };
            bufs[ci].take().into_iter().flat_map(move |b| b.chunks_mut(len))
        })
        .collect();
    let mut count = 0;
    for y in 0..l.rows {
        if y % 16 == 0 {
            cancel.check()?;
        }
        let mut row: Vec<&mut [i16]> = chunks.iter_mut().map(|c| c.next().unwrap_or_default()).collect();
        decode_row(&mut e, &mut row, &l, st.restart, &mut count)?;
    }
    Ok(e.end())
}

/// One MCU row of every component (empty slices for missing components).
type Row<'a, T> = [&'a [T]; 4];
type RowMut<'a, T> = [&'a mut [T]; 4];

/// The coefficient buffers cut into MCU rows.
fn coef_rows<'a>(f: &Frame, coefs: &'a mut [Vec<i16>]) -> Vec<RowMut<'a, i16>> {
    let mut rows: Vec<RowMut<'a, i16>> = (0..f.mcuy).map(|_| Default::default()).collect();
    for (ci, buf) in coefs.iter_mut().enumerate() {
        for (row, chunk) in rows.iter_mut().zip(buf.chunks_mut(f.row_len(ci))) {
            row[ci] = chunk;
        }
    }
    rows
}

/// A run of MCU rows that one thread entropy decodes, from byte `start`
/// (the scan start, or right after a restart marker).
struct Group<'a> {
    start: usize,
    first: usize,
    rows: Vec<RowMut<'a, i16>>,
}

/// Entropy decodes a group and hands each finished row to the callback.
type DecodeFn<'c, 'f> = dyn Fn(Group<'c>, &mut dyn FnMut(usize, Row<'c, i16>) -> Result<()>) -> Result<()> + Sync + 'f;

/// Cut the rows of a scan with restart markers into groups that each start
/// right after a marker. One group when there are no markers, too few
/// rows, or the markers are not where they should be.
fn split_groups<'a>(d: &[u8], pos: usize, restart: usize, units: usize, rows: Vec<RowMut<'a, i16>>) -> Vec<Group<'a>> {
    let n = rows.len();
    let gcd = |mut a: usize, mut b: usize| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    // rows per group: whole rows that also hold whole restart intervals
    let per = if restart == 0 || units == 0 { n } else { restart / gcd(restart, units) };
    if per == 0 || n.div_ceil(per) < 2 {
        return vec![Group { start: pos, first: 0, rows }];
    }
    let intervals = (n * units).div_ceil(restart);
    let mut starts = Vec::with_capacity(intervals);
    starts.push(pos);
    let mut p = pos;
    while starts.len() < intervals {
        let (q, broken) = find_restart(d, p);
        if broken {
            return vec![Group { start: pos, first: 0, rows }];
        }
        starts.push(q);
        p = q;
    }
    let mut groups = Vec::with_capacity(n.div_ceil(per));
    let mut it = rows.into_iter();
    for first in (0..n).step_by(per) {
        groups.push(Group { start: starts[first * units / restart], first, rows: it.by_ref().take(per).collect() });
    }
    groups
}

/// Decode a one-scan sequential image in the pipeline.
#[allow(clippy::too_many_arguments)]
fn decode_stream<'a, 'c, E: Entropy<'a>, P: Pixel>(
    st: &'a State,
    f: &Frame,
    scan: &ScanInfo,
    coefs: &'c mut [Vec<i16>],
    d: &'a [u8],
    pos: usize,
    bs: usize,
    cancel: &CancelToken,
) -> Result<Vec<P>> {
    let l = layout(f, scan);
    let restart = st.restart;
    E::new(st, scan, d, pos)?; // check the tables before starting threads
    let groups = split_groups(d, pos, restart, l.units, coef_rows(f, coefs));
    let decode = |g: Group<'c>, publish: &mut dyn FnMut(usize, Row<'c, i16>) -> Result<()>| -> Result<()> {
        let mut e = E::new(st, scan, d, g.start)?;
        let mut count = 0;
        for (i, mut row) in g.rows.into_iter().enumerate() {
            // scan order for the decoder, frame order for the pipeline
            let mut in_scan: Vec<&'c mut [i16]> = scan.comps.iter().map(|&ci| std::mem::take(&mut row[ci])).collect();
            decode_row(&mut e, &mut in_scan, &l, restart, &mut count)?;
            for (&ci, c) in scan.comps.iter().zip(in_scan) {
                row[ci] = c;
            }
            publish(g.first + i, row.map(|c| &*c))?;
        }
        Ok(())
    };
    render::<P>(st, f, Vec::new(), groups, &decode, bs, cancel)
}

// ---- samples and pixels ------------------------------------------------

/// The inverse DCT of one block into 8 rows of samples, `stride` apart.
type IdctFn<S> = fn(&[i16; 64], &[f32; 64], &mut [S], usize);

/// Sample types of the planes: `u8` for 8-bit files, `u16` for 12-bit.
trait Sample: Copy + Default + Send + Sync + 'static {
    const MAX: u32;
    fn new(v: u32) -> Self;
    fn get(self) -> u32;
    /// An inverse DCT output: level shifted, rounded and clamped. The
    /// clamp comes before the conversion so the SIMD path can match it.
    #[inline(always)]
    fn from_f32(v: f32) -> Self {
        Self::new((v + Self::MAX.div_ceil(2) as f32 + 0.5).max(0.0).min(Self::MAX as f32) as u32)
    }
    /// The fastest inverse DCT for this type on this CPU.
    fn idct() -> IdctFn<Self>;
}

impl Sample for u8 {
    const MAX: u32 = 255;
    #[inline(always)]
    fn new(v: u32) -> u8 {
        v as u8
    }
    #[inline(always)]
    fn get(self) -> u32 {
        self as u32
    }
    fn idct() -> IdctFn<u8> {
        simd::idct_u8().unwrap_or(idct::block::<u8>)
    }
}

impl Sample for u16 {
    const MAX: u32 = 4095;
    #[inline(always)]
    fn new(v: u32) -> u16 {
        v as u16
    }
    #[inline(always)]
    fn get(self) -> u32 {
        self as u32
    }
    fn idct() -> IdctFn<u16> {
        idct::block::<u16>
    }
}

/// Output pixel types: `u32` (0xAARRGGBB, 8 bits) or 16-bit RGBA.
trait Pixel: Copy + Default + Send + Sync + 'static {
    /// An opaque pixel from samples in `0..=max`.
    fn rgb(r: u32, g: u32, b: u32, max: u32) -> Self;
}

impl Pixel for u32 {
    #[inline(always)]
    fn rgb(r: u32, g: u32, b: u32, max: u32) -> u32 {
        if max == 255 {
            opaque(r as u8, g as u8, b as u8)
        } else {
            opaque(util::scale_to_u8(r, max), util::scale_to_u8(g, max), util::scale_to_u8(b, max))
        }
    }
}

impl Pixel for [u16; 4] {
    #[inline(always)]
    fn rgb(r: u32, g: u32, b: u32, max: u32) -> [u16; 4] {
        let s = |v: u32| ((v.min(max) as u64 * 65535 + max as u64 / 2) / max.max(1) as u64) as u16;
        [s(r), s(g), s(b), 0xFFFF]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorKind {
    Gray,
    Rgb,
    Ycc,
    /// Adobe CMYK (stored inverted: the maximum means no ink).
    Cmyk,
    Ycck,
}

// ---- the pipeline --------------------------------------------------------

/// What the pipeline needs to know besides the data.
struct Ctx<'f> {
    /// The frame, scaled to `bs` (`Frame::scaled`).
    f: &'f Frame,
    /// Per component: the table for the 8 x 8 inverse DCT
    /// (`idct::scaled_quant`), or with `bs < 8` the plain one.
    quant: Vec<[f32; 64]>,
    color: ColorKind,
    /// Samples per block side: 8, or 4, 2, 1 for a smaller image.
    bs: usize,
    /// The inverse DCT for `bs < 8`.
    reduced: idct::Reduced,
}

impl Ctx<'_> {
    /// Samples in one MCU row of the plane of component `ci`.
    fn plane_row_len(&self, ci: usize) -> usize {
        let c = &self.f.comps[ci];
        c.pbw * c.v * self.bs * self.bs
    }
}

/// Run the inverse DCT and colour conversion. `ready` holds coefficient
/// rows that are already decoded; `groups` are entropy decoded by `decode`
/// on the worker threads.
/// `bs`: samples per block side (8 for the full size).
#[allow(clippy::too_many_arguments)]
fn render<'c, P: Pixel>(st: &State, f: &Frame, ready: Vec<Row<'c, i16>>, groups: Vec<Group<'c>>, decode: &DecodeFn<'c, '_>, bs: usize, cancel: &CancelToken) -> Result<Vec<P>> {
    let table = |q: &[u16; 64]| if bs == 8 { idct::scaled_quant(q) } else { q.map(|v| v as f32) };
    let quant = f
        .comps
        .iter()
        .map(|c| st.qt[c.tq].as_ref().map(table).ok_or_else(|| corrupt(FORMAT, "missing quantization table")))
        .collect::<Result<_>>()?;
    let nc = f.comps.len();
    let color = match nc {
        1 => ColorKind::Gray,
        3 if st.adobe == Some(0) || (f.comps[0].id == b'R' && f.comps[1].id == b'G' && f.comps[2].id == b'B') => ColorKind::Rgb,
        3 => ColorKind::Ycc,
        _ if st.adobe == Some(2) => ColorKind::Ycck,
        _ => ColorKind::Cmyk,
    };
    let scaled = f.scaled(bs);
    let ctx = Ctx { f: &scaled, quant, color, bs, reduced: idct::Reduced::new(bs) };
    if f.precision > 8 { pipeline::<u16, P>(&ctx, ready, groups, decode, cancel) } else { pipeline::<u8, P>(&ctx, ready, groups, decode, cancel) }
}

/// Work items of the pipeline.
enum Task<'c, 'p, S, P> {
    Decode(Group<'c>),
    /// Coefficients of MCU row k into its samples.
    Idct(usize, Row<'c, i16>, RowMut<'p, S>),
    /// Samples of MCU rows k-1, k, k+1 into the pixels of row k.
    Color(usize, &'p mut [P], [Option<Row<'p, S>>; 3]),
}

/// The shared state of the pipeline: which rows are ready for what.
struct Board<'c, 'p, S, P> {
    groups: Vec<Group<'c>>,
    coefs: Vec<Option<Row<'c, i16>>>,
    idct: VecDeque<usize>,
    free: Vec<Option<RowMut<'p, S>>>,
    planes: Vec<Option<Row<'p, S>>>,
    bands: Vec<Option<&'p mut [P]>>,
    color: VecDeque<usize>,
    /// Tasks not finished yet.
    left: usize,
    error: Option<Error>,
}

impl<'c, 'p, S: Copy, P> Board<'c, 'p, S, P> {
    fn take(&mut self) -> Option<Task<'c, 'p, S, P>> {
        if let Some(k) = self.color.pop_front() {
            let near = [k.checked_sub(1), Some(k), Some(k + 1)].map(|j| j.and_then(|j| self.planes.get(j).copied().flatten()));
            return Some(Task::Color(k, self.bands[k].take()?, near));
        }
        if let Some(k) = self.idct.pop_front() {
            return Some(Task::Idct(k, self.coefs[k].take()?, self.free[k].take()?));
        }
        self.groups.pop().map(Task::Decode)
    }

    /// Queue the colour conversion of row k once its samples and those of
    /// its neighbours are there.
    fn queue_color(&mut self, k: usize) {
        let n = self.planes.len();
        let ready = (k.saturating_sub(1)..(k + 2).min(n)).all(|j| self.planes[j].is_some());
        if ready && self.bands[k].is_some() && !self.color.contains(&k) {
            self.color.push_back(k);
        }
    }
}

fn lock<'g, T>(m: &'g Mutex<T>) -> MutexGuard<'g, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn pipeline<'c, S: Sample, P: Pixel>(ctx: &Ctx<'_>, ready: Vec<Row<'c, i16>>, mut groups: Vec<Group<'c>>, decode: &DecodeFn<'c, '_>, cancel: &CancelToken) -> Result<Vec<P>> {
    let f = ctx.f;
    let n = f.mcuy;
    let bs = ctx.bs;
    let mut planes: Vec<Vec<S>> = f.comps.iter().map(|c| zeroed(c.pbw * bs * c.pbh * bs, f.width, f.height)).collect::<Result<_>>()?;
    let mut out: Vec<P> = zeroed(f.width * f.height, f.width, f.height)?;
    {
        let mut free: Vec<Option<RowMut<'_, S>>> = (0..n).map(|_| Some(Default::default())).collect();
        for (ci, p) in planes.iter_mut().enumerate() {
            for (slot, chunk) in free.iter_mut().zip(p.chunks_mut(ctx.plane_row_len(ci))) {
                if let Some(s) = slot {
                    s[ci] = chunk;
                }
            }
        }
        groups.reverse(); // taken from the back
        let mut board = Board {
            left: groups.len() + 2 * n,
            groups,
            coefs: vec![None; n],
            idct: VecDeque::new(),
            free,
            planes: vec![None; n],
            bands: out.chunks_mut(f.width * bs * f.vmax).map(Some).collect(),
            color: VecDeque::new(),
            error: None,
        };
        for (k, r) in ready.into_iter().enumerate() {
            board.coefs[k] = Some(r);
            board.idct.push_back(k);
        }
        let sync = (Mutex::new(board), Condvar::new());
        let threads = if f.width * f.height < 1 << 17 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(16) };
        std::thread::scope(|s| {
            for _ in 1..threads {
                s.spawn(|| worker(&sync, ctx, decode, cancel));
            }
            worker(&sync, ctx, decode, cancel);
        });
        let board = sync.0.into_inner().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = board.error {
            return Err(e);
        }
        if board.left != 0 {
            return Err(corrupt(FORMAT, "pipeline stopped early"));
        }
    }
    Ok(out)
}

/// One pipeline thread: takes tasks until all are done.
fn worker<'c, S: Sample, P: Pixel>(sync: &(Mutex<Board<'c, '_, S, P>>, Condvar), ctx: &Ctx<'_>, decode: &DecodeFn<'c, '_>, cancel: &CancelToken) {
    let (m, cv) = sync;
    let idct = S::idct();
    let n = ctx.f.mcuy;
    let mut b = lock(m);
    while b.error.is_none() && b.left > 0 {
        let Some(task) = b.take() else {
            b = cv.wait(b).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        drop(b);
        let mut done_idct = None;
        let res = cancel.check().and_then(|_| match task {
            Task::Decode(g) => decode(g, &mut |k, row| {
                cancel.check()?;
                let mut b = lock(m);
                if let Some(slot) = b.coefs.get_mut(k) {
                    *slot = Some(row);
                    b.idct.push_back(k);
                }
                cv.notify_all();
                Ok(())
            }),
            Task::Idct(k, coefs, mut planes) => {
                idct_row(ctx, idct, &coefs, &mut planes);
                done_idct = Some((k, planes.map(|p| &*p)));
                Ok(())
            }
            Task::Color(k, band, near) => {
                color_band(ctx, k, &near, band);
                Ok(())
            }
        });
        b = lock(m);
        match res {
            Err(e) => {
                b.error.get_or_insert(e);
            }
            Ok(()) => {
                if let Some((k, p)) = done_idct {
                    b.planes[k] = Some(p);
                    for j in k.saturating_sub(1)..(k + 2).min(n) {
                        b.queue_color(j);
                    }
                }
                b.left -= 1;
            }
        }
        cv.notify_all();
    }
    cv.notify_all();
}

/// Inverse DCT of one MCU row of every component.
fn idct_row<S: Sample>(ctx: &Ctx<'_>, idct: IdctFn<S>, coefs: &Row<'_, i16>, planes: &mut RowMut<'_, S>) {
    let bs = ctx.bs;
    for (ci, c) in ctx.f.comps.iter().enumerate() {
        let stride = c.pbw * bs;
        let q = &ctx.quant[ci];
        for (brow, prow) in coefs[ci].chunks_exact(c.pbw * 64).zip(planes[ci].chunks_mut(stride * bs)) {
            for (bx, blk) in brow.as_chunks::<64>().0.iter().enumerate() {
                if bs == 8 {
                    idct(blk, q, &mut prow[bx * 8..], stride);
                } else {
                    ctx.reduced.block(blk, q, &mut prow[bx * bs..], stride);
                }
            }
        }
    }
}

/// Upsampling and colour conversion of the pixel rows of MCU row `k`.
/// `near` holds the samples of MCU rows k-1, k and k+1.
fn color_band<S: Sample, P: Pixel>(ctx: &Ctx<'_>, k: usize, near: &[Option<Row<'_, S>>; 3], band: &mut [P]) {
    let f = ctx.f;
    let w = f.width;
    let nc = f.comps.len();
    // row y of component ci
    let plane_row = |ci: usize, y: usize| -> &[S] {
        let c = &f.comps[ci];
        let (rows, stride) = (ctx.bs * c.v, c.pbw * ctx.bs);
        let slot = (y / rows + 1).checked_sub(k).filter(|&s| s < 3);
        let local = y % rows;
        slot.and_then(|s| near[s]).and_then(|r| r[ci].get(local * stride..(local + 1) * stride)).unwrap_or(&[])
    };
    let mut tmp: Vec<Vec<S>> = (0..nc).map(|_| vec![S::default(); w]).collect();
    let mut colsum = Vec::new();
    for (i, out) in band.chunks_exact_mut(w).enumerate() {
        let y = k * ctx.bs * f.vmax + i;
        for (ci, c) in f.comps.iter().enumerate() {
            if c.h != f.hmax || c.v != f.vmax {
                upsample_row(f, c, ctx.bs, y, |cy| plane_row(ci, cy), &mut colsum, &mut tmp[ci]);
            }
        }
        let mut src: [&[S]; 4] = [&[]; 4];
        for (ci, c) in f.comps.iter().enumerate() {
            src[ci] = if c.h == f.hmax && c.v == f.vmax { plane_row(ci, y) } else { &tmp[ci] };
        }
        convert_row(ctx.color, src, out);
    }
}

/// Upsample one component row to the full width (`out.len()` samples).
/// `row(cy)` gives the component's row `cy`; `bs` is samples per block side.
#[allow(clippy::too_many_arguments)]
fn upsample_row<'b, S: Sample>(f: &Frame, c: &Component, bs: usize, y: usize, row: impl Fn(usize) -> &'b [S], colsum: &mut Vec<u32>, out: &mut [S]) {
    let rx = f.hmax / c.h;
    let ry = f.vmax / c.v;
    let exact = f.hmax.is_multiple_of(c.h) && f.vmax.is_multiple_of(c.v);
    let w = out.len();
    let last = c.sh.saturating_sub(1);
    let put = |out: &mut [S], i: usize, v: u32| {
        if let Some(o) = out.get_mut(i) {
            *o = S::new(v);
        }
    };
    if exact && rx == 2 && (ry == 1 || ry == 2) && c.sw >= 2 {
        let cy = y / ry;
        let near = row(cy);
        let near = &near[..c.sw.min(near.len())];
        if ry == 2 {
            let fy = if y.is_multiple_of(2) { cy.saturating_sub(1) } else { (cy + 1).min(last) };
            colsum.clear();
            colsum.extend(near.iter().zip(row(fy)).map(|(&a, &b)| 3 * a.get() + b.get()));
            let cs = &colsum[..];
            let n = cs.len();
            // two outputs per sample: the left one leans on the previous
            // column, the right one on the next
            for x in 0..n {
                let l = if x == 0 { cs[0] * 4 } else { 3 * cs[x] + cs[x - 1] };
                let r = if x + 1 == n { cs[x] * 4 } else { 3 * cs[x] + cs[x + 1] };
                put(out, 2 * x, (l + 8) >> 4);
                put(out, 2 * x + 1, (r + 7) >> 4);
            }
        } else {
            let n = near.len();
            for x in 0..n {
                let s = near[x].get();
                let l = if x == 0 { s * 4 } else { 3 * s + near[x - 1].get() + 1 };
                let r = if x + 1 == n { s * 4 } else { 3 * s + near[x + 1].get() + 2 };
                put(out, 2 * x, l >> 2);
                put(out, 2 * x + 1, r >> 2);
            }
        }
        return;
    }
    if exact && rx == 1 && ry == 2 {
        // 4:4:0: blend with the nearer neighbour row
        let cy = y / 2;
        let (fy, bias) = if y.is_multiple_of(2) { (cy.saturating_sub(1), 1) } else { ((cy + 1).min(last), 2) };
        for ((o, &a), &b) in out.iter_mut().zip(row(cy)).zip(row(fy)) {
            *o = S::new((3 * a.get() + b.get() + bias) >> 2);
        }
        return;
    }
    // Repeat samples.
    let src = row((y * c.v / f.vmax).min(c.pbh * bs - 1));
    if src.is_empty() {
        return;
    }
    for (x, o) in out.iter_mut().enumerate() {
        let sx = if exact { x / rx } else { x * c.h / f.hmax };
        *o = src[sx.min(src.len() - 1)];
    }
    let _ = w;
}

/// One row of samples to pixels.
fn convert_row<S: Sample, P: Pixel>(kind: ColorKind, src: [&[S]; 4], out: &mut [P]) {
    let max = S::MAX;
    let mul = |a: u32, k: u32| (a * k + max / 2) / max;
    match kind {
        ColorKind::Gray => {
            for (o, &g) in out.iter_mut().zip(src[0]) {
                *o = P::rgb(g.get(), g.get(), g.get(), max);
            }
        }
        ColorKind::Rgb => {
            for (o, ((&r, &g), &b)) in out.iter_mut().zip(src[0].iter().zip(src[1]).zip(src[2])) {
                *o = P::rgb(r.get(), g.get(), b.get(), max);
            }
        }
        ColorKind::Ycc => {
            for (o, ((&y, &cb), &cr)) in out.iter_mut().zip(src[0].iter().zip(src[1]).zip(src[2])) {
                let (r, g, b) = ycc(y, cb, cr);
                *o = P::rgb(r, g, b, max);
            }
        }
        ColorKind::Cmyk => {
            for (o, (((&c, &m), &y), &k)) in out.iter_mut().zip(src[0].iter().zip(src[1]).zip(src[2]).zip(src[3])) {
                let k = k.get();
                *o = P::rgb(mul(c.get(), k), mul(m.get(), k), mul(y.get(), k), max);
            }
        }
        ColorKind::Ycck => {
            for (o, (((&y, &cb), &cr), &k)) in out.iter_mut().zip(src[0].iter().zip(src[1]).zip(src[2]).zip(src[3])) {
                let (r, g, b) = ycc(y, cb, cr);
                let k = k.get();
                *o = P::rgb(mul(max - r, k), mul(max - g, k), mul(max - b, k), max);
            }
        }
    }
}

/// YCbCr (JFIF, full range) to RGB, 16-bit fixed point.
#[inline(always)]
fn ycc<S: Sample>(y: S, cb: S, cr: S) -> (u32, u32, u32) {
    let half = S::MAX.div_ceil(2) as i32;
    let max = S::MAX as i32;
    let y = (y.get() as i32) << 16;
    let cb = cb.get() as i32 - half;
    let cr = cr.get() as i32 - half;
    let r = (y + 91881 * cr + 32768) >> 16;
    let g = (y - 22554 * cb - 46802 * cr + 32768) >> 16;
    let b = (y + 116130 * cb + 32768) >> 16;
    (r.clamp(0, max) as u32, g.clamp(0, max) as u32, b.clamp(0, max) as u32)
}

/// Lossless JPEG (SOF3).
fn lossless<P: Pixel>(d: &[u8], orientation: Orientation) -> Result<Pixels<P>> {
    let l = crate::ljpeg::decode(d)?;
    let n = util::check_size(l.width as u32, l.height as u32)?;
    let max = (1u32 << l.precision) - 1;
    let mut pixels = zeroed::<P>(n, l.width, l.height)?;
    let nc = l.components.max(1);
    for (o, p) in pixels.iter_mut().zip(l.samples.chunks_exact(nc)) {
        let s = |i: usize| (p[i] as u32).min(max);
        *o = if nc < 3 { P::rgb(s(0), s(0), s(0), max) } else { P::rgb(s(0), s(1), s(2), max) };
    }
    Ok(Pixels { width: l.width, height: l.height, pixels, orientation, icc: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icc_chunks_join_in_any_order() {
        let parts: Vec<(u8, u8, &[u8])> = vec![(2, 3, b"cd"), (3, 3, b"e"), (1, 3, b"ab")];
        assert_eq!(join_icc(&parts).as_deref(), Some(&b"abcde"[..]));
        // missing, repeated or inconsistent chunks: no profile
        assert_eq!(join_icc(&parts[..2]), None);
        assert_eq!(join_icc(&[(1, 2, b"a"), (1, 2, b"b")]), None);
        assert_eq!(join_icc(&[(1, 1, b"a"), (2, 2, b"b")]), None);
        assert_eq!(join_icc(&[(1, 1, b"abc")]).as_deref(), Some(&b"abc"[..]));
    }

    #[test]
    fn restart_markers_are_found() {
        let d = [1, 2, 0xFF, 0, 3, 0xFF, 0xD3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0xFF, 0xFF, 0xD0, 1, 0xFF, 0xD9];
        assert_eq!(find_restart(&d, 0), (7, false));
        assert_eq!(find_restart(&d, 7), (19, false));
        assert_eq!(find_restart(&d, 19), (20, true));
        assert_eq!(find_restart(&d[..5], 0), (5, true));
    }
}
