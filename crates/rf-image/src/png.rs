//! PNG decoder: all colour types and bit depths, palette and tRNS, Adam7
//! interlace, the eXIf orientation. 16-bit samples are reduced to 8 bits;
//! gamma and colour profiles are ignored; chunk CRCs are not checked.

use crate::image::{ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{CancelToken, DecodeOptions, DecoderProvider, Source};
use crate::util::{self, be32, corrupt, opaque, premul, unsupported};
use std::borrow::Cow;

const FORMAT: &str = "png";

/// The 8 bytes every PNG file starts with.
pub const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Decodes PNG files.
#[derive(Clone, Copy, Debug, Default)]
pub struct PngDecoder;

impl DecoderProvider for PngDecoder {
    fn id(&self) -> &'static str {
        FORMAT
    }
    fn name(&self) -> &'static str {
        "PNG image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["png"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(&SIGNATURE)
    }
    fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        let p = parse(source.bytes())?;
        let (width, height) = p.orientation.oriented(p.h.width, p.h.height);
        Ok(ImageMeta {
            width,
            height,
            format: FORMAT,
            has_alpha: matches!(p.h.color, 4 | 6) || p.trns.is_some(),
            orientation: p.orientation,
        })
    }
    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf> {
        decode_with(source.bytes(), &options.cancel)
    }
}

/// Decode a PNG file.
pub fn decode(data: &[u8]) -> Result<ImageBuf> {
    decode_with(data, &CancelToken::new())
}

#[derive(Clone, Copy)]
struct Header {
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
    interlace: bool,
}

impl Header {
    fn channels(&self) -> usize {
        match self.color {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1,
        }
    }
    fn bits_per_pixel(&self) -> usize {
        self.channels() * self.depth as usize
    }
    fn row_bytes(&self, w: u32) -> usize {
        (w as usize * self.bits_per_pixel()).div_ceil(8)
    }
}

struct Parsed<'a> {
    h: Header,
    palette: Option<&'a [u8]>,
    trns: Option<&'a [u8]>,
    idat: Cow<'a, [u8]>,
    orientation: Orientation,
}

fn parse(d: &[u8]) -> Result<Parsed<'_>> {
    if !d.starts_with(&SIGNATURE) {
        return Err(corrupt(FORMAT, "not a PNG file"));
    }
    let mut pos = 8;
    let mut h = None;
    let (mut palette, mut trns, mut orientation) = (None, None, Orientation::Normal);
    let mut idat: Vec<&[u8]> = Vec::new();
    while let Some(len) = be32(d, pos) {
        let len = len as usize;
        let kind = d.get(pos + 4..pos + 8).ok_or_else(|| corrupt(FORMAT, "truncated chunk"))?;
        let Some(body) = d.get(pos + 8..(pos + 8).saturating_add(len)) else {
            // A cut-off last chunk: use what is there for IDAT, stop otherwise.
            if kind == b"IDAT" {
                idat.push(&d[(pos + 8).min(d.len())..]);
            }
            break;
        };
        match kind {
            b"IHDR" => {
                if body.len() < 13 {
                    return Err(corrupt(FORMAT, "short IHDR"));
                }
                let hd = Header {
                    width: be32(body, 0).unwrap_or(0),
                    height: be32(body, 4).unwrap_or(0),
                    depth: body[8],
                    color: body[9],
                    interlace: body[12] == 1,
                };
                let ok = match hd.color {
                    0 => matches!(hd.depth, 1 | 2 | 4 | 8 | 16),
                    3 => matches!(hd.depth, 1 | 2 | 4 | 8),
                    2 | 4 | 6 => matches!(hd.depth, 8 | 16),
                    _ => false,
                };
                if !ok {
                    return Err(corrupt(FORMAT, format!("bad colour type {} with depth {}", hd.color, hd.depth)));
                }
                if body[10] != 0 || body[11] != 0 || body[12] > 1 {
                    return Err(unsupported(FORMAT, "compression, filter or interlace method"));
                }
                util::check_size(hd.width, hd.height)?;
                h = Some(hd);
            }
            b"PLTE" => palette = Some(body),
            b"tRNS" => trns = Some(body),
            b"IDAT" => idat.push(body),
            b"eXIf" => orientation = crate::exif::orientation_from_exif(body),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + len;
    }
    let h = h.ok_or_else(|| corrupt(FORMAT, "no IHDR chunk"))?;
    if h.color == 3 && palette.is_none() {
        return Err(corrupt(FORMAT, "no palette"));
    }
    if idat.is_empty() {
        return Err(corrupt(FORMAT, "no image data"));
    }
    let idat = if idat.len() == 1 { Cow::Borrowed(idat[0]) } else { Cow::Owned(idat.concat()) };
    Ok(Parsed { h, palette, trns, idat, orientation })
}

const PASSES: [(u32, u32, u32, u32); 7] = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

