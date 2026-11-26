//! WebP decoder: the RIFF container (VP8, VP8L, VP8X, ALPH, ICCP, EXIF,
//! ANIM, ANMF), lossless VP8L, lossy VP8 key frames with alpha, and
//! animation.

mod lossless;
mod lossy;

use crate::anim::{AnimFrame, AnimationDecoder, Blend, Canvas, Dispose};
use crate::color::{Profile, Transform};
use crate::image::{Error, ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{CancelToken, DecodeOptions, DecoderProvider, Source};
use crate::util::{self, corrupt, le32};

pub(crate) const FORMAT: &str = "webp";

fn bad(msg: &str) -> Error {
    corrupt(FORMAT, msg)
}

/// Decodes WebP files.
#[derive(Clone, Copy, Debug, Default)]
pub struct WebpDecoder;

impl DecoderProvider for WebpDecoder {
    fn id(&self) -> &'static str {
        FORMAT
    }
    fn name(&self) -> &'static str {
        "WebP image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["webp"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.len() >= 12 && &header[..4] == b"RIFF" && &header[8..12] == b"WEBP"
    }
    fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        let f = parse(source.bytes())?;
        let (w, h, alpha) = if f.animated {
            (f.canvas.0, f.canvas.1, true)
        } else {
            let s = f.still.as_ref().ok_or_else(|| bad("no image data"))?;
            let (w, h, a) = s.info()?;
            (w, h, a || s.alpha.is_some())
        };
        let orientation = if f.animated { Orientation::Normal } else { f.orientation };
        let (width, height) = orientation.oriented(w, h);
        Ok(ImageMeta { width, height, format: FORMAT, has_alpha: alpha, orientation })
    }
    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf> {
        let data = source.bytes();
        let f = parse(data)?;
        if f.animated {
            let mut anim = Animation::new(source.clone(), f, options)?;
            return anim.next_frame()?.map(|fr| fr.image).ok_or_else(|| bad("no frames"));
        }
        let still = f.still.as_ref().ok_or_else(|| bad("no image data"))?;
        let (w, h, px) = still.decode(&options.cancel)?;
        if f.canvas != (0, 0) && f.canvas != (w, h) {
            return Err(bad("image size differs from the canvas size"));
        }
        let mut img = ImageBuf::new(w, h, px)?;
        if let Some(t) = color_transform(&f, options) {
            t.apply(&mut img);
        }
        crate::orient::apply_orientation(img, f.orientation)
    }
    fn decode_animation<'a>(&self, source: &Source<'a>, options: &DecodeOptions) -> Result<Option<Box<dyn AnimationDecoder + 'a>>> {
        let f = parse(source.bytes())?;
        if !f.animated {
            return Ok(None);
        }
        Ok(Some(Box::new(Animation::new(source.clone(), f, options)?)))
    }
}

/// The colour conversion for the file's ICC profile, if any.
fn color_transform(f: &File<'_>, options: &DecodeOptions) -> Option<Transform> {
    let profile = f.icc.and_then(Profile::from_icc);
    Transform::new(profile.as_ref(), options)
}

/// One image: a VP8 or VP8L bitstream, and the ALPH chunk for VP8.
#[derive(Clone, Copy)]
struct Image<'a> {
    lossless: bool,
    data: &'a [u8],
    alpha: Option<&'a [u8]>,
}

impl Image<'_> {
    /// Width, height and whether the bitstream itself has alpha.
    fn info(&self) -> Result<(u32, u32, bool)> {
        if self.lossless {
            lossless::header(self.data)
        } else {
            let (w, h) = lossy::header(self.data)?;
            Ok((w, h, false))
        }
    }

    /// Decode to premultiplied pixels.
    fn decode(&self, cancel: &CancelToken) -> Result<(u32, u32, Vec<u32>)> {
        if self.lossless {
            let (w, h, mut px) = lossless::decode(self.data, cancel)?;
            premultiply(&mut px, w as usize);
            return Ok((w, h, px));
        }
        let (w, h, mut px) = lossy::decode(self.data, cancel)?;
        if let Some(a) = self.alpha {
            // A broken alpha chunk leaves the image opaque, as libwebp does.
            if let Ok(alpha) = decode_alpha(a, w, h, cancel) {
                let wu = w as usize;
                util::parallel_rows(&mut px, wu, |y0, band| {
                    for (p, &a) in band.iter_mut().zip(&alpha[y0 * wu..]) {
                        let c = *p;
                        *p = util::premul((c >> 16) as u8, (c >> 8) as u8, c as u8, a);
                    }
                });
            }
        }
        Ok((w, h, px))
    }
}

