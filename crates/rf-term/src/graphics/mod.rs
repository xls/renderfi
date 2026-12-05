//! Images in the terminal: the kitty graphics protocol, iTerm2 inline
//! images (OSC 1337) and sixel.
//!
//! This module knows nothing about the screen: it has the decoders of the
//! three protocols and the [`Graphics`] store (images and their
//! placements). The screen feeds the protocols and moves placements when
//! text scrolls (see `screen/images.rs`).
//!
//! Pixels are not decoded here. A new image comes out as a [`Payload`]
//! from [`Graphics::take_events`] (`Event::New`); the app decodes it where it likes (vterm
//! does it on renderfi's worker threads). Encoded payloads go through an
//! `rf_image::Registry` that has [`RawDecoder`] added, so PNG, JPEG and the
//! other rf-image formats, raw RGB/RGBA and zlib-compressed data all decode
//! the same way.

pub mod base64;
pub mod iterm;
pub mod kitty;
pub mod sixel;

use rf_image::{DecodeOptions, DecoderProvider, Error, ImageBuf, Registry, Source};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// Bytes of decoded pixels all images may use (both screens together);
/// the oldest images are dropped past it. The same as kitty's default.
pub const DEFAULT_BUDGET: usize = 320 * 1024 * 1024;
/// The largest width or height of one image.
pub const MAX_SIDE: u32 = 16_384;
/// The most bytes of one image's pixels (a 8K image fits).
pub const MAX_IMAGE_BYTES: usize = 160 * 1024 * 1024;
/// The most bytes of one transmitted payload (compressed or encoded).
pub const MAX_PAYLOAD: usize = 200 * 1024 * 1024;

/// The protocol that made a placement: erase rules differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Kitty,
    Iterm,
    Sixel,
}

/// One image of a screen.
#[derive(Clone, Debug)]
pub struct Image {
    /// Unique over the whole process: names the image for the app.
    pub uid: u64,
    /// Kitty image id (`i`), 0 when none.
    pub id: u32,
    /// Kitty image number (`I`), 0 when none.
    pub number: u32,
    pub width: u32,
    pub height: u32,
    /// Age, for dropping the oldest first.
    seq: u64,
}

impl Image {
    fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// An image shown at a cell. Rows count from the first row of the screen;
/// negative rows are in the scrollback.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// The image's [`Image::uid`].
    pub uid: u64,
    /// Kitty placement id (`p`), 0 when none.
    pub id: u32,
    pub protocol: Protocol,
    pub row: i64,
    pub col: usize,
    /// Cells covered.
    pub cols: usize,
    pub rows: usize,
    /// Rows hidden at the top and at the bottom (cut by a scroll region).
    pub cut_top: usize,
    pub cut_bottom: usize,
    /// Source rectangle in image pixels; width or height 0: to the edge.
    pub src: [u32; 4],
    /// Offset from the cell's corner, device pixels.
    pub offset: (u32, u32),
    /// Size on the screen, device pixels.
    pub size: (f32, f32),
    /// Kitty z-index: below 0 under the text, below [`Z_UNDER_BG`] under
    /// cell backgrounds too.
    pub z: i32,
}

/// Placements with a z-index below this go under cell backgrounds.
pub const Z_UNDER_BG: i32 = i32::MIN / 2;

impl Placement {
    /// True when the placement covers the cell rows `top..bottom` and columns `left..right` at least in part.
    pub fn touches(&self, top: i64, bottom: i64, left: usize, right: usize) -> bool {
        let (r0, r1) = self.visible_rows();
        r0 < bottom && r1 > top && self.col < right && self.col + self.cols > left
    }
    /// The rows it shows: `first..end`.
    pub fn visible_rows(&self) -> (i64, i64) {
        (self.row + self.cut_top as i64, self.row + self.rows as i64 - self.cut_bottom as i64)
    }
    /// True when it lies inside the cells `top..bottom` x `left..right`.
    pub fn inside(&self, top: i64, bottom: i64, left: usize, right: usize) -> bool {
        let (r0, r1) = self.visible_rows();
        r0 >= top && r1 <= bottom && self.col >= left && self.col + self.cols <= right
    }
}

/// Image data for the app to decode: give [`Payload::Encoded`] bytes to an
/// rf-image registry that has [`RawDecoder`].
#[derive(Debug)]
pub enum Payload {
    /// An image file (PNG, JPEG, ...) or a raw container (see [`RawDecoder`]).
    Encoded(Vec<u8>),
    /// Pixels ready to show (sixel).
    Pixels(ImageBuf),
}

impl Payload {
    /// Decode with the standard decoders and [`RawDecoder`] (on any thread).
    pub fn decode(self) -> Result<ImageBuf, Error> {
        match self {
            Payload::Pixels(p) => Ok(p),
            Payload::Encoded(b) => registry().decode(&Source::from_vec(b, None), &DecodeOptions::default()),
        }
    }
}

