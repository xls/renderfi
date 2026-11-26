//! JPEG decoder: baseline, extended (8-bit) and progressive Huffman JPEG,
//! and lossless JPEG (SOF3, through the lossless decoder).
//!
//! - any chroma subsampling (4:4:4, 4:2:2, 4:2:0, 4:4:0, 4:1:1...); 4:2:2,
//!   4:2:0 and 4:4:0 chroma is upsampled smoothly ("fancy" upsampling, as libjpeg
//!   does), other ratios by repeating samples;
//! - restart markers;
//! - grayscale, YCbCr, RGB, CMYK and YCCK (Adobe);
//! - the EXIF orientation is applied.
//!
//! The inverse DCT works in f32 and skips zero coefficients, so it cannot
//! overflow on hostile data and is fast on typical (sparse) blocks.
//! Arithmetic coding and 12-bit precision are not supported.

use crate::image::{ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{CancelToken, DecodeOptions, DecoderProvider, Source};
use crate::util::{self, be16, corrupt, opaque, unsupported};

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
                0xC0..=0xCF if !matches!(m, 0xC4 | 0xC8 | 0xCC) => {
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
        decode_with(source.bytes(), &options.cancel)
    }
}

/// Decode a JPEG file.
pub fn decode(data: &[u8]) -> Result<ImageBuf> {
    decode_with(data, &CancelToken::new())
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

/// A Huffman table with a 9-bit lookup and, for AC tables, a lookup that
/// also decodes small coefficient values.
struct Huffman {
    /// (length << 8 | symbol), 0 = longer code.
    fast: [u16; 512],
    /// AC fast path: value << 8 | run << 4 | (code + value bits), 0 = none.
    fast_ac: [i16; 512],
    maxcode: [i32; 18],
    mincode: [i32; 17],
    valptr: [i32; 17],
    vals: Vec<u8>,
}

impl Huffman {
    fn new(counts: &[u8], vals: &[u8]) -> Result<Huffman> {
        let mut h = Huffman { fast: [0; 512], fast_ac: [0; 512], maxcode: [-1; 18], mincode: [0; 17], valptr: [0; 17], vals: vals.to_vec() };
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
                if len <= 9 {
                    let shift = 9 - len;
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
        for idx in 0..512usize {
            let e = h.fast[idx];
            if e == 0 {
                continue;
            }
            let (len, rs) = ((e >> 8) as usize, (e & 0xFF) as usize);
            let (run, s) = (rs >> 4, rs & 15);
            if s != 0 && len + s <= 9 {
                let mut v = (((idx << len) & 511) >> (9 - s)) as i32;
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
            let x = !v;
            if (x.wrapping_sub(0x0101_0101_0101_0101) & v & 0x8080_8080_8080_8080) == 0 {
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
        let e = h.fast[self.peek(9) as usize];
        if e != 0 {
            self.consume((e >> 8) as u32);
            return Ok(e as u8);
        }
        for len in 10..=16u32 {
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
        self.marker = false;
        let d = self.d;
        let mut p = self.pos;
        while p + 1 < d.len() {
            if d[p] == 0xFF && (0xD0..=0xD7).contains(&d[p + 1]) {
                self.pos = p + 2;
                return;
            }
            if d[p] == 0xFF && d[p + 1] != 0 && d[p + 1] != 0xFF {
                // some other marker: stop here, the data is broken
                self.pos = p;
                self.marker = true;
                return;
            }
            p += 1;
        }
        self.pos = d.len();
    }
}

struct Component {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// Blocks that hold image data.
    bw: usize,
    bh: usize,
    /// Blocks including the MCU padding (plane is `pbw*8 x pbh*8`).
    pbw: usize,
    pbh: usize,
    /// Samples that hold image data.
    sw: usize,
    sh: usize,
    plane: Vec<u8>,
    /// Quantized coefficients, 64 per block, natural order.
    coefs: Vec<i16>,
    dc_pred: i32,
    dc_tab: usize,
    ac_tab: usize,
}

struct Frame {
    width: usize,
    height: usize,
    progressive: bool,
    comps: Vec<Component>,
    hmax: usize,
    vmax: usize,
    mcux: usize,
    mcuy: usize,
}

struct State {
    qt: [Option<[u16; 64]>; 4],
    dc: [Option<Huffman>; 4],
    ac: [Option<Huffman>; 4],
    restart: usize,
    adobe: Option<u8>,
    orientation: Orientation,
    frame: Option<Frame>,
    eobrun: u32,
}

pub(crate) fn decode_with(d: &[u8], cancel: &CancelToken) -> Result<ImageBuf> {
    if !d.starts_with(&[0xFF, 0xD8]) {
        return Err(corrupt(FORMAT, "not a JPEG file"));
    }
    let mut st = State {
        qt: [None; 4],
        dc: [None, None, None, None],
        ac: [None, None, None, None],
        restart: 0,
        adobe: None,
        orientation: Orientation::Normal,
        frame: None,
        eobrun: 0,
    };
    let mut pos = 2;
    let mut scans = 0;
    while let Some((m, body, next)) = next_segment(d, pos)? {
        pos = next;
        match m {
            0xD9 => break,
            0xDB => read_dqt(&mut st, body)?,
            0xC4 => read_dht(&mut st, body)?,
            0xDD => st.restart = be16(body, 0).ok_or_else(|| corrupt(FORMAT, "short DRI"))? as usize,
            0xE1 if body.starts_with(b"Exif\0\0") => st.orientation = crate::exif::orientation_from_exif(body),
            0xEE if body.starts_with(b"Adobe") && body.len() >= 12 => st.adobe = Some(body[11]),
            0xC0..=0xC2 => {
                if st.frame.is_some() {
                    return Err(corrupt(FORMAT, "two frame headers"));
                }
                st.frame = Some(read_sof(body, m == 0xC2, d.len())?);
            }
            0xC3 => return lossless(d, st.orientation),
            0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err(unsupported(FORMAT, "arithmetic coding or hierarchical mode"));
            }
            0xDA => {
                pos = scan(&mut st, d, body, next, cancel)?;
                scans += 1;
            }
            _ => {}
        }
    }
    let mut frame = st.frame.take().ok_or_else(|| corrupt(FORMAT, "no frame header"))?;
    if scans == 0 {
        return Err(corrupt(FORMAT, "no image data"));
    }
    for c in &mut frame.comps {
        let q = st.qt[c.tq].ok_or_else(|| corrupt(FORMAT, "missing quantization table"))?;
        idct_component(c, &q);
    }
    cancel.check()?;
    let img = color_convert(&frame, st.adobe)?;
    crate::orient::apply_orientation(img, st.orientation)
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

/// `file_len` bounds the image size: every block costs at least one bit.
fn read_sof(b: &[u8], progressive: bool, file_len: usize) -> Result<Frame> {
    if b.len() < 6 {
        return Err(corrupt(FORMAT, "short frame header"));
    }
    if b[0] != 8 {
        return Err(unsupported(FORMAT, format!("{}-bit precision", b[0])));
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
        comps.push(Component {
            id: c[0],
            h,
            v,
            tq: c[2] as usize,
            bw: 0,
            bh: 0,
            pbw: 0,
            pbh: 0,
            sw: 0,
            sh: 0,
            plane: Vec::new(),
            coefs: Vec::new(),
            dc_pred: 0,
            dc_tab: 0,
            ac_tab: 0,
        });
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
        let samples = c.pbw * 8 * c.pbh * 8;
        c.plane = util::alloc(samples, width as u32, height as u32)?;
        c.coefs = util::alloc_touched(samples, width as u32, height as u32)?;
    }
    Ok(Frame { width, height, progressive, comps, hmax, vmax, mcux, mcuy })
}

/// Decode one scan. Returns the position to look for the next marker.
fn scan(st: &mut State, d: &[u8], b: &[u8], data_start: usize, cancel: &CancelToken) -> Result<usize> {
    let frame = st.frame.as_mut().ok_or_else(|| corrupt(FORMAT, "scan before frame header"))?;
    let ns = *b.first().ok_or_else(|| corrupt(FORMAT, "short scan header"))? as usize;
    if !(1..=4).contains(&ns) || b.len() < 4 + 2 * ns {
        return Err(corrupt(FORMAT, "bad scan header"));
    }
    let mut sel = Vec::with_capacity(ns);
    for i in 0..ns {
        let (cid, tabs) = (b[1 + 2 * i], b[2 + 2 * i]);
        let ci = frame.comps.iter().position(|c| c.id == cid).ok_or_else(|| corrupt(FORMAT, "scan names an unknown component"))?;
        let (dt, at) = ((tabs >> 4) as usize, (tabs & 15) as usize);
        if dt > 3 || at > 3 {
            return Err(corrupt(FORMAT, "bad table selector"));
        }
        frame.comps[ci].dc_tab = dt;
        frame.comps[ci].ac_tab = at;
        frame.comps[ci].dc_pred = 0;
        sel.push(ci);
    }
    let p = 1 + 2 * ns;
    let (ss, se, ah, al) = (b[p] as usize, b[p + 1] as usize, (b[p + 2] >> 4) as u32, (b[p + 2] & 15) as u32);
    if frame.progressive {
        if ss > se || se > 63 || (ss == 0 && se != 0) || (ss > 0 && ns != 1) || al > 13 || ah > 13 {
            return Err(corrupt(FORMAT, "bad progressive scan"));
        }
    } else if ss != 0 || se != 63 {
        // Some encoders write odd values here; a sequential scan is always 0..63.
    }
    let spec = Spectral { ss, se, ah, al };
    st.eobrun = 0;
    let mut r = Reader::new(d, data_start);

    // Tables this scan needs.
    let need_dc = !frame.progressive || ss == 0;
    let need_ac = !frame.progressive || ss > 0;
    for &ci in &sel {
        let c = &frame.comps[ci];
        if need_dc && (!frame.progressive || ah == 0) && st.dc[c.dc_tab].is_none() {
            return Err(corrupt(FORMAT, "missing DC Huffman table"));
        }
        if need_ac && st.ac[c.ac_tab].is_none() {
            return Err(corrupt(FORMAT, "missing AC Huffman table"));
        }
        if !frame.progressive && st.qt[c.tq].is_none() {
            return Err(corrupt(FORMAT, "missing quantization table"));
        }
    }

    let tables = Tables { dc: &st.dc, ac: &st.ac };
    let restart = st.restart;
    let mut eobrun = 0u32;
    let mut count = 0usize;
    if ns == 1 {
        // Non-interleaved: the component's own blocks in raster order.
        let ci = sel[0];
        let (bw, bh) = (frame.comps[ci].bw, frame.comps[ci].bh);
        for by in 0..bh {
            if by % 16 == 0 {
                cancel.check()?;
            }
            for bx in 0..bw {
                if restart > 0 && count > 0 && count.is_multiple_of(restart) {
                    r.restart();
                    frame.comps[ci].dc_pred = 0;
                    eobrun = 0;
                }
                count += 1;
                let progressive = frame.progressive;
                let c = &mut frame.comps[ci];
                block(&mut r, c, bx, by, progressive, &spec, &tables, &mut eobrun)?;
            }
        }
    } else {
        for my in 0..frame.mcuy {
            if my % 4 == 0 {
                cancel.check()?;
            }
            for mx in 0..frame.mcux {
                if restart > 0 && count > 0 && count.is_multiple_of(restart) {
                    r.restart();
                    for &ci in &sel {
                        frame.comps[ci].dc_pred = 0;
                    }
                    eobrun = 0;
                }
                count += 1;
                let progressive = frame.progressive;
                for &ci in &sel {
                    let c = &mut frame.comps[ci];
                    for v in 0..c.v {
                        for h in 0..c.h {
                            let (bx, by) = (mx * c.h + h, my * c.v + v);
                            block(&mut r, c, bx, by, progressive, &spec, &tables, &mut eobrun)?;
                        }
                    }
                }
            }
        }
    }
    // The next marker is at or after where the reader stopped.
    Ok(if r.marker { r.pos } else { r.pos.saturating_sub((r.n / 8) as usize) })
}

struct Spectral {
    ss: usize,
    se: usize,
    ah: u32,
    al: u32,
}

struct Tables<'a> {
    dc: &'a [Option<Huffman>; 4],
    ac: &'a [Option<Huffman>; 4],
}

fn table(t: &Option<Huffman>) -> Result<&Huffman> {
    t.as_ref().ok_or_else(|| corrupt(FORMAT, "missing Huffman table"))
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn block(
    r: &mut Reader<'_>,
    c: &mut Component,
    bx: usize,
    by: usize,
    progressive: bool,
    sp: &Spectral,
    t: &Tables<'_>,
    eobrun: &mut u32,
) -> Result<()> {
    let i = (by * c.pbw + bx) * 64;
    let coefs: &mut [i16; 64] = (&mut c.coefs[i..i + 64]).try_into().map_err(|_| corrupt(FORMAT, "block out of range"))?;
    if !progressive {
        *coefs = [0; 64];
        return decode_sequential(r, coefs, table(&t.dc[c.dc_tab])?, table(&t.ac[c.ac_tab])?, &mut c.dc_pred);
    }
    if sp.ss == 0 {
        if sp.ah == 0 {
            let s = r.huff(table(&t.dc[c.dc_tab])?)? as u32;
            if s > 15 {
                return Err(corrupt(FORMAT, "bad DC value size"));
            }
            c.dc_pred = c.dc_pred.wrapping_add(r.extend(s));
            coefs[0] = (c.dc_pred.wrapping_shl(sp.al)) as i16;
        } else if r.bit() {
            coefs[0] |= 1 << sp.al;
        }
        return Ok(());
    }
    let ac = table(&t.ac[c.ac_tab])?;
    if sp.ah == 0 {
        ac_first(r, coefs, ac, sp, eobrun)
    } else {
        ac_refine(r, coefs, ac, sp, eobrun)
    }
}

/// One baseline block: DC and AC coefficients, natural order, not dequantized.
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
        let f = ac.fast_ac[r.peek(9) as usize];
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

fn ac_first(r: &mut Reader<'_>, coefs: &mut [i16; 64], ac: &Huffman, sp: &Spectral, eobrun: &mut u32) -> Result<()> {
    if *eobrun > 0 {
        *eobrun -= 1;
        return Ok(());
    }
    let mut k = sp.ss;
    while k <= sp.se {
        if r.n < 32 {
            r.fill();
        }
        let f = ac.fast_ac[r.peek(9) as usize];
        if f != 0 {
            k += ((f >> 4) & 15) as usize;
            r.consume((f & 15) as u32);
            let z = *ZIGZAG.get(k).ok_or_else(|| corrupt(FORMAT, "coefficient index past 63"))?;
            coefs[z as usize] = ((f >> 8) as i32).wrapping_shl(sp.al) as i16;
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
        coefs[z as usize] = r.extend(s).wrapping_shl(sp.al) as i16;
        k += 1;
    }
    Ok(())
}

fn ac_refine(r: &mut Reader<'_>, coefs: &mut [i16; 64], ac: &Huffman, sp: &Spectral, eobrun: &mut u32) -> Result<()> {
    let bit = (1i32 << sp.al) as i16;
    let refine = |r: &mut Reader<'_>, p: &mut i16| {
        if r.bit() && *p & bit == 0 {
            *p = if *p > 0 { p.wrapping_add(bit) } else { p.wrapping_sub(bit) };
        }
    };
    if *eobrun > 0 {
        *eobrun -= 1;
        for k in sp.ss..=sp.se {
            let p = &mut coefs[ZIGZAG[k] as usize];
            if *p != 0 {
                refine(r, p);
            }
        }
        return Ok(());
    }
    let mut k = sp.ss;
    while k <= sp.se {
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
        while k <= sp.se {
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

/// The DCT basis: `BASIS[u][x] = c(u) / 2 * cos((2x + 1) u pi / 16)`.
fn basis() -> &'static [[f32; 8]; 8] {
    static B: std::sync::OnceLock<[[f32; 8]; 8]> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let mut b = [[0f32; 8]; 8];
        for (u, row) in b.iter_mut().enumerate() {
            let cu = if u == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
            for (x, v) in row.iter_mut().enumerate() {
                *v = (cu / 2.0 * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos()) as f32;
            }
        }
        b
    })
}

/// Inverse DCT of one block (natural order, quantized) into 8 rows of `out`.
/// Zero coefficients and zero rows cost nothing.
#[inline]
fn idct_block(blk: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize) {
    let b = basis();
    // DC only: a flat block.
    if blk[1..].iter().all(|&c| c == 0) {
        let v = (blk[0] as f32 * q[0] as f32 / 8.0 + 128.5) as u8;
        for y in 0..8 {
            if let Some(row) = out.get_mut(y * stride..y * stride + 8) {
                row.fill(v);
            }
        }
        return;
    }
    // Rows: tmp[v][x] = sum_u F[v][u] * B[u][x]
    let mut tmp = [[0f32; 8]; 8];
    let mut rows = 0u8;
    for v in 0..8 {
        for u in 0..8 {
            let c = blk[v * 8 + u];
            if c != 0 {
                let f = c as f32 * q[v * 8 + u] as f32;
                for x in 0..8 {
                    tmp[v][x] += f * b[u][x];
                }
                rows |= 1 << v;
            }
        }
    }
    // Columns: out[y][x] = sum_v B[v][y] * tmp[v][x]
    let mut res = [[128.5f32; 8]; 8];
    for v in 0..8 {
        if rows & (1 << v) == 0 {
            continue;
        }
        for y in 0..8 {
            let f = b[v][y];
            for x in 0..8 {
                res[y][x] += f * tmp[v][x];
            }
        }
    }
    for (y, r) in res.iter().enumerate() {
        if let Some(row) = out.get_mut(y * stride..y * stride + 8) {
            for (o, &v) in row.iter_mut().zip(r) {
                *o = v as u8; // saturating cast: clamps to 0..255
            }
        }
    }
}

/// Inverse DCT of every block of a progressive component, on several threads.
fn idct_component(c: &mut Component, q: &[u16; 64]) {
    let stride = c.pbw * 8;
    let coefs = &c.coefs;
    let pbw = c.pbw;
    util::parallel_rows(&mut c.plane, stride * 8, |by0, band| {
        for (i, rows) in band.chunks_mut(stride * 8).enumerate() {
            let by = by0 + i;
            for bx in 0..pbw {
                let k = (by * pbw + bx) * 64;
                if let Some(blk) = coefs.get(k..k + 64).and_then(|s| <&[i16; 64]>::try_from(s).ok()) {
                    idct_block(blk, q, &mut rows[bx * 8..], stride);
                }
            }
        }
    });
}

/// Upsample one component row to the full width (`out.len()` samples).
fn upsample_row(f: &Frame, c: &Component, y: usize, colsum: &mut Vec<u16>, out: &mut [u8]) {
    let stride = c.pbw * 8;
    let rx = f.hmax / c.h;
    let ry = f.vmax / c.v;
    let exact = f.hmax.is_multiple_of(c.h) && f.vmax.is_multiple_of(c.v);
    let w = out.len();
    if exact && rx == 2 && (ry == 1 || ry == 2) && c.sw >= 2 {
        let cy = y / ry;
        let near = &c.plane[cy * stride..cy * stride + c.sw];
        let cw = c.sw;
        if ry == 2 {
            let fy = if y.is_multiple_of(2) { cy.saturating_sub(1) } else { (cy + 1).min(c.sh - 1) };
            let far = &c.plane[fy * stride..fy * stride + cw];
            colsum.clear();
            colsum.extend(near.iter().zip(far).map(|(&a, &b)| 3 * a as u16 + b as u16));
            let cs = &colsum[..];
            let mut put = |i: usize, v: u16| {
                if i < w {
                    out[i] = v as u8;
                }
            };
            // two outputs per sample: the left one leans on the previous
            // column, the right one on the next
            for x in 0..cw {
                let l = if x == 0 { cs[0] * 4 } else { 3 * cs[x] + cs[x - 1] };
                let r = if x + 1 == cw { cs[x] * 4 } else { 3 * cs[x] + cs[x + 1] };
                put(2 * x, (l + 8) >> 4);
                put(2 * x + 1, (r + 7) >> 4);
            }
        } else {
            let mut put = |i: usize, v: u16| {
                if i < w {
                    out[i] = v as u8;
                }
            };
            for x in 0..cw {
                let s = near[x] as u16;
                let l = if x == 0 { s * 4 } else { 3 * s + near[x - 1] as u16 + 1 };
                let r = if x + 1 == cw { s * 4 } else { 3 * s + near[x + 1] as u16 + 2 };
                put(2 * x, l >> 2);
                put(2 * x + 1, r >> 2);
            }
        }
        return;
    }
    if exact && rx == 1 && ry == 2 {
        // 4:4:0: blend with the nearer neighbour row
        let cy = y / 2;
        let (fy, bias) = if y.is_multiple_of(2) { (cy.saturating_sub(1), 1) } else { ((cy + 1).min(c.sh - 1), 2) };
        let near = &c.plane[cy * stride..cy * stride + w];
        let far = &c.plane[fy * stride..fy * stride + w];
        for ((o, &a), &b) in out.iter_mut().zip(near).zip(far) {
            *o = ((3 * a as u16 + b as u16 + bias) >> 2) as u8;
        }
        return;
    }
    // Repeat samples.
    let cy = (y * c.v / f.vmax).min(c.pbh * 8 - 1);
    let row = &c.plane[cy * stride..(cy + 1) * stride];
    if exact {
        for (x, o) in out.iter_mut().enumerate() {
            *o = row[x / rx];
        }
    } else {
        for (x, o) in out.iter_mut().enumerate() {
            *o = row[(x * c.h / f.hmax).min(stride - 1)];
        }
    }
}

fn color_convert(f: &Frame, adobe: Option<u8>) -> Result<ImageBuf> {
    let (w, h) = (f.width, f.height);
    let n = util::check_size(w as u32, h as u32)?;
    let mut px = util::alloc::<u32>(n, w as u32, h as u32)?;
    let nc = f.comps.len();
    let rgb = nc == 3 && (adobe == Some(0) || (f.comps[0].id == b'R' && f.comps[1].id == b'G' && f.comps[2].id == b'B'));
    let ycck = nc == 4 && adobe == Some(2);
    util::parallel_rows(&mut px, w, |y0, band| {
        let mut rows = vec![vec![0u8; w]; nc];
        let mut colsum = Vec::new();
        for (i, out) in band.chunks_exact_mut(w).enumerate() {
            let y = y0 + i;
            // full-size components are used in place, others upsampled
            let mut src: [&[u8]; 4] = [&[]; 4];
            for (ci, c) in f.comps.iter().enumerate() {
                if c.h == f.hmax && c.v == f.vmax {
                    let stride = c.pbw * 8;
                    src[ci] = &c.plane[y * stride..y * stride + w];
                } else {
                    upsample_row(f, c, y, &mut colsum, &mut rows[ci]);
                }
            }
            for (ci, c) in f.comps.iter().enumerate() {
                if !(c.h == f.hmax && c.v == f.vmax) {
                    src[ci] = &rows[ci];
                }
            }
            match nc {
                1 => {
                    for (o, &g) in out.iter_mut().zip(src[0]) {
                        *o = opaque(g, g, g);
                    }
                }
                3 if rgb => {
                    for (x, o) in out.iter_mut().enumerate() {
                        *o = opaque(src[0][x], src[1][x], src[2][x]);
                    }
                }
                3 => ycc_row(src[0], src[1], src[2], out),
                _ => {
                    if ycck {
                        ycc_row(src[0], src[1], src[2], out);
                    }
                    for (x, o) in out.iter_mut().enumerate() {
                        let k = src[3][x] as u32;
                        let (c, m, yy) = if ycck {
                            (255 - ((*o >> 16) & 255), 255 - ((*o >> 8) & 255), 255 - (*o & 255))
                        } else {
                            (src[0][x] as u32, src[1][x] as u32, src[2][x] as u32)
                        };
                        // Adobe CMYK is stored inverted: 255 means no ink.
                        *o = opaque(util::mul255(c, k) as u8, util::mul255(m, k) as u8, util::mul255(yy, k) as u8);
                    }
                }
            }
        }
    });
    ImageBuf::new(w as u32, h as u32, px)
}

/// YCbCr (JFIF, full range) to opaque RGB, 16-bit fixed point.
#[inline]
fn ycc_row(y: &[u8], cb: &[u8], cr: &[u8], out: &mut [u32]) {
    for (((o, &y), &cb), &cr) in out.iter_mut().zip(y).zip(cb).zip(cr) {
        let y = (y as i32) << 16;
        let cb = cb as i32 - 128;
        let cr = cr as i32 - 128;
        let r = (y + 91881 * cr + 32768) >> 16;
        let g = (y - 22554 * cb - 46802 * cr + 32768) >> 16;
        let b = (y + 116130 * cb + 32768) >> 16;
        *o = opaque(r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8);
    }
}

/// Lossless JPEG (SOF3): samples are scaled to 8 bits.
fn lossless(d: &[u8], orientation: Orientation) -> Result<ImageBuf> {
    let l = crate::ljpeg::decode(d)?;
    let (w, h) = (l.width as u32, l.height as u32);
    let n = util::check_size(w, h)?;
    let max = (1u32 << l.precision) - 1;
    let s = |v: u16| util::scale_to_u8(v as u32, max);
    let mut px = util::alloc::<u32>(n, w, h)?;
    let nc = l.components;
    for (o, p) in px.iter_mut().zip(l.samples.chunks_exact(nc.max(1))) {
        *o = match nc {
            1 | 2 => opaque(s(p[0]), s(p[0]), s(p[0])),
            _ => opaque(s(p[0]), s(p[1]), s(p[2])),
        };
    }
    crate::orient::apply_orientation(ImageBuf::new(w, h, px)?, orientation)
}
