//! GIF decoder, written for rf-image: GIF87a and GIF89a, LZW, global and
//! local palettes, interlaced frames, transparency, every disposal method
//! and the NETSCAPE2.0 loop count.
//!
//! Like browsers, the canvas starts transparent (the background colour is
//! not painted), "restore to background" clears to transparent, and broken
//! or cut-off image data keeps the pixels decoded so far.

use crate::anim::{AnimFrame, AnimationDecoder, Blend, Canvas, Dispose};
use crate::image::{ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{CancelToken, DecodeOptions, DecoderProvider, Source};
use crate::util::{self, corrupt, le16, opaque};

const FORMAT: &str = "gif";

/// Decodes GIF files, still and animated.
#[derive(Clone, Copy, Debug, Default)]
pub struct GifDecoder;

impl DecoderProvider for GifDecoder {
    fn id(&self) -> &'static str {
        FORMAT
    }
    fn name(&self) -> &'static str {
        "GIF image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["gif"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a")
    }
    fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        let g = scan(source.bytes())?;
        Ok(ImageMeta {
            width: g.width,
            height: g.height,
            format: FORMAT,
            has_alpha: g.frames.iter().any(|f| f.transparent.is_some()),
            orientation: Orientation::Normal,
        })
    }
    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf> {
        let mut dec = Gif::new(source.clone(), &options.cancel)?;
        dec.next_frame()?.map(|f| f.image).ok_or_else(|| corrupt(FORMAT, "no image"))
    }
    fn decode_animation<'a>(&self, source: &Source<'a>, options: &DecodeOptions) -> Result<Option<Box<dyn AnimationDecoder + 'a>>> {
        let dec = Gif::new(source.clone(), &options.cancel)?;
        Ok((dec.frames.len() > 1).then(|| Box::new(dec) as Box<dyn AnimationDecoder + 'a>))
    }
}

/// One image block of the file and its graphic control extension.
#[derive(Clone, Debug)]
struct FrameDef {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    interlaced: bool,
    /// Byte range of the local palette, if any.
    palette: Option<(usize, usize)>,
    min_code: u8,
    /// Byte offset of the first data sub-block.
    data: usize,
    delay_ms: u32,
    transparent: Option<u8>,
    dispose: Dispose,
}

/// What a pass over the blocks finds.
struct Scan {
    width: u32,
    height: u32,
    palette: Option<(usize, usize)>,
    frames: Vec<FrameDef>,
    /// As stored in NETSCAPE2.0 (0 = forever), or `None` without one.
    loops: Option<u16>,
}

/// Skip data sub-blocks from `pos`; returns the position after the 0 block.
fn skip_blocks(d: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        let n = *d.get(pos)? as usize;
        pos += 1 + n;
        if n == 0 {
            return Some(pos);
        }
    }
}

fn scan(d: &[u8]) -> Result<Scan> {
    if d.len() < 13 || !(d.starts_with(b"GIF87a") || d.starts_with(b"GIF89a")) {
        return Err(corrupt(FORMAT, "not a GIF file"));
    }
    let (mut width, mut height) = (le16(d, 6).unwrap_or(0) as u32, le16(d, 8).unwrap_or(0) as u32);
    let flags = d[10];
    let mut pos = 13;
    let palette_range = |pos: usize, flags: u8| (pos, pos + 3 * (2usize << (flags & 7)));
    let mut palette = None;
    if flags & 0x80 != 0 {
        let r = palette_range(pos, flags);
        palette = Some(r);
        pos = r.1;
    }
    let mut frames = Vec::new();
    let mut loops = None;
    let (mut delay_ms, mut transparent, mut dispose) = (0, None, Dispose::Keep);
    while let Some(&kind) = d.get(pos) {
        match kind {
            0x21 => {
                let label = d.get(pos + 1).copied().unwrap_or(0);
                let body = pos + 2;
                if label == 0xF9 && d.get(body) == Some(&4) && body + 5 <= d.len() {
                    let packed = d[body + 1];
                    delay_ms = le16(d, body + 2).unwrap_or(0) as u32 * 10;
                    transparent = (packed & 1 != 0).then_some(d[body + 4]);
                    dispose = match (packed >> 2) & 7 {
                        2 => Dispose::Clear,
                        3 => Dispose::Previous,
                        _ => Dispose::Keep,
                    };
                } else if label == 0xFF && d.get(body) == Some(&11) {
                    let id = d.get(body + 1..body + 12).unwrap_or(&[]);
                    let sub = body + 12;
                    if (id == b"NETSCAPE2.0" || id == b"ANIMEXTS1.0") && d.get(sub) == Some(&3) && d.get(sub + 1) == Some(&1) {
                        loops = le16(d, sub + 2);
                    }
                }
                let Some(next) = skip_blocks(d, body) else { break };
                pos = next;
            }
            0x2C => {
                let Some(desc) = d.get(pos + 1..pos + 10) else { break };
                let (x, y) = (le16(desc, 0).unwrap_or(0) as u32, le16(desc, 2).unwrap_or(0) as u32);
                let (w, h) = (le16(desc, 4).unwrap_or(0) as u32, le16(desc, 6).unwrap_or(0) as u32);
                let lflags = desc[8];
                pos += 10;
                let mut local = None;
                if lflags & 0x80 != 0 {
                    let r = palette_range(pos, lflags);
                    local = Some(r);
                    pos = r.1;
                }
                let Some(&min_code) = d.get(pos) else { break };
                if w > 0 && h > 0 {
                    frames.push(FrameDef {
                        x,
                        y,
                        width: w,
                        height: h,
                        interlaced: lflags & 0x40 != 0,
                        palette: local,
                        min_code,
                        data: pos + 1,
                        delay_ms,
                        transparent,
                        dispose,
                    });
                }
                (delay_ms, transparent, dispose) = (0, None, Dispose::Keep);
                // a cut-off last frame is kept: it shows what is there
                match skip_blocks(d, pos + 1) {
                    Some(next) => pos = next,
                    None => break,
                }
            }
            0x3B => break,
            _ => break,
        }
    }
    if frames.is_empty() {
        return Err(corrupt(FORMAT, "no image"));
    }
    // Some old files give a zero screen size: use the frames' extent.
    if width == 0 || height == 0 {
        width = frames.iter().map(|f| f.x.saturating_add(f.width)).max().unwrap_or(0).min(65535);
        height = frames.iter().map(|f| f.y.saturating_add(f.height)).max().unwrap_or(0).min(65535);
    }
    let n = util::check_size(width, height)?;
    // LZW cannot pack more than about 4096 pixels into 12 bits: a canvas
    // far larger than the file allows is a broken (or hostile) header.
    if n / 4096 > d.len() * 8 {
        return Err(corrupt(FORMAT, "too little data for the image size"));
    }
    Ok(Scan { width, height, palette, frames, loops })
}

