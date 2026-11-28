//! PNG and APNG decoder: all colour types and bit depths, palette and
//! tRNS, Adam7 interlace, the eXIf orientation, colour management (`sRGB`,
//! `iCCP`, `cHRM` and `gAMA`), 16-bit deep output, and APNG animation
//! (`acTL`, `fcTL`, `fdAT`, with every blend and dispose op). Chunk CRCs
//! are not checked.

use crate::anim::{AnimFrame, AnimationDecoder, Blend, Canvas, Dispose};
use crate::color::{Profile, Transform};
use crate::deep::{DeepFormat, DeepImage};
use crate::image::{ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{CancelToken, DecodeOptions, DecoderProvider, Source};
use crate::util::{self, be16, be32, corrupt, opaque, premul, unsupported};
use std::borrow::Cow;

const FORMAT: &str = "png";

/// The 8 bytes every PNG file starts with.
pub const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Decodes PNG and APNG files.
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
        &["png", "apng"]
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
        decode_with(source.bytes(), options)
    }
    fn decode_deep(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<Option<DeepImage>> {
        let p = parse(source.bytes())?;
        if p.h.depth != 16 {
            return Ok(None);
        }
        let conv = Converter::new(&p.h, p.palette, p.trns);
        let px = decode_image(&p.h, &join(source.bytes(), &p.idat), &options.cancel, |row, out| conv.row16(row, out))?;
        let mut img = DeepImage::new(p.h.width, p.h.height, DeepFormat::Rgba16, px.into_iter().flatten().collect())?;
        if let Some(t) = Transform::new(p.profile.as_ref(), options) {
            t.apply_deep(&mut img);
        }
        crate::orient::orient_deep(img, p.orientation).map(Some)
    }
    fn decode_animation<'a>(&self, source: &Source<'a>, options: &DecodeOptions) -> Result<Option<Box<dyn AnimationDecoder + 'a>>> {
        let p = parse(source.bytes())?;
        if p.frames.is_empty() {
            return Ok(None);
        }
        let canvas = Canvas::new(p.h.width, p.h.height)?;
        let transform = Transform::new(p.profile.as_ref(), options);
        let conv = Converter::new(&p.h, p.palette, p.trns);
        let (h, orientation, loops) = (p.h, p.orientation, p.plays);
        let frames = p.frames;
        Ok(Some(Box::new(Apng { source: source.clone(), h, conv, orientation, loops, frames, next: 0, canvas, transform, cancel: options.cancel.clone() })))
    }
}

/// Decode a PNG file (the default image of an APNG).
pub fn decode(data: &[u8]) -> Result<ImageBuf> {
    decode_with(data, &DecodeOptions::default())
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

/// An APNG frame: its `fcTL` fields and where its compressed data is.
#[derive(Clone)]
struct FrameDef {
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    delay_ms: u32,
    dispose: Dispose,
    blend: Blend,
    /// Byte ranges of the zlib stream (IDAT bodies, or fdAT bodies without
    /// the sequence number).
    data: Vec<(usize, usize)>,
}

struct Parsed<'a> {
    h: Header,
    palette: Option<&'a [u8]>,
    trns: Option<&'a [u8]>,
    /// Byte ranges of the IDAT bodies.
    idat: Vec<(usize, usize)>,
    orientation: Orientation,
    profile: Option<Profile>,
    /// APNG frames (empty for a still PNG) and the play count (0 = forever).
    frames: Vec<FrameDef>,
    plays: u32,
}

/// The bytes of `ranges` in one piece (borrowed when there is one range).
fn join<'a>(d: &'a [u8], ranges: &[(usize, usize)]) -> Cow<'a, [u8]> {
    match ranges {
        [(a, b)] => Cow::Borrowed(&d[*a..*b]),
        _ => Cow::Owned(ranges.iter().flat_map(|&(a, b)| &d[a..b]).copied().collect()),
    }
}