/// Straight 0xAARRGGBB to premultiplied, in place.
fn premultiply(px: &mut [u32], w: usize) {
    if px.iter().all(|&p| p >> 24 == 255) {
        return;
    }
    util::parallel_rows(px, w, |_, band| {
        for p in band {
            let c = *p;
            *p = util::premul((c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8);
        }
    });
}

/// Decode an ALPH chunk to `w * h` alpha values.
fn decode_alpha(chunk: &[u8], w: u32, h: u32, cancel: &CancelToken) -> Result<Vec<u8>> {
    let (&head, body) = chunk.split_first().ok_or_else(|| bad("empty ALPH chunk"))?;
    let n = util::check_size(w, h)?;
    let mut a = match head & 3 {
        0 => body.get(..n).ok_or_else(|| bad("short ALPH chunk"))?.to_vec(),
        1 => lossless::decode_stream(body, w, h, cancel)?.iter().map(|&p| (p >> 8) as u8).collect(),
        _ => return Err(bad("bad alpha compression")),
    };
    let w = w as usize;
    let filter = (head >> 2) & 3;
    if filter == 0 {
        return Ok(a);
    }
    // The first row only has a left neighbour.
    for x in 1..w {
        a[x] = a[x].wrapping_add(a[x - 1]);
    }
    for y in 1..h as usize {
        let (done, rest) = a.split_at_mut(y * w);
        let up = &done[(y - 1) * w..];
        let row = &mut rest[..w];
        row[0] = row[0].wrapping_add(up[0]);
        match filter {
            1 => {
                for x in 1..w {
                    row[x] = row[x].wrapping_add(row[x - 1]);
                }
            }
            2 => {
                for (v, &u) in row.iter_mut().zip(up).skip(1) {
                    *v = v.wrapping_add(u);
                }
            }
            _ => {
                for x in 1..w {
                    let g = (i32::from(row[x - 1]) + i32::from(up[x]) - i32::from(up[x - 1])).clamp(0, 255) as u8;
                    row[x] = row[x].wrapping_add(g);
                }
            }
        }
    }
    Ok(a)
}

/// What the container holds.
struct File<'a> {
    /// The VP8X canvas size, (0, 0) for a simple file.
    canvas: (u32, u32),
    icc: Option<&'a [u8]>,
    orientation: Orientation,
    animated: bool,
    /// Loop count from ANIM (0 = forever).
    loops: u32,
    /// The payloads of the ANMF chunks.
    frames: Vec<&'a [u8]>,
    /// The image of a still file.
    still: Option<Image<'a>>,
}

/// The chunks of a RIFF body: (fourcc, payload).
fn chunks(mut d: &[u8]) -> impl Iterator<Item = Result<(&[u8], &[u8])>> {
    std::iter::from_fn(move || {
        if d.is_empty() {
            return None;
        }
        let r = (|| {
            let len = le32(d, 4).ok_or_else(|| bad("truncated chunk header"))? as usize;
            let body = d.get(8..8 + len).ok_or_else(|| bad("truncated chunk"));
            let item = (&d[..4], body?);
            // Chunks are padded to an even size.
            d = d.get(8 + len + (len & 1)..).unwrap_or(&[]);
            Ok(item)
        })();
        if r.is_err() {
            d = &[];
        }
        Some(r)
    })
}

/// Find the image chunks (ALPH, VP8, VP8L) in a list of chunks.
fn find_image<'a>(list: &[(&'a [u8], &'a [u8])]) -> Option<Image<'a>> {
    let mut alpha = None;
    for &(id, body) in list {
        match id {
            b"ALPH" => alpha = alpha.or(Some(body)),
            b"VP8 " => return Some(Image { lossless: false, data: body, alpha }),
            b"VP8L" => return Some(Image { lossless: true, data: body, alpha: None }),
            _ => {}
        }
    }
    None
}