/// The frames of a GIF, decoded one at a time.
struct Gif<'a> {
    source: Source<'a>,
    width: u32,
    height: u32,
    global: Option<(usize, usize)>,
    frames: Vec<FrameDef>,
    loops: Option<u16>,
    next: usize,
    canvas: Canvas,
    /// Scratch: palette indices of one frame, and its pixels.
    indices: Vec<u8>,
    pixels: Vec<u32>,
    cancel: CancelToken,
}

impl<'a> Gif<'a> {
    fn new(source: Source<'a>, cancel: &CancelToken) -> Result<Gif<'a>> {
        let s = scan(source.bytes())?;
        let canvas = Canvas::new(s.width, s.height)?;
        Ok(Gif {
            width: s.width,
            height: s.height,
            global: s.palette,
            frames: s.frames,
            loops: s.loops,
            next: 0,
            canvas,
            indices: Vec::new(),
            pixels: Vec::new(),
            cancel: cancel.clone(),
            source,
        })
    }
}

impl AnimationDecoder for Gif<'_> {
    fn width(&self) -> u32 {
        self.width
    }
    fn height(&self) -> u32 {
        self.height
    }
    fn frame_count(&self) -> usize {
        self.frames.len()
    }
    /// No NETSCAPE2.0 block: play once. A stored count of n repeats n
    /// times after the first play, as browsers do; 0 is forever.
    fn loop_count(&self) -> u32 {
        match self.loops {
            None => 1,
            Some(0) => 0,
            Some(n) => u32::from(n) + 1,
        }
    }
    fn next_frame(&mut self) -> Result<Option<AnimFrame>> {
        let Some(f) = self.frames.get(self.next).cloned() else { return Ok(None) };
        self.cancel.check()?;
        let d = self.source.bytes();
        // limit the frame to the canvas before allocating for it
        let (fw, fh) = (f.width.min(self.width.saturating_sub(f.x)), f.height.min(self.height.saturating_sub(f.y)));
        let n = f.width as usize * f.height as usize;
        if n / 4096 > d.len() * 8 {
            return Err(corrupt(FORMAT, "too little data for the frame size"));
        }
        self.indices.clear();
        self.indices.resize(n, f.transparent.unwrap_or(0));
        lzw(d, f.data, f.min_code, &mut self.indices)?;
        // palette to premultiplied pixels; the transparent index is 0
        let mut table = [0xFF00_0000u32; 256];
        let pal = f.palette.or(self.global).and_then(|(a, b)| d.get(a..b)).unwrap_or(&[]);
        for (t, c) in table.iter_mut().zip(pal.as_chunks::<3>().0) {
            *t = opaque(c[0], c[1], c[2]);
        }
        if let Some(t) = f.transparent {
            table[t as usize] = 0;
        }
        self.pixels.clear();
        self.pixels.resize(fw as usize * fh as usize, 0);
        let (w, h) = (f.width as usize, f.height as usize);
        for (out_y, row) in self.pixels.chunks_exact_mut(fw.max(1) as usize).enumerate() {
            let src_y = if f.interlaced { interlaced_row(out_y, h) } else { out_y };
            let src = &self.indices[src_y * w..src_y * w + fw as usize];
            for (o, &i) in row.iter_mut().zip(src) {
                *o = table[i as usize];
            }
        }
        self.canvas.draw(f.x, f.y, fw, fh, &self.pixels, Blend::Over, f.dispose);
        self.next += 1;
        Ok(Some(AnimFrame { image: self.canvas.image()?, delay_ms: f.delay_ms }))
    }
    fn rewind(&mut self) -> Result<()> {
        self.next = 0;
        self.canvas.reset();
        Ok(())
    }
}

