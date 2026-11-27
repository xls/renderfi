//! Baseline TIFF decoder, written from the TIFF 6.0 specification.
//!
//! Reads the first image of the file: little and big endian; no
//! compression, LZW (new and old style), PackBits and Deflate; strips and
//! tiles; 1, 2, 4, 8 and 16-bit integer samples and 16 or 32-bit floats;
//! gray (WhiteIsZero and BlackIsZero), RGB, palette and CMYK; extra
//! samples as associated or unassociated alpha; chunky and planar data;
//! the horizontal and floating point predictors; the orientation tag and
//! ICC profiles. Float samples are taken as linear light.
//!
//! Decoding has two steps: the strips or tiles are decompressed into one
//! raw raster (bands of rows on several threads), then the raster is
//! converted to pixels (also on several threads).

use crate::color::{Profile, Transform};
use crate::deep::{DeepFormat, DeepImage};
use crate::exif::Tiff;
use crate::image::{Error, ImageBuf, ImageMeta, Orientation, Result};
use crate::provider::{CancelToken, DecodeOptions, DecoderProvider, Source};
use crate::util::{self, check_size, corrupt, unsupported};

const FORMAT: &str = "tiff";

/// Decodes TIFF files.
#[derive(Clone, Copy, Debug, Default)]
pub struct TiffDecoder;

impl DecoderProvider for TiffDecoder {
    fn id(&self) -> &'static str {
        FORMAT
    }

    fn name(&self) -> &'static str {
        "TIFF image"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["tif", "tiff"]
    }

    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"II*\0") || header.starts_with(b"MM\0*")
    }

    fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        let ifd = Ifd::parse(source.bytes())?;
        let (width, height) = ifd.orientation.oriented(ifd.width, ifd.height);
        Ok(ImageMeta { width, height, format: FORMAT, has_alpha: ifd.alpha != Alpha::None, orientation: ifd.orientation })
    }

    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf> {
        options.cancel.check()?;
        let d = source.bytes();
        let ifd = Ifd::parse(d)?;
        let t0 = std::time::Instant::now();
        let raster = ifd.read_raster(d, &options.cancel)?;
        let t1 = t0.elapsed();
        let mut img = if ifd.float {
            crate::deep::linear_to_image(ifd.width, ifd.height, &ifd.to_linear(&raster)?, options.tone_map)?
        } else {
            ifd.to_rgba8(&raster)?
        };
        eprintln!("TMP raster {t1:?} convert {:?}", t0.elapsed() - t1);
        if let Some(t) = ifd.transform(options) {
            t.apply(&mut img);
        }
        crate::orient::apply_orientation(img, ifd.orientation)
    }

    fn decode_deep(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<Option<DeepImage>> {
        options.cancel.check()?;
        let d = source.bytes();
        let ifd = Ifd::parse(d)?;
        if ifd.bits <= 8 && !ifd.float {
            return Ok(None);
        }
        let raster = ifd.read_raster(d, &options.cancel)?;
        let mut img = if ifd.float {
            DeepImage::from_linear(ifd.width, ifd.height, &ifd.to_linear(&raster)?)?
        } else {
            ifd.to_rgba16(&raster)?
        };
        if let Some(t) = ifd.transform(options) {
            t.apply_deep(&mut img);
        }
        crate::orient::orient_deep(img, ifd.orientation).map(Some)
    }
}

mod tag {
    pub const WIDTH: u16 = 256;
    pub const HEIGHT: u16 = 257;
    pub const BITS: u16 = 258;
    pub const COMPRESSION: u16 = 259;
    pub const PHOTOMETRIC: u16 = 262;
    pub const FILL_ORDER: u16 = 266;
    pub const STRIP_OFFSETS: u16 = 273;
    pub const ORIENTATION: u16 = 274;
    pub const SAMPLES: u16 = 277;
    pub const ROWS_PER_STRIP: u16 = 278;
    pub const STRIP_COUNTS: u16 = 279;
    pub const PLANAR: u16 = 284;
    pub const PREDICTOR: u16 = 317;
    pub const COLOR_MAP: u16 = 320;
    pub const TILE_WIDTH: u16 = 322;
    pub const TILE_HEIGHT: u16 = 323;
    pub const TILE_OFFSETS: u16 = 324;
    pub const TILE_COUNTS: u16 = 325;
    pub const EXTRA_SAMPLES: u16 = 338;
    pub const SAMPLE_FORMAT: u16 = 339;
    pub const ICC: u16 = 34675;
}