/// The standard rf-image decoders plus [`RawDecoder`].
pub fn registry() -> &'static Registry {
    static R: OnceLock<Registry> = OnceLock::new();
    R.get_or_init(|| {
        let mut r = Registry::standard();
        r.add_decoder_first(std::sync::Arc::new(RawDecoder));
        r
    })
}

/// What changed in a store, for the app.
#[derive(Debug)]
pub enum Event {
    /// A new image to decode and show under `uid`.
    New(u64, Payload),
    /// The image is gone: free its pixels.
    Removed(u64),
}

/// Images and placements of one screen (the primary and the alternate
/// screen have one each, like in kitty).
#[derive(Default)]
pub struct Graphics {
    images: Vec<Image>,
    placements: Vec<Placement>,
    /// Kitty virtual placements (`U=1`), shown by unicode placeholder cells.
    virtual_placements: Vec<VirtualPlacement>,
    events: Vec<Event>,
    seq: u64,
}

/// A kitty virtual placement (`a=p,U=1`): the image fitted into
/// `cols x rows` cells, shown where the text has placeholder cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualPlacement {
    pub uid: u64,
    /// Kitty placement id, 0 when none.
    pub id: u32,
    pub cols: u32,
    pub rows: u32,
}

fn next_uid() -> u64 {
    static UID: AtomicU64 = AtomicU64::new(1);
    UID.fetch_add(1, Ordering::Relaxed)
}

impl Graphics {
    pub fn images(&self) -> &[Image] {
        &self.images
    }
    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }
    pub fn virtual_placements(&self) -> &[VirtualPlacement] {
        &self.virtual_placements
    }
    /// The virtual placement of the image with kitty id `id` and placement
    /// id `pid` (0: any of the image's).
    pub fn virtual_placement(&self, id: u32, pid: u32) -> Option<VirtualPlacement> {
        let uid = self.by_id(id)?.uid;
        self.virtual_placements.iter().find(|v| v.uid == uid && (pid == 0 || v.id == pid || v.id == 0)).copied()
    }
    /// Remove the virtual placements of image `uid` (with id `pid`, or all
    /// when 0). True when one was removed.
    pub(crate) fn remove_virtual(&mut self, uid: u64, pid: u32) -> bool {
        let n = self.virtual_placements.len();
        self.virtual_placements.retain(|v| !(v.uid == uid && (pid == 0 || v.id == pid)));
        n != self.virtual_placements.len()
    }
    /// Add a virtual placement; one with the same image and id is replaced.
    pub fn place_virtual(&mut self, v: VirtualPlacement) {
        self.virtual_placements.retain(|q| !(q.uid == v.uid && q.id == v.id));
        self.virtual_placements.push(v);
    }
    /// Change placements with `f`; those it returns false for are removed.
    pub(crate) fn update_placements(&mut self, f: impl FnMut(&mut Placement) -> bool) {
        let n = self.placements.len();
        self.placements.retain_mut(f);
        if self.placements.len() != n {
            self.free_anonymous();
        }
    }

    pub(crate) fn clear_placements(&mut self) {
        self.update_placements(|_| false);
    }

    /// Free images without an id that have no placement left (sixel,
    /// iTerm2 and kitty images sent without `i` or `I`), as kitty does:
    /// nothing can show them again.
    fn free_anonymous(&mut self) {
        let gone: Vec<u64> = self.images.iter().filter(|i| i.id == 0 && !self.placements.iter().any(|p| p.uid == i.uid)).map(|i| i.uid).collect();
        for uid in gone {
            self.remove_image(uid);
        }
    }
    /// New and removed images since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    /// Bytes of pixels of all images.
    pub fn bytes(&self) -> usize {
        self.images.iter().map(Image::bytes).sum()
    }

    pub fn image(&self, uid: u64) -> Option<&Image> {
        self.images.iter().find(|i| i.uid == uid)
    }
    /// The image with kitty id `id`.
    pub fn by_id(&self, id: u32) -> Option<&Image> {
        self.images.iter().find(|i| i.id == id && id != 0)
    }
    /// The newest image with kitty number `n`.
    pub fn by_number(&self, n: u32) -> Option<&Image> {
        self.images.iter().filter(|i| i.number == n && n != 0).max_by_key(|i| i.seq)
    }

    /// Add an image (replacing one with the same kitty id: its placements
    /// then show the new image). Returns its uid.
    pub fn add(&mut self, id: u32, number: u32, width: u32, height: u32, payload: Payload) -> u64 {
        let uid = next_uid();
        self.seq += 1;
        let img = Image { uid, id, number, width, height, seq: self.seq };
        if let Some(old) = self.images.iter_mut().find(|i| i.id == id && id != 0) {
            let old_uid = old.uid;
            *old = img;
            for p in &mut self.placements {
                if p.uid == old_uid {
                    p.uid = uid;
                }
            }
            for p in &mut self.virtual_placements {
                if p.uid == old_uid {
                    p.uid = uid;
                }
            }
            self.events.push(Event::Removed(old_uid));
        } else {
            self.images.push(img);
        }
        self.events.push(Event::New(uid, payload));
        uid
    }

    /// Add a placement; a kitty placement with the same image and id is replaced.
    pub fn place(&mut self, p: Placement) {
        if p.id != 0 {
            self.placements.retain(|q| !(q.uid == p.uid && q.id == p.id));
        }
        self.placements.push(p);
    }

    /// Remove an image and its placements.
    pub fn remove_image(&mut self, uid: u64) {
        if let Some(i) = self.images.iter().position(|i| i.uid == uid) {
            self.images.remove(i);
            self.placements.retain(|p| p.uid != uid);
            self.virtual_placements.retain(|p| p.uid != uid);
            self.events.push(Event::Removed(uid));
        }
    }

    /// Remove placements for which `f` is true. `free`: also remove their
    /// images when no placement is left.
    pub fn remove_placements(&mut self, mut f: impl FnMut(&Placement, &Image) -> bool, free: bool) -> bool {
        let mut gone = Vec::new();
        let images = &self.images;
        self.placements.retain(|p| {
            let Some(img) = images.iter().find(|i| i.uid == p.uid) else { return false };
            let hit = f(p, img);
            if hit {
                gone.push(p.uid);
            }
            !hit
        });
        if free {
            gone.sort_unstable();
            gone.dedup();
            for uid in gone.iter().copied() {
                if !self.placements.iter().any(|p| p.uid == uid) {
                    self.remove_image(uid);
                }
            }
        }
        if !gone.is_empty() {
            self.free_anonymous();
        }
        !gone.is_empty()
    }

    /// Remove everything.
    pub fn clear(&mut self) {
        for img in std::mem::take(&mut self.images) {
            self.events.push(Event::Removed(img.uid));
        }
        self.placements.clear();
        self.virtual_placements.clear();
    }

    /// The image to drop first: the oldest one without placements, else the oldest one.
    fn oldest(&self) -> Option<&Image> {
        let unplaced = self.images.iter().filter(|i| !self.placements.iter().any(|p| p.uid == i.uid)).min_by_key(|i| i.seq);
        unplaced.or_else(|| self.images.iter().min_by_key(|i| i.seq))
    }
}