fn parse(d: &[u8]) -> Result<Parsed<'_>> {
    if !d.starts_with(&SIGNATURE) {
        return Err(corrupt(FORMAT, "not a PNG file"));
    }
    let mut pos = 8;
    let mut h = None;
    let (mut palette, mut trns, mut orientation) = (None, None, Orientation::Normal);
    let (mut srgb, mut iccp, mut gama, mut chrm) = (false, None, None, None);
    let mut idat = Vec::new();
    let (mut actl, mut frames, mut seen_idat) = (None, Vec::<FrameDef>::new(), false);
    // an fcTL before the first IDAT makes the default image frame 0
    let mut default_is_frame = false;
    // a bad fcTL drops the animation, the default image still shows
    let mut broken = false;
    while let Some(len) = be32(d, pos) {
        let len = len as usize;
        let kind = d.get(pos + 4..pos + 8).ok_or_else(|| corrupt(FORMAT, "truncated chunk"))?;
        let start = pos + 8;
        let Some(body) = d.get(start..start.saturating_add(len)) else {
            // A cut-off last chunk: use what is there for IDAT, stop otherwise.
            if kind == b"IDAT" {
                idat.push((start.min(d.len()), d.len()));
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
            b"IDAT" => {
                idat.push((start, start + len));
                seen_idat = true;
                if default_is_frame && let Some(f) = frames.first_mut() {
                    f.data.push((start, start + len));
                }
            }
            b"eXIf" => orientation = crate::exif::orientation_from_exif(body),
            b"sRGB" => srgb = true,
            b"iCCP" => iccp = Some(body),
            b"gAMA" => gama = be32(body, 0),
            b"cHRM" if body.len() >= 32 => chrm = Some(std::array::from_fn::<f64, 8, _>(|i| be32(body, 4 * i).unwrap_or(0) as f64 / 100_000.0)),
            b"acTL" if !seen_idat => actl = Some((be32(body, 0).unwrap_or(0), be32(body, 4).unwrap_or(0))),
            b"fcTL" if actl.is_some() => {
                let hd = h.ok_or_else(|| corrupt(FORMAT, "fcTL before IHDR"))?;
                default_is_frame |= !seen_idat && frames.is_empty();
                match frame_def(body, &hd) {
                    Ok(f) => frames.push(f),
                    Err(_) => broken = true,
                }
            }
            b"fdAT" if body.len() >= 4 => {
                if let Some(f) = frames.last_mut() {
                    f.data.push((start + 4, start + len));
                }
            }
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
    frames.retain(|f| !f.data.is_empty());
    if broken {
        frames.clear();
    }
    if let Some((n, _)) = actl {
        frames.truncate(n as usize);
    }
    let profile = profile(srgb, iccp, gama, chrm);
    Ok(Parsed { h, palette, trns, idat, orientation, profile, frames, plays: actl.map_or(0, |a| a.1) })
}

fn frame_def(b: &[u8], h: &Header) -> Result<FrameDef> {
    if b.len() < 26 {
        return Err(corrupt(FORMAT, "short fcTL"));
    }
    let v = |i| be32(b, i).unwrap_or(0);
    let (width, height, x, y) = (v(4), v(8), v(12), v(16));
    if width == 0 || height == 0 || x.checked_add(width).is_none_or(|e| e > h.width) || y.checked_add(height).is_none_or(|e| e > h.height) {
        return Err(corrupt(FORMAT, "frame outside the image"));
    }
    let (num, den) = (be16(b, 20).unwrap_or(0) as u32, be16(b, 22).unwrap_or(0) as u32);
    let den = if den == 0 { 100 } else { den };
    let dispose = match b[24] {
        1 => Dispose::Clear,
        2 => Dispose::Previous,
        _ => Dispose::Keep,
    };
    let blend = if b[25] == 1 { Blend::Over } else { Blend::Source };
    Ok(FrameDef { width, height, x, y, delay_ms: num * 1000 / den, dispose, blend, data: Vec::new() })
}

/// The colour space, by the PNG rules: `sRGB` wins, then `iCCP`, then
/// `cHRM` with `gAMA`, then `gAMA` alone. `None` means sRGB.
fn profile(srgb: bool, iccp: Option<&[u8]>, gama: Option<u32>, chrm: Option<[f64; 8]>) -> Option<Profile> {
    if srgb {
        return None;
    }
    if let Some(body) = iccp {
        // name, 0, compression method, zlib data
        let name_end = body.iter().take(80).position(|&b| b == 0)?;
        let data = body.get(name_end + 2..)?;
        let icc = crate::inflate::zlib(data, 4096, 16 << 20).ok()?;
        return Profile::from_icc(&icc);
    }
    let g = gama.filter(|&g| g > 0)?;
    // 45455 is 1 / 2.2: what sRGB files write, shown as sRGB like browsers do
    let srgb_like = g.abs_diff(45455) <= 500;
    let gamma = 100_000.0 / g as f64;
    match chrm {
        Some(c) => {
            let p = Profile::from_chromaticities([c[0], c[1]], [c[2], c[3]], [c[4], c[5]], [c[6], c[7]], gamma)?;
            Some(if srgb_like { p.with_srgb_curves() } else { p })
        }
        None if srgb_like => None,
        None => Some(Profile::from_gamma(gamma)),
    }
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

pub(crate) fn decode_with(d: &[u8], options: &DecodeOptions) -> Result<ImageBuf> {
    let p = parse(d)?;
    let conv = Converter::new(&p.h, p.palette, p.trns);
    let px = decode_image(&p.h, &join(d, &p.idat), &options.cancel, |row, out| conv.row(row, out))?;
    let img = crate::color::convert(ImageBuf::new(p.h.width, p.h.height, px)?, p.profile.as_ref(), options);
    crate::orient::apply_orientation(img, p.orientation)
}

/// Inflate, unfilter and convert one `h.width x h.height` image (the
/// default image or an APNG frame). `row` turns one unfiltered row into
/// output pixels.
fn decode_image<T: Copy + Default + Send>(h: &Header, zdata: &[u8], cancel: &CancelToken, row: impl Fn(&[u8], &mut [T]) + Sync) -> Result<Vec<T>> {
    let passes = passes(h);
    let need: usize = passes.iter().map(|q| q.5 as usize * (1 + h.row_bytes(q.4))).sum();
    let mut raw = crate::inflate::zlib(zdata, need, need)?;
    if raw.len() < need {
        return Err(corrupt(FORMAT, "image data ends too early"));
    }
    cancel.check()?;
    let n = util::check_size(h.width, h.height)?;
    let mut px = util::alloc::<T>(n, h.width, h.height)?;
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
                    row(&block[(y0 + i) * stride + 1..(y0 + i + 1) * stride], out);
                }
            });
        } else {
            tmp.resize(pw as usize, T::default());
            for py in 0..ph as usize {
                row(&block[py * stride + 1..(py + 1) * stride], &mut tmp);
                let y = (y0 + py as u32 * dy) as usize;
                let line = &mut px[y * h.width as usize..(y + 1) * h.width as usize];
                for (i, &v) in tmp.iter().enumerate() {
                    line[(x0 + i as u32 * dx) as usize] = v;
                }
            }
        }
        off += stride * ph as usize;
    }
    Ok(px)
}