/// The stored row that shows at row `y` of an interlaced frame `h` rows
/// high. Rows are stored in four passes: every 8th from 0, every 8th from
/// 4, every 4th from 2, every 2nd from 1.
fn interlaced_row(y: usize, h: usize) -> usize {
    let (p1, p2, p3) = (h.div_ceil(8), (h + 3) / 8, (h + 1) / 4);
    match y % 8 {
        0 => y / 8,
        4 => p1 + y / 8,
        2 | 6 => p1 + p2 + y / 4,
        _ => p1 + p2 + p3 + y / 2,
    }
}

/// Decode the LZW data in the sub-blocks at `pos` into `out` (palette
/// indices). Stops when `out` is full, at the end code, or where the data
/// ends or breaks: what was decoded stays.
fn lzw(d: &[u8], pos: usize, min_code: u8, out: &mut [u8]) -> Result<()> {
    if !(1..=11).contains(&min_code) {
        return Err(corrupt(FORMAT, "bad LZW code size"));
    }
    // join the sub-blocks
    let mut data = Vec::new();
    let mut p = pos;
    while let Some(&n) = d.get(p) {
        if n == 0 {
            break;
        }
        let end = (p + 1 + n as usize).min(d.len());
        data.extend_from_slice(&d[p + 1..end]);
        p = end;
    }
    let clear = 1u16 << min_code;
    let end = clear + 1;
    // each code: its prefix code, last byte, first byte and length
    let mut prefix = [0u16; 4096];
    let mut suffix = [0u8; 4096];
    let mut first = [0u8; 4096];
    let mut len = [0u16; 4096];
    for c in 0..clear {
        suffix[c as usize] = c as u8;
        first[c as usize] = c as u8;
        len[c as usize] = 1;
    }
    let (mut size, mut next, mut prev) = (min_code as u32 + 1, end + 1, None::<u16>);
    let (mut bits, mut nbits, mut at, mut o) = (0u64, 0u32, 0usize, 0usize);
    while o < out.len() {
        if nbits < size {
            // refill up to 7 bytes at once
            while nbits <= 56 && at < data.len() {
                bits |= (data[at] as u64) << nbits;
                at += 1;
                nbits += 8;
            }
            if nbits < size {
                break;
            }
        }
        let code = (bits & ((1 << size) - 1)) as u16;
        bits >>= size;
        nbits -= size;
        if code == clear {
            size = min_code as u32 + 1;
            next = end + 1;
            prev = None;
            continue;
        }
        if code == end {
            break;
        }
        let Some(pc) = prev else {
            if code >= clear {
                break; // the first code after a clear must be a literal
            }
            out[o] = code as u8;
            o += 1;
            prev = Some(code);
            continue;
        };
        // the string to write: `code`, or (KwKwK) the previous one plus its first byte
        let (src, extra) = if code < next {
            (code, None)
        } else if code == next {
            (pc, Some(first[pc as usize]))
        } else {
            break; // a code that does not exist yet: the data is broken
        };
        let n = len[src as usize] as usize;
        let total = n + extra.is_some() as usize;
        let room = out.len() - o;
        // write backwards from the end of the string
        let mut c = src;
        let mut i = n;
        if let Some(e) = extra
            && total <= room
        {
            out[o + n] = e;
        }
        while i > 0 {
            i -= 1;
            if i < room {
                out[o + i] = suffix[c as usize];
            }
            c = prefix[c as usize];
        }
        o += total.min(room);
        if next < 4096 {
            prefix[next as usize] = pc;
            suffix[next as usize] = first[src as usize];
            first[next as usize] = first[pc as usize];
            len[next as usize] = len[pc as usize] + 1;
            next += 1;
            if next == 1 << size && size < 12 {
                size += 1;
            }
        }
        prev = Some(code);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interlaced_rows_cover_every_row_once() {
        for h in 1..40 {
            let mut seen: Vec<usize> = (0..h).map(|y| interlaced_row(y, h)).collect();
            seen.sort_unstable();
            assert_eq!(seen, (0..h).collect::<Vec<_>>(), "h = {h}");
        }
        assert_eq!((0..10).map(|y| interlaced_row(y, 10)).collect::<Vec<_>>(), [0, 5, 3, 6, 2, 7, 4, 8, 1, 9]);
    }
}