/// Drop the oldest images of two stores until both together fit `budget`
/// bytes. `keep` (the image just added) is dropped last.
pub fn enforce_budget(a: &mut Graphics, b: &mut Graphics, budget: usize, keep: u64) {
    let mut total = a.bytes() + b.bytes();
    while total > budget {
        let pick = |g: &Graphics| g.oldest().filter(|i| i.uid != keep).map(|i| (i.seq, i.uid, i.bytes()));
        // seq numbers of the two stores are not comparable in time; drop
        // from the store that holds more first
        let (store, (_, uid, bytes)) = match (pick(a), pick(b)) {
            (Some(x), Some(y)) => {
                if a.bytes() >= b.bytes() {
                    (0, x)
                } else {
                    (1, y)
                }
            }
            (Some(x), None) => (0, x),
            (None, Some(y)) => (1, y),
            (None, None) => break,
        };
        if store == 0 { a.remove_image(uid) } else { b.remove_image(uid) }
        total -= bytes;
    }
}

/// Size limits for one image: `Ok(bytes)`.
pub fn check_size(width: u32, height: u32) -> Result<usize, &'static str> {
    if width == 0 || height == 0 {
        return Err("EINVAL:zero size");
    }
    let bytes = width as usize * height as usize * 4;
    if width > MAX_SIDE || height > MAX_SIDE || bytes > MAX_IMAGE_BYTES {
        return Err("EFBIG:image too large");
    }
    Ok(bytes)
}

// ---- the raw container ---------------------------------------------------

/// Magic bytes of the raw container.
const RAW_MAGIC: &[u8; 8] = b"rfTERMr\x01";
/// Bytes before the data: magic, format, compression, 2 spare, width, height.
pub const RAW_HEADER: usize = 20;

/// Pixel layout of raw data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawFormat {
    /// 3 bytes per pixel, R G B.
    Rgb = 24,
    /// 4 bytes per pixel, R G B A (straight alpha).
    Rgba = 32,
    /// An image file (PNG, JPEG, ...), maybe compressed.
    File = 100,
}