/// The (width, height) of each pass; one full pass when not interlaced.
fn passes(h: &Header) -> Vec<(u32, u32, u32, u32, u32, u32)> {
    if !h.interlace {
        return vec![(0, 0, 1, 1, h.width, h.height)];
    }
    PASSES
        .iter()
        .map(|&(x0, y0, dx, dy)| {
            let pw = (h.width + dx - 1 - x0) / dx;
            let ph = (h.height + dy - 1 - y0) / dy;
            (x0, y0, dx, dy, pw, ph)
        })
        .filter(|p| p.4 > 0 && p.5 > 0)
        .collect()
}

pub(crate) fn decode_with(d: &[u8], cancel: &CancelToken) -> Result<ImageBuf> {
    let p = parse(d)?;
    let h = p.h;
    let passes = passes(&h);
    let need: usize = passes.iter().map(|q| q.5 as usize * (1 + h.row_bytes(q.4))).sum();
    let raw = crate::inflate::zlib(&p.idat, need, need)?;
    if raw.len() < need {
        return Err(corrupt(FORMAT, "image data ends too early"));
    }
    cancel.check()?;
    let conv = Converter::new(&h, p.palette, p.trns);
    let n = util::check_size(h.width, h.height)?;
    let mut px = util::alloc::<u32>(n, h.width, h.height)?;
    let mut raw = raw;
    let mut off = 0;
    let mut tmp = Vec::new();
    for &(x0, y0, dx, dy, pw, ph) in &passes {
        let rb = h.row_bytes(pw);
        let stride = rb + 1;
        let block = &mut raw[off..off + stride * ph as usize];
        unfilter_all(block, stride, (h.bits_per_pixel() / 8).max(1))?;
        cancel.check()?;
        if !h.interlace {
            let w = h.width as usize;
            let block = &*block;
            util::parallel_rows(&mut px, w, |y0, band| {
                for (i, out) in band.chunks_exact_mut(w).enumerate() {
                    let row = &block[(y0 + i) * stride + 1..(y0 + i + 1) * stride];
                    conv.row(row, out);
                }
            });
        } else {
            tmp.resize(pw as usize, 0);
            for py in 0..ph as usize {
                conv.row(&block[py * stride + 1..(py + 1) * stride], &mut tmp);
                let y = (y0 + py as u32 * dy) as usize;
                let line = &mut px[y * h.width as usize..(y + 1) * h.width as usize];
                for (i, &v) in tmp.iter().enumerate() {
                    line[(x0 + i as u32 * dx) as usize] = v;
                }
            }
        }
        off += stride * ph as usize;
    }
    crate::orient::apply_orientation(ImageBuf::new(h.width, h.height, px)?, p.orientation)
}

/// Undo the per-row filters of one pass in place. Each row is a filter
/// byte and `stride - 1` data bytes.
fn unfilter_all(block: &mut [u8], stride: usize, bpp: usize) -> Result<()> {
    match bpp {
        1 => unfilter::<1>(block, stride),
        2 => unfilter::<2>(block, stride),
        3 => unfilter::<3>(block, stride),
        4 => unfilter::<4>(block, stride),
        6 => unfilter::<6>(block, stride),
        _ => unfilter::<8>(block, stride),
    }
}

fn unfilter<const B: usize>(block: &mut [u8], stride: usize) -> Result<()> {
    let zero = vec![0u8; stride];
    let mut prev_start: Option<usize> = None;
    let mut start = 0;
    while start + stride <= block.len() {
        let (before, rest) = block.split_at_mut(start);
        let cur = &mut rest[..stride];
        let prev = match prev_start {
            Some(s) => &before[s + 1..s + stride],
            None => &zero[1..],
        };
        let f = cur[0];
        let cur = &mut cur[1..];
        // Pixel by pixel with the left (a) and upper-left (c) pixels kept in
        // registers: no index arithmetic, no bounds checks.
        match f {
            0 => {}
            1 => {
                let mut a = [0u8; B];
                for p in cur.as_chunks_mut::<B>().0 {
                    for j in 0..B {
                        p[j] = p[j].wrapping_add(a[j]);
                        a[j] = p[j];
                    }
                }
            }
            2 => {
                for (c, &p) in cur.iter_mut().zip(prev) {
                    *c = c.wrapping_add(p);
                }
            }
            3 => {
                let mut a = [0u8; B];
                for (p, up) in cur.as_chunks_mut::<B>().0.iter_mut().zip(prev.as_chunks::<B>().0) {
                    for j in 0..B {
                        p[j] = p[j].wrapping_add(((a[j] as u16 + up[j] as u16) >> 1) as u8);
                        a[j] = p[j];
                    }
                }
            }
            4 => {
                let (mut a, mut c) = ([0u8; B], [0u8; B]);
                for (p, up) in cur.as_chunks_mut::<B>().0.iter_mut().zip(prev.as_chunks::<B>().0) {
                    for j in 0..B {
                        p[j] = p[j].wrapping_add(paeth(a[j], up[j], c[j]));
                        a[j] = p[j];
                        c[j] = up[j];
                    }
                }
            }
            _ => return Err(corrupt(FORMAT, format!("bad filter type {f}"))),
        }
        prev_start = Some(start);
        start += stride;
    }
    Ok(())
}