/// The frames of an APNG, decoded one at a time.
struct Apng<'a> {
    source: Source<'a>,
    h: Header,
    conv: Converter,
    orientation: Orientation,
    loops: u32,
    frames: Vec<FrameDef>,
    next: usize,
    canvas: Canvas,
    transform: Option<Transform>,
    cancel: CancelToken,
}

impl AnimationDecoder for Apng<'_> {
    fn width(&self) -> u32 {
        self.orientation.oriented(self.h.width, self.h.height).0
    }
    fn height(&self) -> u32 {
        self.orientation.oriented(self.h.width, self.h.height).1
    }
    fn frame_count(&self) -> usize {
        self.frames.len()
    }
    fn loop_count(&self) -> u32 {
        self.loops
    }
    fn next_frame(&mut self) -> Result<Option<AnimFrame>> {
        let Some(f) = self.frames.get(self.next) else { return Ok(None) };
        self.cancel.check()?;
        let d = self.source.bytes();
        let fh = Header { width: f.width, height: f.height, ..self.h };
        let conv = &self.conv;
        let px = decode_image(&fh, &join(d, &f.data), &self.cancel, |row, out| conv.row(row, out))?;
        // the first frame replaces the canvas, and "previous" means "clear" there
        let (blend, dispose) = match self.next {
            0 => (Blend::Source, if f.dispose == Dispose::Previous { Dispose::Clear } else { f.dispose }),
            _ => (f.blend, f.dispose),
        };
        self.canvas.draw(f.x, f.y, f.width, f.height, &px, blend, dispose);
        self.next += 1;
        let mut img = self.canvas.image()?;
        if let Some(t) = &self.transform {
            t.apply(&mut img);
        }
        let image = crate::orient::apply_orientation(img, self.orientation)?;
        Ok(Some(AnimFrame { image, delay_ms: f.delay_ms }))
    }
    fn rewind(&mut self) -> Result<()> {
        self.next = 0;
        self.canvas.reset();
        Ok(())
    }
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
pub(crate) fn paeth(a: u8, b: u8, c: u8) -> u8 {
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

    /// A 16-bit row as straight-alpha RGBA16 (deep output).
    fn row16(&self, row: &[u8], out: &mut [[u16; 4]]) {
        let samples = row.as_chunks::<2>().0.iter().map(|s| u16::from_be_bytes(*s));
        let keyed = |v: [u16; 3]| if self.key == Some(v) { 0 } else { 65535 };
        let mut s = samples;
        for o in out.iter_mut() {
            let mut next = || s.next().unwrap_or(0);
            *o = match self.h.color {
                0 => {
                    let g = next();
                    [g, g, g, keyed([g, g, g])]
                }
                2 => {
                    let (r, g, b) = (next(), next(), next());
                    [r, g, b, keyed([r, g, b])]
                }
                4 => {
                    let (g, a) = (next(), next());
                    [g, g, g, a]
                }
                _ => [next(), next(), next(), next()],
            };
        }
    }
}