/// Start a raw container: the header, to which the data is appended.
pub fn raw_header(format: RawFormat, zlib: bool, width: u32, height: u32, capacity: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(RAW_HEADER + capacity);
    v.extend_from_slice(RAW_MAGIC);
    v.extend_from_slice(&[format as u8, zlib as u8, 0, 0]);
    v.extend_from_slice(&width.to_le_bytes());
    v.extend_from_slice(&height.to_le_bytes());
    v
}

/// Decodes the raw container the terminal makes for kitty's `f=24`,
/// `f=32` and zlib-compressed (`o=z`) data. Add it to an rf-image registry
/// (`registry.add_decoder_first(Arc::new(RawDecoder))`).
pub struct RawDecoder;

impl DecoderProvider for RawDecoder {
    fn id(&self) -> &'static str {
        "rf-term-raw"
    }
    fn name(&self) -> &'static str {
        "terminal raw pixels"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(RAW_MAGIC)
    }
    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> rf_image::Result<ImageBuf> {
        let b = source.bytes();
        if b.len() < RAW_HEADER {
            return Err(Error::Corrupt("raw: short header".into()));
        }
        let (format, zlib) = (b[8], b[9] != 0);
        let width = u32::from_le_bytes(b[12..16].try_into().unwrap_or_default());
        let height = u32::from_le_bytes(b[16..20].try_into().unwrap_or_default());
        let data = &b[RAW_HEADER..];
        if format == RawFormat::File as u8 {
            if !zlib {
                return rf_image::decode(data);
            }
            let file = inflate(data, 64 << 20, MAX_PAYLOAD)?;
            options.cancel.check()?;
            return rf_image::decode(&file);
        }
        let bpp = match format {
            24 => 3,
            32 => 4,
            _ => return Err(Error::Unsupported(format!("raw: format {format}"))),
        };
        check_size(width, height).map_err(|_| Error::TooLarge { width, height })?;
        let n = ImageBuf::pixel_count(width, height)?;
        let want = n * bpp;
        let inflated;
        let data = if zlib {
            inflated = inflate(data, want, want)?;
            &inflated[..]
        } else {
            data
        };
        if data.len() < want {
            return Err(Error::Corrupt(format!("raw: {} bytes for {width} x {height} x {bpp}", data.len())));
        }
        options.cancel.check()?;
        ImageBuf::new(width, height, raw_to_argb(&data[..want], bpp))
    }
}

/// zlib data to bytes, at most `limit` of them (rf-image's inflate).
pub fn inflate(data: &[u8], size_hint: usize, limit: usize) -> rf_image::Result<Vec<u8>> {
    rf_image::inflate::zlib(data, size_hint, limit)
}

/// RGB or RGBA bytes to premultiplied 0xAARRGGBB.
pub fn raw_to_argb(data: &[u8], bpp: usize) -> Vec<u32> {
    if bpp == 3 {
        return data.as_chunks::<3>().0.iter().map(|p| 0xFF00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
    }
    data.as_chunks::<4>().0.iter()
        .map(|p| {
            let a = p[3] as u32;
            match a {
                255 => 0xFF00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32,
                0 => 0,
                _ => {
                    // exact rounding of c * a / 255
                    let m = |c: u8| {
                        let t = c as u32 * a + 128;
                        (t + (t >> 8)) >> 8
                    };
                    a << 24 | m(p[0]) << 16 | m(p[1]) << 8 | m(p[2])
                }
            }
        })
        .collect()
}

/// Width and height of an image file, read from its header (no decoding).
/// `name` helps formats without a signature (TGA).
pub fn probe(bytes: &[u8], name: Option<&str>) -> Option<(u32, u32)> {
    let path = name.map(std::path::PathBuf::from);
    let m = registry().probe(&Source::from_bytes(bytes, path)).ok()?;
    Some((m.width, m.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_container_decodes() {
        let mut v = raw_header(RawFormat::Rgba, false, 2, 1, 8);
        v.extend_from_slice(&[255, 0, 0, 255, 255, 255, 255, 128]);
        let img = Payload::Encoded(v).decode().unwrap();
        assert_eq!(img.pixels(), &[0xFFFF_0000, 0x8080_8080]);
        // too little data is an error, not a panic
        let mut v = raw_header(RawFormat::Rgb, false, 4, 4, 0);
        v.extend_from_slice(&[1, 2, 3]);
        assert!(Payload::Encoded(v).decode().is_err());
    }

    #[test]
    fn premultiply_is_exact() {
        for a in 0..=255u32 {
            for c in [0u32, 1, 77, 128, 254, 255] {
                let px = raw_to_argb(&[c as u8, 0, 0, a as u8], 4)[0];
                let want = if a == 0 { 0 } else { (c * a + 127) / 255 };
                assert_eq!((px >> 16) & 255, want, "c {c} a {a}");
            }
        }
    }
}