#[inline(always)]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (a as i16, b as i16, c as i16);
    let pa = (ib - ic).abs();
    let pb = (ia - ic).abs();
    let pc = (ia + ib - 2 * ic).abs();
    // two selects instead of branches: noisy images make branches unpredictable
    let (t, tp) = if pb <= pc { (b, pb) } else { (c, pc) };
    if pa <= tp { a } else { t }
}

/// Turns unfiltered rows into premultiplied pixels.
struct Converter {
    h: Header,
    /// Palette (or gray levels for depths below 8), premultiplied.
    table: Vec<u32>,
    /// tRNS colour key for gray and RGB, as stored (full bit depth).
    key: Option<[u16; 3]>,
}

impl Converter {
    fn new(h: &Header, palette: Option<&[u8]>, trns: Option<&[u8]>) -> Converter {
        let mut table = Vec::new();
        let mut key = None;
        let u16_at = |t: &[u8], i: usize| t.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
        match h.color {
            3 => {
                let pal = palette.unwrap_or(&[]);
                // Indices past the palette show opaque black.
                table = vec![0xFF00_0000; 256];
                for (i, c) in pal.as_chunks::<3>().0.iter().take(256).enumerate() {
                    let a = trns.and_then(|t| t.get(i)).copied().unwrap_or(255);
                    table[i] = premul(c[0], c[1], c[2], a);
                }
            }
            0 => {
                let k = trns.and_then(|t| u16_at(t, 0));
                key = k.map(|g| [g, g, g]);
                if h.depth < 8 {
                    let max = (1u32 << h.depth) - 1;
                    table = (0..=max)
                        .map(|v| {
                            let g = (v * 255 / max) as u8;
                            if k == Some(v as u16) { 0 } else { opaque(g, g, g) }
                        })
                        .collect();
                }
            }
            2 => {
                if let (Some(r), Some(g), Some(b)) = (trns.and_then(|t| u16_at(t, 0)), trns.and_then(|t| u16_at(t, 2)), trns.and_then(|t| u16_at(t, 4))) {
                    key = Some([r, g, b]);
                }
            }
            _ => {}
        }
        Converter { h: *h, table, key }
    }

    fn row(&self, row: &[u8], out: &mut [u32]) {
        let h = &self.h;
        match (h.color, h.depth) {
            (3, 8) => {
                for (o, &i) in out.iter_mut().zip(row) {
                    *o = self.table[i as usize];
                }
            }
            (0 | 3, d) if d < 8 => {
                let per = 8 / d as usize;
                let mask = (1u8 << d) - 1;
                for (x, o) in out.iter_mut().enumerate() {
                    let byte = row[x / per];
                    let shift = 8 - d as usize * (x % per + 1);
                    let v = (byte >> shift) & mask;
                    *o = self.table.get(v as usize).copied().unwrap_or(0xFF00_0000);
                }
            }
            (0, 8) => match self.key {
                None => {
                    for (o, &g) in out.iter_mut().zip(row) {
                        *o = opaque(g, g, g);
                    }
                }
                Some(k) => {
                    for (o, &g) in out.iter_mut().zip(row) {
                        *o = if g as u16 == k[0] { 0 } else { opaque(g, g, g) };
                    }
                }
            },
            (0, _) => {
                for (o, s) in out.iter_mut().zip(row.as_chunks::<2>().0) {
                    let v = u16::from_be_bytes([s[0], s[1]]);
                    *o = if self.key.is_some_and(|k| k[0] == v) { 0 } else { opaque(s[0], s[0], s[0]) };
                }
            }
            (2, 8) => match self.key {
                None => {
                    for (o, s) in out.iter_mut().zip(row.as_chunks::<3>().0) {
                        *o = opaque(s[0], s[1], s[2]);
                    }
                }
                Some(k) => {
                    for (o, s) in out.iter_mut().zip(row.as_chunks::<3>().0) {
                        let hit = [s[0] as u16, s[1] as u16, s[2] as u16] == k;
                        *o = if hit { 0 } else { opaque(s[0], s[1], s[2]) };
                    }
                }
            },
            (2, _) => {
                for (o, s) in out.iter_mut().zip(row.as_chunks::<6>().0) {
                    let v = [u16::from_be_bytes([s[0], s[1]]), u16::from_be_bytes([s[2], s[3]]), u16::from_be_bytes([s[4], s[5]])];
                    *o = if self.key == Some(v) { 0 } else { opaque(s[0], s[2], s[4]) };
                }
            }
            (4, 8) => {
                for (o, s) in out.iter_mut().zip(row.as_chunks::<2>().0) {
                    *o = premul(s[0], s[0], s[0], s[1]);
                }
            }
            (4, _) => {
                for (o, s) in out.iter_mut().zip(row.as_chunks::<4>().0) {
                    *o = premul(s[0], s[0], s[0], s[2]);
                }
            }
            (6, 8) => {
                for (o, s) in out.iter_mut().zip(row.as_chunks::<4>().0) {
                    *o = premul(s[0], s[1], s[2], s[3]);
                }
            }
            _ => {
                for (o, s) in out.iter_mut().zip(row.as_chunks::<8>().0) {
                    *o = premul(s[0], s[2], s[4], s[6]);
                }
            }
        }
    }
}