const NONE: u32 = 1;
const LZW: u32 = 5;
const DEFLATE: u32 = 8;
const DEFLATE_OLD: u32 = 32946;
const PACKBITS: u32 = 32773;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alpha {
    None,
    Straight,
    Associated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Color {
    WhiteIsZero,
    BlackIsZero,
    Rgb,
    Palette,
    Cmyk,
}

/// The facts of the first image directory needed to decode it.
struct Ifd<'a> {
    width: u32,
    height: u32,
    /// Bits per sample (the same for all samples).
    bits: u32,
    /// Samples per pixel.
    samples: usize,
    float: bool,
    color: Color,
    /// Colour samples before the extra samples.
    color_samples: usize,
    alpha: Alpha,
    compression: u32,
    predictor: u32,
    planar: bool,
    fill_reversed: bool,
    le: bool,
    /// Strip or tile size in pixels.
    chunk_w: usize,
    chunk_h: usize,
    tiled: bool,
    offsets: Vec<u32>,
    counts: Vec<u32>,
    palette: Vec<[u16; 3]>,
    orientation: Orientation,
    icc: Option<&'a [u8]>,
}

impl<'a> Ifd<'a> {
    fn parse(d: &'a [u8]) -> Result<Ifd<'a>> {
        if d.starts_with(b"II+\0") || d.starts_with(b"MM\0+") {
            return Err(unsupported(FORMAT, "BigTIFF"));
        }
        let t = Tiff::new(d).filter(|t| t.u16(2) == Some(42)).ok_or_else(|| corrupt(FORMAT, "missing TIFF header"))?;
        let first = t.first_ifd().ok_or_else(|| corrupt(FORMAT, "bad IFD offset"))?;
        let (entries, _) = t.ifd(first).ok_or_else(|| corrupt(FORMAT, "bad IFD"))?;
        let find = |tag: u16| entries.iter().find(|e| e.tag == tag);
        let get = |tag: u16| t.get(&entries, tag);
        let array = |tag: u16| -> Result<Vec<u32>> {
            let e = find(tag).ok_or_else(|| corrupt(FORMAT, format!("missing tag {tag}")))?;
            t.values(e).ok_or_else(|| corrupt(FORMAT, format!("bad tag {tag}")))
        };

        let width = get(tag::WIDTH).unwrap_or(0);
        let height = get(tag::HEIGHT).unwrap_or(0);
        check_size(width, height)?;
        let samples = get(tag::SAMPLES).unwrap_or(1) as usize;
        if samples == 0 || samples > 16 {
            return Err(corrupt(FORMAT, format!("{samples} samples per pixel")));
        }
        let bits = match find(tag::BITS) {
            Some(_) => {
                let all = array(tag::BITS)?;
                let b = all.first().copied().unwrap_or(1);
                if all.iter().any(|&x| x != b) {
                    return Err(unsupported(FORMAT, "samples with different bit depths"));
                }
                b
            }
            None => 1,
        };
        let float = match get(tag::SAMPLE_FORMAT).unwrap_or(1) {
            1 => false,
            3 => true,
            f => return Err(unsupported(FORMAT, format!("sample format {f}"))),
        };
        let ok_bits = if float { matches!(bits, 16 | 32) } else { matches!(bits, 1 | 2 | 4 | 8 | 16) };
        if !ok_bits {
            return Err(unsupported(FORMAT, format!("{bits}-bit {} samples", if float { "float" } else { "integer" })));
        }
        let photometric = get(tag::PHOTOMETRIC).unwrap_or(if samples >= 3 { 2 } else { 1 });
        let (color, color_samples) = match photometric {
            0 => (Color::WhiteIsZero, 1),
            1 => (Color::BlackIsZero, 1),
            2 => (Color::Rgb, 3),
            3 => (Color::Palette, 1),
            5 => (Color::Cmyk, 4),
            p => return Err(unsupported(FORMAT, format!("photometric interpretation {p}"))),
        };
        if samples < color_samples {
            return Err(corrupt(FORMAT, "too few samples for the colour space"));
        }
        if float && matches!(color, Color::Palette | Color::Cmyk) {
            return Err(unsupported(FORMAT, "float palette or CMYK"));
        }
        let alpha = if samples > color_samples {
            match get(tag::EXTRA_SAMPLES) {
                Some(1) => Alpha::Associated,
                _ => Alpha::Straight,
            }
        } else {
            Alpha::None
        };
        let compression = get(tag::COMPRESSION).unwrap_or(NONE);
        if !matches!(compression, NONE | LZW | DEFLATE | DEFLATE_OLD | PACKBITS) {
            return Err(unsupported(FORMAT, format!("compression {compression}")));
        }
        let predictor = get(tag::PREDICTOR).unwrap_or(1);
        match predictor {
            1 => {}
            2 if bits >= 8 => {}
            3 if float => {}
            p => return Err(unsupported(FORMAT, format!("predictor {p} with {bits}-bit samples"))),
        }
        let planar = match get(tag::PLANAR).unwrap_or(1) {
            1 => false,
            2 => samples > 1,
            p => return Err(corrupt(FORMAT, format!("planar configuration {p}"))),
        };

        let tiled = find(tag::TILE_WIDTH).is_some();
        let (chunk_w, chunk_h, offsets, counts) = if tiled {
            let tw = get(tag::TILE_WIDTH).unwrap_or(0) as usize;
            let th = get(tag::TILE_HEIGHT).unwrap_or(0) as usize;
            if tw == 0 || th == 0 || tw > 1 << 16 || th > 1 << 16 {
                return Err(corrupt(FORMAT, "bad tile size"));
            }
            // a tile much larger than the image is not a real file: it is
            // a way to ask for a huge buffer with a few bytes
            if (tw * th) as u64 > (4 * width as u64 * height as u64).max(1 << 20) {
                return Err(corrupt(FORMAT, "the tile size does not fit the image size"));
            }
            (tw, th, array(tag::TILE_OFFSETS)?, array(tag::TILE_COUNTS)?)
        } else {
            let rows = get(tag::ROWS_PER_STRIP).unwrap_or(u32::MAX).min(height);
            if rows == 0 {
                return Err(corrupt(FORMAT, "zero rows per strip"));
            }
            (width as usize, rows as usize, array(tag::STRIP_OFFSETS)?, array(tag::STRIP_COUNTS)?)
        };

        let palette = if color == Color::Palette {
            let map = array(tag::COLOR_MAP)?;
            let n = 1usize << bits;
            if map.len() < 3 * n {
                return Err(corrupt(FORMAT, "short colour map"));
            }
            (0..n).map(|i| [map[i] as u16, map[n + i] as u16, map[2 * n + i] as u16]).collect()
        } else {
            Vec::new()
        };

        let ifd = Ifd {
            width,
            height,
            bits,
            samples,
            float,
            color,
            color_samples,
            alpha,
            compression,
            predictor,
            planar,
            fill_reversed: get(tag::FILL_ORDER) == Some(2),
            le: t.little_endian(),
            chunk_w,
            chunk_h,
            tiled,
            offsets,
            counts,
            palette,
            orientation: get(tag::ORIENTATION).map(|v| Orientation::from_exif(v as u16)).unwrap_or_default(),
            icc: find(tag::ICC).and_then(|e| t.bytes(e)),
        };
        let need = ifd.chunks_across() * ifd.chunks_down() * ifd.planes();
        if ifd.offsets.len() < need || ifd.counts.len() < need {
            return Err(corrupt(FORMAT, "too few strip or tile offsets"));
        }
        if tiled && !(chunk_w * bits as usize * ifd.chunk_samples()).is_multiple_of(8) {
            return Err(unsupported(FORMAT, "tile rows that do not end on a byte"));
        }
        Ok(ifd)
    }

    fn planes(&self) -> usize {
        if self.planar { self.samples } else { 1 }
    }

    /// Samples per pixel in one strip or tile.
    fn chunk_samples(&self) -> usize {
        if self.planar { 1 } else { self.samples }
    }

    fn chunks_across(&self) -> usize {
        (self.width as usize).div_ceil(self.chunk_w)
    }

    fn chunks_down(&self) -> usize {
        (self.height as usize).div_ceil(self.chunk_h)
    }

    /// Bytes in one row of `pixels` pixels of a plane.
    fn row_bytes(&self, pixels: usize) -> usize {
        (pixels * self.bits as usize * self.chunk_samples()).div_ceil(8)
    }

    fn transform(&self, options: &DecodeOptions) -> Option<Transform> {
        let profile = self.icc.and_then(Profile::from_icc);
        Transform::new(profile.as_ref(), options)
    }

    /// Decompress every strip or tile into one raster: each plane is
    /// `height` rows of `row_bytes(width)` bytes.
    fn read_raster(&self, d: &[u8], cancel: &CancelToken) -> Result<Vec<u8>> {
        let (w, h) = (self.width, self.height);
        let too_large = || Error::TooLarge { width: w, height: h };
        let row = self.row_bytes(w as usize);
        let plane = row.checked_mul(h as usize).ok_or_else(too_large)?;
        let total = plane.checked_mul(self.planes()).ok_or_else(too_large)?;
        // The data must be able to expand to the raster before it is
        // allocated. LZW makes at most about 3641 bytes per input byte.
        let ratio: u64 = match self.compression {
            NONE => 1,
            PACKBITS => 64,
            LZW => 3641,
            _ => 1032,
        };
        let need = self.chunks_across() * self.chunks_down() * self.planes();
        let input: u64 = self.counts[..need].iter().map(|&c| u64::from(c)).sum::<u64>().min(d.len() as u64);
        if (total as u64) > input.saturating_mul(ratio) {
            return Err(corrupt(FORMAT, "image data too short for the image size"));
        }
        let mut raster = util::alloc::<u8>(total, w, h)?;

        // One job per band of rows: a strip, or a row of tiles.
        let across = self.chunks_across();
        let mut jobs: Vec<(usize, &mut [u8])> = Vec::new();
        for (p, plane) in raster.chunks_mut(plane).enumerate() {
            for (r, band) in plane.chunks_mut(row * self.chunk_h).enumerate() {
                jobs.push(((p * self.chunks_down() + r) * across, band));
            }
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16).min(total >> 18).min(jobs.len()).max(1);
        let per = jobs.len().div_ceil(threads);
        let run = |group: &mut [(usize, &mut [u8])]| -> Result<()> {
            let mut scratch = Scratch::default();
            for (first, band) in group.iter_mut() {
                cancel.check()?;
                self.read_band(d, *first, band, &mut scratch)?;
            }
            Ok(())
        };
        let run = &run;
        if threads == 1 {
            run(&mut jobs)?;
        } else {
            std::thread::scope(|s| {
                let handles: Vec<_> = jobs.chunks_mut(per).map(|g| s.spawn(move || run(g))).collect();
                handles.into_iter().try_for_each(|h| h.join().unwrap_or_else(|_| Err(corrupt(FORMAT, "decoder thread failed"))))
            })?;
        }
        Ok(raster)
    }

    /// Decode the strip, or the row of tiles, that fills `band`.
    fn read_band(&self, d: &[u8], first: usize, band: &mut [u8], scratch: &mut Scratch) -> Result<()> {
        let row = self.row_bytes(self.width as usize);
        let rows = band.len() / row;
        if !self.tiled {
            self.read_chunk(d, first, band, scratch)?;
            return self.unpredict(band, row);
        }
        let tile_row = self.row_bytes(self.chunk_w);
        let mut tile = std::mem::take(&mut scratch.tile);
        tile.resize(tile_row * self.chunk_h, 0);
        let result = (|| {
            for c in 0..self.chunks_across() {
                self.read_chunk(d, first + c, &mut tile, scratch)?;
                self.unpredict(&mut tile, tile_row)?;
                let x = c * tile_row;
                let n = tile_row.min(row - x);
                for y in 0..rows {
                    band[y * row + x..y * row + x + n].copy_from_slice(&tile[y * tile_row..y * tile_row + n]);
                }
            }
            Ok(())
        })();
        scratch.tile = tile;
        result
    }

    /// Decompress strip or tile `i` to exactly fill `dst`.
    fn read_chunk(&self, d: &[u8], i: usize, dst: &mut [u8], scratch: &mut Scratch) -> Result<()> {
        let (off, len) = (self.offsets[i] as usize, self.counts[i] as usize);
        let src = off.checked_add(len).and_then(|end| d.get(off..end)).ok_or_else(|| corrupt(FORMAT, "strip or tile outside the file"))?;
        let reversed: Vec<u8>;
        let src = if self.fill_reversed {
            reversed = src.iter().map(|b| b.reverse_bits()).collect();
            &reversed[..]
        } else {
            src
        };
        let short = || corrupt(FORMAT, "short strip or tile data");
        match self.compression {
            NONE => dst.copy_from_slice(src.get(..dst.len()).ok_or_else(short)?),
            PACKBITS => {
                if util::packbits_into(src, dst) != dst.len() {
                    return Err(short());
                }
            }
            LZW => lzw(src, dst, &mut scratch.lzw)?,
            _ => {
                let out = crate::inflate::zlib(src, dst.len(), dst.len())?;
                dst.copy_from_slice(out.get(..dst.len()).ok_or_else(short)?);
            }
        }
        Ok(())
    }

    /// Undo the predictor on decompressed rows of `row` bytes.
    fn unpredict(&self, data: &mut [u8], row: usize) -> Result<()> {
        let stride = self.chunk_samples();
        match (self.predictor, self.bits) {
            (2, 8) => undiff::<1>(data, row, stride, self.le),
            (2, 16) => undiff::<2>(data, row, stride, self.le),
            (2, 32) => undiff::<4>(data, row, stride, self.le),
            (3, bits) => {
                // Bytes are differenced across the row, and stored as byte
                // planes: all most significant bytes first.
                let size = bits as usize / 8;
                let mut tmp = vec![0u8; row];
                for r in data.chunks_exact_mut(row) {
                    for i in stride..r.len() {
                        r[i] = r[i].wrapping_add(r[i - stride]);
                    }
                    tmp.copy_from_slice(r);
                    let n = row / size;
                    for (k, v) in r.chunks_exact_mut(size).enumerate() {
                        for (j, b) in v.iter_mut().enumerate() {
                            let plane = if self.le { size - 1 - j } else { j };
                            *b = tmp[plane * n + k];
                        }
                    }
                }
            }
            (1, _) => {}
            (p, b) => return Err(unsupported(FORMAT, format!("predictor {p} with {b}-bit samples"))),
        }
        Ok(())
    }

    /// Row `y` of every plane as samples scaled to 0..65535, interleaved
    /// (`samples` values per pixel).
    fn unpack_row(&self, raster: &[u8], y: usize, out: &mut [u16]) {
        let w = self.width as usize;
        let row = self.row_bytes(w);
        let plane = row * self.height as usize;
        let (planes, n) = (self.planes(), w * self.chunk_samples());
        for p in 0..planes {
            let src = &raster[p * plane + y * row..p * plane + (y + 1) * row];
            let dst = out[p..].iter_mut().step_by(planes).take(n);
            match self.bits {
                8 => dst.zip(src).for_each(|(o, &b)| *o = u16::from(b) * 257),
                16 => {
                    let rd = if self.le { u16::from_le_bytes } else { u16::from_be_bytes };
                    dst.zip(src.as_chunks::<2>().0).for_each(|(o, &b)| *o = rd(b));
                }
                bits => {
                    let max = (1u32 << bits) - 1;
                    let scale = 65535 / max;
                    let per_byte = 8 / bits as usize;
                    for (i, o) in dst.enumerate() {
                        let shift = 8 - bits as usize * (i % per_byte + 1);
                        *o = ((u32::from(src[i / per_byte]) >> shift & max) * scale) as u16;
                    }
                }
            }
        }
    }

    /// Row `y` as RGBA16, alpha as stored (associated or straight).
    fn rgba16_row(&self, raster: &[u8], y: usize, s: &mut [u16], out: &mut [[u16; 4]]) {
        self.unpack_row(raster, y, s);
        let k = self.samples;
        let alpha = |p: &[u16]| if self.alpha == Alpha::None { 65535 } else { p[self.color_samples] };
        let px = s.chunks_exact(k).zip(out.iter_mut());
        match self.color {
            Color::BlackIsZero => px.for_each(|(p, o)| *o = [p[0], p[0], p[0], alpha(p)]),
            Color::WhiteIsZero => px.for_each(|(p, o)| {
                let v = 65535 - p[0];
                *o = [v, v, v, alpha(p)];
            }),
            Color::Rgb => px.for_each(|(p, o)| *o = [p[0], p[1], p[2], alpha(p)]),
            Color::Palette => {
                let scale = 65535 / ((1u32 << self.bits) - 1);
                px.for_each(|(p, o)| {
                    let [r, g, b] = self.palette[(u32::from(p[0]) / scale) as usize];
                    *o = [r, g, b, alpha(p)];
                });
            }
            Color::Cmyk => px.for_each(|(p, o)| {
                let k = 65535 - u32::from(p[3]);
                let f = |c: u16| (((65535 - u32::from(c)) * k + 32767) / 65535) as u16;
                *o = [f(p[0]), f(p[1]), f(p[2]), alpha(p)];
            }),
        }
    }

    /// Integer samples to 8-bit premultiplied pixels.
    fn to_rgba8(&self, raster: &[u8]) -> Result<ImageBuf> {
        let (w, h) = (self.width, self.height);
        let mut px = util::alloc::<u32>(check_size(w, h)?, w, h)?;
        let c = |v: u16| ((u32::from(v) * 255 + 32767) / 65535) as u8;
        let associated = self.alpha == Alpha::Associated;
        util::parallel_rows(&mut px, w as usize, |y0, band| {
            let mut s = vec![0u16; w as usize * self.samples];
            let mut row = vec![[0u16; 4]; w as usize];
            for (dy, out) in band.chunks_mut(w as usize).enumerate() {
                self.rgba16_row(raster, y0 + dy, &mut s, &mut row);
                for (o, p) in out.iter_mut().zip(&row) {
                    let [r, g, b, a] = p.map(c);
                    *o = if associated {
                        u32::from(a) << 24 | u32::from(r.min(a)) << 16 | u32::from(g.min(a)) << 8 | u32::from(b.min(a))
                    } else {
                        util::premul(r, g, b, a)
                    };
                }
            }
        });
        ImageBuf::new(w, h, px)
    }

    /// Integer samples to a straight-alpha 16-bit image.
    fn to_rgba16(&self, raster: &[u8]) -> Result<DeepImage> {
        let (w, h) = (self.width, self.height);
        let mut out = util::alloc::<u16>(check_size(w, h)? * 4, w, h)?;
        let associated = self.alpha == Alpha::Associated;
        util::parallel_rows(&mut out, w as usize * 4, |y0, band| {
            let mut s = vec![0u16; w as usize * self.samples];
            let mut row = vec![[0u16; 4]; w as usize];
            for (dy, o) in band.chunks_mut(w as usize * 4).enumerate() {
                self.rgba16_row(raster, y0 + dy, &mut s, &mut row);
                for (o, p) in o.as_chunks_mut::<4>().0.iter_mut().zip(&row) {
                    *o = if associated { unpremul16(*p) } else { *p };
                }
            }
        });
        DeepImage::new(w, h, DeepFormat::Rgba16, out)
    }

    /// Float samples to linear RGBA f32 (4 per pixel), straight alpha.
    fn to_linear(&self, raster: &[u8]) -> Result<Vec<f32>> {
        let (w, h) = (self.width, self.height);
        let mut out = util::alloc::<f32>(check_size(w, h)? * 4, w, h)?;
        let (wu, k) = (w as usize, self.samples);
        let row = self.row_bytes(wu);
        let plane = row * h as usize;
        let planes = self.planes();
        util::parallel_rows(&mut out, wu * 4, |y0, band| {
            let mut s = vec![0f32; wu * k];
            for (dy, o) in band.chunks_mut(wu * 4).enumerate() {
                let y = y0 + dy;
                for p in 0..planes {
                    let src = &raster[p * plane + y * row..p * plane + (y + 1) * row];
                    let dst = s[p..].iter_mut().step_by(planes);
                    if self.bits == 32 {
                        let rd = if self.le { f32::from_le_bytes } else { f32::from_be_bytes };
                        dst.zip(src.as_chunks::<4>().0).for_each(|(o, &b)| *o = rd(b));
                    } else {
                        let rd = if self.le { u16::from_le_bytes } else { u16::from_be_bytes };
                        dst.zip(src.as_chunks::<2>().0).for_each(|(o, &b)| *o = crate::deep::f16_to_f32(rd(b)));
                    }
                }
                for (o, p) in o.as_chunks_mut::<4>().0.iter_mut().zip(s.chunks_exact(k)) {
                    let a = if self.alpha == Alpha::None { 1.0 } else { p[self.color_samples] };
                    let [r, g, b] = match self.color {
                        Color::Rgb => [p[0], p[1], p[2]],
                        Color::WhiteIsZero => [1.0 - p[0]; 3],
                        _ => [p[0]; 3],
                    };
                    *o = if self.alpha == Alpha::Associated && a > 0.0 { [r / a, g / a, b / a, a] } else { [r, g, b, a] };
                }
            }
        });
        Ok(out)
    }
}

/// Undo horizontal differencing on rows of `row` bytes holding `N`-byte
/// integer samples, `stride` samples per pixel.
fn undiff<const N: usize>(data: &mut [u8], row: usize, stride: usize, le: bool) {
    let get = |b: [u8; N]| (0..N).fold(0u32, |v, i| v << 8 | u32::from(b[if le { N - 1 - i } else { i }]));
    let put = |v: u32| -> [u8; N] { std::array::from_fn(|i| (v >> (8 * if le { i } else { N - 1 - i })) as u8) };
    for r in data.chunks_exact_mut(row) {
        let s = r.as_chunks_mut::<N>().0;
        for i in stride..s.len() {
            s[i] = put(get(s[i]).wrapping_add(get(s[i - stride])));
        }
    }
}

/// Premultiplied RGBA16 to straight alpha.
fn unpremul16([r, g, b, a]: [u16; 4]) -> [u16; 4] {
    if a == 0 {
        return [0; 4];
    }
    let a32 = u32::from(a);
    let f = |c: u16| ((u32::from(c.min(a)) * 65535 + a32 / 2) / a32) as u16;
    [f(r), f(g), f(b), a]
}

/// Per-thread buffers reused between strips and tiles.
#[derive(Default)]
struct Scratch {
    tile: Vec<u8>,
    lzw: Vec<(u32, u32)>,
}

/// Decode TIFF LZW data to exactly fill `dst`. New-style data (codes MSB
/// first, "early change") and old-style data (LSB first) are both read.
/// `table` holds, per code, where its string was first written in `dst`.
fn lzw(src: &[u8], dst: &mut [u8], table: &mut Vec<(u32, u32)>) -> Result<()> {
    const CLEAR: u32 = 256;
    const END: u32 = 257;
    let old = src.len() >= 2 && src[0] == 0 && src[1] & 1 == 1;
    let early = u32::from(!old);
    table.resize(4096, (0, 0));
    let bad = || corrupt(FORMAT, "bad LZW data");
    let (mut buf, mut have, mut pos) = (0u64, 0u32, 0usize);
    let (mut width, mut next) = (9u32, 258u32);
    let mut prev: Option<(usize, usize)> = None;
    let mut o = 0;
    while o < dst.len() {
        while have < width {
            let Some(&b) = src.get(pos) else {
                return Err(corrupt(FORMAT, "short LZW data"));
            };
            pos += 1;
            if old {
                buf |= u64::from(b) << have;
            } else {
                buf = buf << 8 | u64::from(b);
            }
            have += 8;
        }
        let code = if old {
            let c = (buf & ((1 << width) - 1)) as u32;
            buf >>= width;
            c
        } else {
            ((buf >> (have - width)) & ((1 << width) - 1)) as u32
        };
        have -= width;
        if code == CLEAR {
            (width, next, prev) = (9, 258, None);
            continue;
        }
        if code == END {
            break;
        }
        let start = o;
        let room = dst.len() - o;
        if code < 256 {
            dst[o] = code as u8;
            o += 1;
        } else if code < next && code >= 258 {
            let (s, l) = table[code as usize];
            let (s, l) = (s as usize, (l as usize).min(room));
            dst.copy_within(s..s + l, o);
            o += l;
        } else if code == next {
            // The new string: the previous one plus its own first byte.
            let (s, l) = prev.ok_or_else(bad)?;
            let n = l.min(room);
            dst.copy_within(s..s + n, o);
            o += n;
            if n < room {
                dst[o] = dst[s];
                o += 1;
            }
        } else {
            return Err(bad());
        }
        if let Some((s, l)) = prev
            && next < 4096
        {
            table[next as usize] = (s as u32, l as u32 + 1);
            next += 1;
        }
        if next + early >= 1 << width && width < 12 {
            width += 1;
        }
        prev = Some((start, o - start));
    }
    if o < dst.len() { Err(corrupt(FORMAT, "short LZW data")) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A simple TIFF LZW encoder (new style) for the tests.
    pub(crate) fn lzw_encode(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let (mut acc, mut n) = (0u64, 0u32);
        let mut put = |code: u32, width: u32, out: &mut Vec<u8>| {
            acc = acc << width | u64::from(code);
            n += width;
            while n >= 8 {
                out.push((acc >> (n - 8)) as u8);
                n -= 8;
            }
        };
        let mut dict = std::collections::HashMap::new();
        let (mut width, mut next) = (9, 258u32);
        put(256, width, &mut out);
        let mut cur: Vec<u8> = Vec::new();
        let code_of = |s: &[u8], d: &std::collections::HashMap<Vec<u8>, u32>| if s.len() == 1 { u32::from(s[0]) } else { d[s] };
        for &b in data {
            let mut ext = cur.clone();
            ext.push(b);
            if ext.len() == 1 || dict.contains_key(&ext) {
                cur = ext;
                continue;
            }
            put(code_of(&cur, &dict), width, &mut out);
            dict.insert(ext, next);
            next += 1;
            if next >= 1 << width {
                width += 1;
            }
            if next >= 4093 {
                put(256, width, &mut out);
                dict.clear();
                (width, next) = (9, 258);
            }
            cur = vec![b];
        }
        if !cur.is_empty() {
            put(code_of(&cur, &dict), width, &mut out);
            next += 1;
            if next >= 1 << width {
                width += 1;
            }
        }
        put(257, width, &mut out);
        put(0, 7, &mut out);
        out
    }

    #[test]
    fn lzw_round_trip() {
        let mut data: Vec<u8> = (0..20000u32).map(|i| ((i * i) >> 7) as u8 ^ (i % 7) as u8).collect();
        data.extend(std::iter::repeat_n(9u8, 5000));
        let enc = lzw_encode(&data);
        let mut out = vec![0u8; data.len()];
        let mut table = Vec::new();
        lzw(&enc, &mut out, &mut table).unwrap();
        assert_eq!(out, data);
        // A short output buffer stops early without error.
        let mut part = vec![0u8; 1000];
        lzw(&enc, &mut part, &mut table).unwrap();
        assert_eq!(part, data[..1000]);
        // Too much output asked for: an error.
        let mut more = vec![0u8; data.len() + 1];
        assert!(lzw(&enc, &mut more, &mut table).is_err());
        // Broken data never panics.
        for i in 0..enc.len().min(300) {
            let mut e = enc.clone();
            e[i] ^= 0x5A;
            let _ = lzw(&e, &mut out, &mut table);
            let _ = lzw(&enc[..i], &mut out, &mut table);
        }
    }

    #[test]
    fn old_style_lzw() {
        // Old-style codes are LSB first, and the width grows one code later:
        // CLEAR, 'a', 'b', 258 ("ab"), END, all 9 bits.
        let codes = [256u32, 97, 98, 258, 257];
        let (mut acc, mut n, mut src) = (0u64, 0, Vec::new());
        for c in codes {
            acc |= u64::from(c) << n;
            n += 9;
        }
        while n > 0 {
            src.push(acc as u8);
            acc >>= 8;
            n -= 8.min(n);
        }
        let mut out = [0u8; 4];
        lzw(&src, &mut out, &mut Vec::new()).unwrap();
        assert_eq!(&out, b"abab");
    }
}