fn parse(d: &[u8]) -> Result<File<'_>> {
    if d.len() < 12 || &d[..4] != b"RIFF" || &d[8..12] != b"WEBP" {
        return Err(bad("not a WebP file"));
    }
    // Data after the RIFF chunk is ignored; a shorter file is truncated.
    let riff_end = (le32(d, 4).unwrap_or(0) as usize).saturating_add(8);
    if riff_end < 12 || riff_end > d.len() {
        return Err(bad("bad RIFF size or truncated file"));
    }
    let list = chunks(&d[12..riff_end]).collect::<Result<Vec<_>>>()?;
    let mut f = File { canvas: (0, 0), icc: None, orientation: Orientation::Normal, animated: false, loops: 0, frames: Vec::new(), still: None };
    let Some(&(first, head)) = list.first() else { return Err(bad("no chunks")) };
    if first != b"VP8X" {
        f.still = find_image(&list[..1]);
        return if f.still.is_some() { Ok(f) } else { Err(bad("no image data")) };
    }
    if head.len() < 10 {
        return Err(bad("short VP8X chunk"));
    }
    let u24 = |p: usize| u32::from(head[p]) | u32::from(head[p + 1]) << 8 | u32::from(head[p + 2]) << 16;
    f.canvas = (u24(4) + 1, u24(7) + 1);
    util::check_size(f.canvas.0, f.canvas.1)?;
    f.animated = head[0] & 0x02 != 0;
    for &(id, body) in &list[1..] {
        match id {
            b"ICCP" => f.icc = f.icc.or(Some(body)),
            b"EXIF" => f.orientation = crate::exif::orientation_from_exif(body),
            b"ANIM" if body.len() >= 6 => f.loops = u32::from(util::le16(body, 4).unwrap_or(0)),
            b"ANMF" => f.frames.push(body),
            _ => {}
        }
    }
    if f.animated {
        if f.frames.is_empty() {
            return Err(bad("animation without frames"));
        }
    } else {
        f.still = find_image(&list[1..]);
        if f.still.is_none() {
            return Err(bad("no image data"));
        }
    }
    Ok(f)
}

/// The frames of an animated WebP, decoded one at a time and composited.
struct Animation<'a> {
    source: Source<'a>,
    /// Offsets of the ANMF payloads in the file, and their lengths.
    frames: Vec<(usize, usize)>,
    width: u32,
    height: u32,
    loops: u32,
    next: usize,
    canvas: Canvas,
    transform: Option<Transform>,
    cancel: CancelToken,
}

impl<'a> Animation<'a> {
    fn new(source: Source<'a>, f: File<'_>, options: &DecodeOptions) -> Result<Animation<'a>> {
        let base = source.bytes().as_ptr() as usize;
        let frames = f.frames.iter().map(|b| (b.as_ptr() as usize - base, b.len())).collect();
        let (width, height) = f.canvas;
        // The ANIM background colour is only a hint; like browsers, the
        // canvas starts (and is cleared to) transparent black.
        let canvas = Canvas::new(width, height)?;
        let transform = color_transform(&f, options);
        Ok(Animation { frames, width, height, loops: f.loops, next: 0, canvas, transform, cancel: options.cancel.clone(), source })
    }
}

impl AnimationDecoder for Animation<'_> {
    fn width(&self) -> u32 {
        self.width
    }
    fn height(&self) -> u32 {
        self.height
    }
    fn frame_count(&self) -> usize {
        self.frames.len()
    }
    fn loop_count(&self) -> u32 {
        self.loops
    }
    fn next_frame(&mut self) -> Result<Option<AnimFrame>> {
        let Some(&(off, len)) = self.frames.get(self.next) else { return Ok(None) };
        self.cancel.check()?;
        let body = &self.source.bytes()[off..off + len];
        if body.len() < 16 {
            return Err(bad("short ANMF chunk"));
        }
        let u24 = |p: usize| u32::from(body[p]) | u32::from(body[p + 1]) << 8 | u32::from(body[p + 2]) << 16;
        let (x, y) = (u24(0) * 2, u24(3) * 2);
        let (fw, fh) = (u24(6) + 1, u24(9) + 1);
        let delay_ms = u24(12);
        let flags = body[15];
        let list = chunks(&body[16..]).collect::<Result<Vec<_>>>()?;
        let image = find_image(&list).ok_or_else(|| bad("frame without image data"))?;
        let (w, h, px) = image.decode(&self.cancel)?;
        if (w, h) != (fw, fh) {
            return Err(bad("frame size differs from its bitstream"));
        }
        let blend = if flags & 0x02 != 0 { Blend::Source } else { Blend::Over };
        let dispose = if flags & 0x01 != 0 { Dispose::Clear } else { Dispose::Keep };
        self.canvas.draw(x, y, w, h, &px, blend, dispose);
        let mut image = self.canvas.image()?;
        if let Some(t) = &self.transform {
            t.apply(&mut image);
        }
        self.next += 1;
        Ok(Some(AnimFrame { image, delay_ms }))
    }
    fn rewind(&mut self) -> Result<()> {
        self.next = 0;
        self.canvas.reset();
        Ok(())
    }
}
