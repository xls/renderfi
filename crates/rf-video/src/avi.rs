//! The built-in decoder: AVI files with uncompressed RGB frames or Motion
//! JPEG frames, and a writer for both.
//!
//! It is small and the same on every platform and on the web, so tests
//! and samples can play video anywhere. Every frame stands alone (no
//! frame needs the one before it), so a seek costs nothing. The files are
//! large: this is not a format for films. `ffmpeg -i in.mp4 -an -c:v
//! mjpeg -q:v 4 out.avi` makes one; GStreamer plays the same files.
//!
//! Limits: the first video stream only, no sound, files below 4 GB (no
//! OpenDML), 24 or 32 bits per pixel for RGB.

use crate::decoder::{Decoder, Frame, Provider, Source, StreamInfo};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;

/// A file or bytes in memory.
trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

/// The provider of the built-in decoder ("avi").
pub struct AviProvider;

impl Provider for AviProvider {
    fn id(&self) -> &'static str {
        "avi"
    }

    fn open(&self, source: &Source) -> Result<Option<Box<dyn Decoder>>, String> {
        let reader: Box<dyn ReadSeek> = match source {
            Source::File(path) => Box::new(std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?),
            Source::Bytes(bytes) => Box::new(Cursor::new(Arc::clone(bytes))),
            Source::Url(_) => return Ok(None),
        };
        match AviDecoder::open(reader) {
            Ok(d) => Ok(Some(Box::new(d))),
            // (not an AVI file, or frames this decoder does not read: the
            // next provider may know them)
            Err(Open::NotMine) => Ok(None),
            Err(Open::Broken(why)) => Err(why),
        }
    }
}

enum Open {
    NotMine,
    Broken(String),
}

impl From<std::io::Error> for Open {
    fn from(e: std::io::Error) -> Open {
        Open::Broken(format!("AVI: {e}"))
    }
}

/// How the frames are stored.
#[derive(Clone, Copy, PartialEq)]
enum Codec {
    /// Rows of B, G, R (and one more byte with 32 bits), each row filled
    /// up to 4 bytes; the last row first unless `top_down`.
    Rgb { bits: u32, top_down: bool },
    Jpeg,
}

struct AviDecoder {
    reader: Box<dyn ReadSeek>,
    info: StreamInfo,
    codec: Codec,
    /// Each stored frame: its number, where its bytes are, how many. (A
    /// frame with no bytes repeats the one before: it is not in the list,
    /// so the one before shows longer.)
    index: Vec<(u32, u64, u32)>,
    /// How many frames the file has, counting the repeated ones.
    count: u32,
    /// The entry of `index` that `next_frame` gives.
    cursor: usize,
    bytes: Vec<u8>,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl AviDecoder {
    fn open(mut r: Box<dyn ReadSeek>) -> Result<AviDecoder, Open> {
        let mut head = [0u8; 12];
        if r.read_exact(&mut head).is_err() || &head[0..4] != b"RIFF" || &head[8..12] != b"AVI " {
            return Err(Open::NotMine);
        }
        let end = 8 + u32_at(&head, 4) as u64;
        let (mut rate, mut codec, mut size) = (0.0f64, None, (0u32, 0u32));
        let (mut stream, mut streams) = (None::<u32>, 0u32);
        let (mut index, mut count) = (Vec::new(), 0u32);
        // The lists that are open: where each one ends. The top level is the file.
        let mut ends = vec![end];
        let mut at = 12u64;
        let mut in_movi = 0usize;
        let mut video_header = false;
        loop {
            while ends.len() > 1 && at >= *ends.last().unwrap_or(&end) {
                ends.pop();
                if in_movi > ends.len() {
                    in_movi = 0;
                }
            }
            if at + 8 > end {
                break;
            }
            let mut ck = [0u8; 8];
            r.seek(SeekFrom::Start(at))?;
            if r.read_exact(&mut ck).is_err() {
                break; // (a file that was cut short: play what is there)
            }
            let len = u32_at(&ck, 4) as u64;
            let data = at + 8;
            let next = data + len + (len & 1);
            match &ck[0..4] {
                b"LIST" => {
                    let mut kind = [0u8; 4];
                    r.read_exact(&mut kind)?;
                    if &kind == b"hdrl" || &kind == b"strl" || &kind == b"movi" || (&kind == b"rec " && in_movi > 0) {
                        if &kind == b"movi" {
                            in_movi = ends.len() + 1;
                        }
                        ends.push(next.min(end));
                        at = data + 4;
                        continue;
                    }
                }
                b"strh" if len >= 48 => {
                    let mut h = [0u8; 48];
                    r.read_exact(&mut h)?;
                    video_header = &h[0..4] == b"vids" && stream.is_none();
                    if video_header {
                        stream = Some(streams);
                        let (scale, r) = (u32_at(&h, 20), u32_at(&h, 24));
                        rate = if scale > 0 { r as f64 / scale as f64 } else { 0.0 };
                    }
                    streams += 1;
                }
                b"strf" if video_header && len >= 40 => {
                    video_header = false;
                    let mut h = [0u8; 40];
                    r.read_exact(&mut h)?;
                    let (w, h_raw) = (u32_at(&h, 4) as i32, u32_at(&h, 8) as i32);
                    let bits = u16::from_le_bytes([h[14], h[15]]) as u32;
                    size = (w.max(0) as u32, h_raw.unsigned_abs());
                    codec = match &h[16..20] {
                        [0, 0, 0, 0] if bits == 24 || bits == 32 => Some(Codec::Rgb { bits, top_down: h_raw < 0 }),
                        b"MJPG" | b"mjpg" | b"JPEG" | b"jpeg" | b"AVI1" => Some(Codec::Jpeg),
                        _ => None,
                    };
                }
                id if in_movi > 0 && (&id[2..4] == b"db" || &id[2..4] == b"dc") => {
                    let n = (id[0] as char).to_digit(10).zip((id[1] as char).to_digit(10)).map(|(a, b)| a * 10 + b);
                    if n.is_some() && n == stream {
                        if len > 0 {
                            index.push((count, data, len as u32));
                        }
                        count += 1;
                    }
                }
                _ => {}
            }
            at = next;
        }
        let Some(codec) = codec else { return Err(Open::NotMine) };
        if size.0 == 0 || size.1 == 0 || rate <= 0.0 {
            return Err(Open::Broken("AVI: the video stream has no size or no frame rate".into()));
        }
        if size.0 as u64 * size.1 as u64 > 1 << 28 {
            return Err(Open::Broken(format!("AVI: pictures of {} x {} are too large", size.0, size.1)));
        }
        if index.is_empty() {
            return Err(Open::Broken("AVI: the file has no frames".into()));
        }
        let info = StreamInfo { width: size.0, height: size.1, duration: count as f64 / rate, frame_rate: rate };
        Ok(AviDecoder { reader: r, info, codec, index, count, cursor: 0, bytes: Vec::new() })
    }
}

impl Decoder for AviDecoder {
    fn info(&self) -> StreamInfo {
        self.info
    }

    fn seek(&mut self, time: f64) -> Result<(), String> {
        // (a little more than the time, so 3 / 30 s is frame 3 and not 2)
        let n = (time.max(0.0) * self.info.frame_rate + 1e-6) as u32;
        self.cursor = self.index.partition_point(|e| e.0 <= n).saturating_sub(1);
        Ok(())
    }

    fn next_frame(&mut self, frame: &mut Frame) -> Result<bool, String> {
        let Some(&(n, at, len)) = self.index.get(self.cursor) else { return Ok(false) };
        let until = self.index.get(self.cursor + 1).map_or(self.count, |e| e.0);
        self.cursor += 1;
        self.bytes.resize(len as usize, 0);
        self.reader.seek(SeekFrom::Start(at)).and_then(|_| self.reader.read_exact(&mut self.bytes)).map_err(|e| format!("AVI: frame {n}: {e}"))?;
        let (w, h) = (self.info.width as usize, self.info.height as usize);
        match self.codec {
            Codec::Rgb { bits, top_down } => {
                let step = bits as usize / 8;
                let stride = (w * step).div_ceil(4) * 4;
                if self.bytes.len() < stride * (h - 1) + w * step {
                    return Err(format!("AVI: frame {n} is too short"));
                }
                frame.pixels.resize(w * h, 0);
                for (y, row) in frame.pixels.chunks_exact_mut(w).enumerate() {
                    let from = if top_down { y } else { h - 1 - y } * stride;
                    for (px, b) in row.iter_mut().zip(self.bytes[from..].chunks_exact(step)) {
                        *px = 0xFF00_0000 | (b[2] as u32) << 16 | (b[1] as u32) << 8 | b[0] as u32;
                    }
                }
            }
            Codec::Jpeg => {
                let image = rf_image::decode(&self.bytes).map_err(|e| format!("AVI: frame {n}: {e}"))?;
                if (image.width(), image.height()) != (self.info.width, self.info.height) {
                    return Err(format!("AVI: frame {n} is {} x {}, the stream is {w} x {h}", image.width(), image.height()));
                }
                frame.pixels = image.into_parts().2;
            }
        }
        (frame.width, frame.height) = (self.info.width, self.info.height);
        frame.time = n as f64 / self.info.frame_rate;
        frame.duration = (until - n) as f64 / self.info.frame_rate;
        Ok(true)
    }
}

/// Writes an AVI file: for tests, samples and short clips an app makes
/// itself. The frames are uncompressed ([`Writer::new`]; exact, large) or
/// Motion JPEG ([`Writer::motion_jpeg`]; much smaller). The built-in
/// decoder and GStreamer play both.
///
/// ```
/// let mut avi = rf_video::avi::Writer::new(2, 2, 10.0);
/// avi.frame(&[0xFFFF0000; 4]); // one red frame
/// let bytes = avi.finish();
/// assert_eq!(&bytes[0..4], b"RIFF");
/// ```
pub struct Writer {
    width: u32,
    height: u32,
    /// Frames per 1000 seconds.
    rate: u32,
    /// The quality of Motion JPEG frames; `None`: uncompressed frames.
    quality: Option<u8>,
    /// The `movi` list: its frames, one chunk each.
    movi: Vec<u8>,
    /// Each chunk: where it starts in `movi`, and the size of its data.
    chunks: Vec<(u32, u32)>,
}

impl Writer {
    /// A file of `width` x `height` pictures at `frame_rate` frames per
    /// second, with uncompressed frames.
    pub fn new(width: u32, height: u32, frame_rate: f64) -> Writer {
        Writer { width: width.max(1), height: height.max(1), rate: (frame_rate * 1000.0).round().max(1.0) as u32, quality: None, movi: Vec::new(), chunks: Vec::new() }
    }

    /// Like [`Writer::new`], with Motion JPEG frames of `quality` 1
    /// (smallest) to 100 (best).
    pub fn motion_jpeg(width: u32, height: u32, frame_rate: f64, quality: u8) -> Writer {
        Writer { quality: Some(quality.clamp(1, 100)), ..Writer::new(width, height, frame_rate) }
    }

    /// Add a frame: `width * height` pixels, 0xAARRGGBB, rows top to
    /// bottom. Video has no alpha: it is left out. Missing pixels are black.
    pub fn frame(&mut self, pixels: &[u32]) {
        let (w, h) = (self.width as usize, self.height as usize);
        let start = self.movi.len();
        self.movi.extend_from_slice(if self.quality.is_some() { b"00dc" } else { b"00db" });
        self.movi.extend_from_slice(&[0; 4]);
        match self.quality {
            None => {
                let stride = (w * 3).div_ceil(4) * 4;
                for y in (0..h).rev() {
                    let row = self.movi.len();
                    for x in 0..w {
                        let p = pixels.get(y * w + x).copied().unwrap_or(0);
                        self.movi.extend_from_slice(&[p as u8, (p >> 8) as u8, (p >> 16) as u8]);
                    }
                    self.movi.resize(row + stride, 0);
                }
            }
            Some(quality) => {
                use rf_image::EncoderProvider;
                let opaque: Vec<u32> = (0..w * h).map(|i| pixels.get(i).copied().unwrap_or(0) | 0xFF00_0000).collect();
                // (the size is at least 1 x 1 and the pixels fit it: the
                // encoder has no reason to fail; a frame with no bytes
                // repeats the one before)
                if let Ok(image) = rf_image::ImageBuf::new(self.width, self.height, opaque) {
                    let options = rf_image::EncodeOptions { quality, lossless: false };
                    let _ = rf_image::encoders::JpegEncoder.encode(&image, &options, &mut self.movi);
                }
            }
        }
        let size = (self.movi.len() - start - 8) as u32;
        self.movi[start + 4..start + 8].copy_from_slice(&size.to_le_bytes());
        if size % 2 == 1 {
            self.movi.push(0);
        }
        self.chunks.push((start as u32, size));
    }

    /// The file.
    pub fn finish(self) -> Vec<u8> {
        let frames = self.chunks.len() as u32;
        let largest = self.chunks.iter().map(|c| c.1).max().unwrap_or(0);
        let (handler, id, compression): (&[u8; 4], &[u8; 4], u32) = if self.quality.is_some() { (b"MJPG", b"00dc", u32::from_le_bytes(*b"MJPG")) } else { (b"DIB ", b"00db", 0) };
        let le = |v: u32| v.to_le_bytes();
        let mut strl = Vec::new();
        strl.extend_from_slice(b"strlstrh");
        strl.extend_from_slice(&le(56));
        strl.extend_from_slice(b"vids");
        strl.extend_from_slice(handler);
        for v in [0, 0, 0, 1000, self.rate, 0, frames, largest, u32::MAX, 0] {
            strl.extend_from_slice(&le(v));
        }
        for v in [0, 0, self.width as u16, self.height as u16] {
            strl.extend_from_slice(&v.to_le_bytes());
        }
        strl.extend_from_slice(b"strf");
        let picture = (self.width * 3).div_ceil(4) * 4 * self.height;
        for v in [40, 40, self.width, self.height, 1 | 24 << 16, compression, picture, 0, 0, 0, 0] {
            strl.extend_from_slice(&le(v));
        }
        let mut hdrl = Vec::new();
        hdrl.extend_from_slice(b"hdrlavih");
        let micros = (1e9 / self.rate as f64).round() as u32;
        let per_second = (largest as u64 * self.rate as u64 / 1000).min(u32::MAX as u64) as u32;
        // (0x10: the file has an index)
        for v in [56, micros, per_second, 0, 0x10, frames, 0, 1, largest, self.width, self.height, 0, 0, 0, 0] {
            hdrl.extend_from_slice(&le(v));
        }
        hdrl.extend_from_slice(b"LIST");
        hdrl.extend_from_slice(&le(strl.len() as u32));
        hdrl.extend_from_slice(&strl);
        // the index: each frame, from the start of the word `movi`
        let mut idx = Vec::with_capacity(self.chunks.len() * 16);
        for (start, size) in &self.chunks {
            idx.extend_from_slice(id);
            for v in [0x10, 4 + start, *size] {
                idx.extend_from_slice(&le(v));
            }
        }
        let mut out = Vec::with_capacity(self.movi.len() + idx.len() + 256);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&le((4 + 8 + hdrl.len() + 12 + self.movi.len() + 8 + idx.len()) as u32));
        out.extend_from_slice(b"AVI LIST");
        out.extend_from_slice(&le(hdrl.len() as u32));
        out.extend_from_slice(&hdrl);
        out.extend_from_slice(b"LIST");
        out.extend_from_slice(&le(4 + self.movi.len() as u32));
        out.extend_from_slice(b"movi");
        out.extend_from_slice(&self.movi);
        out.extend_from_slice(b"idx1");
        out.extend_from_slice(&le(idx.len() as u32));
        out.extend_from_slice(&idx);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clip whose frame `n` is one colour: red = 10 * n, and a pixel
    /// that tells the rows and columns apart.
    fn clip(frames: u32, w: u32, h: u32) -> Vec<u8> {
        let mut avi = Writer::new(w, h, 10.0);
        for n in 0..frames {
            let mut px = vec![0xFF00_0000 | (n * 10) << 16; (w * h) as usize];
            px[1] = 0xFF00_FF00; // the second pixel of the top row is green
            avi.frame(&px);
        }
        avi.finish()
    }

    fn open(bytes: Vec<u8>) -> Box<dyn Decoder> {
        AviProvider.open(&Source::Bytes(bytes.into())).unwrap().expect("an AVI file")
    }

    #[test]
    fn what_the_writer_writes_the_decoder_reads() {
        // (a width of 3: each row is filled up to 12 bytes)
        let mut d = open(clip(5, 3, 2));
        assert_eq!(d.info(), StreamInfo { width: 3, height: 2, duration: 0.5, frame_rate: 10.0 });
        let mut f = Frame::default();
        for n in 0..5u32 {
            assert!(d.next_frame(&mut f).unwrap());
            assert_eq!((f.width, f.height, f.pixels.len()), (3, 2, 6));
            assert_eq!(f.pixels[0], 0xFF00_0000 | (n * 10) << 16, "frame {n}");
            assert_eq!(f.pixels[1], 0xFF00_FF00, "the rows are top to bottom");
            assert_eq!(f.pixels[4], f.pixels[0]);
            assert!((f.time - n as f64 / 10.0).abs() < 1e-9 && (f.duration - 0.1).abs() < 1e-9);
        }
        assert!(!d.next_frame(&mut f).unwrap(), "the end");
    }

    #[test]
    fn a_seek_gives_the_frame_that_shows_at_that_time() {
        let mut d = open(clip(5, 2, 2));
        let mut f = Frame::default();
        for (time, want) in [(0.0, 0), (0.05, 0), (0.1, 1), (0.3, 3), (0.39, 3), (9.0, 4), (-1.0, 0)] {
            d.seek(time).unwrap();
            assert!(d.next_frame(&mut f).unwrap());
            assert_eq!(f.pixels[0] >> 16 & 0xFF, want * 10, "at {time}");
        }
    }

    #[test]
    fn other_files_are_left_to_other_providers() {
        assert!(AviProvider.open(&Source::Bytes(b"not a video at all".to_vec().into())).unwrap().is_none());
        assert!(AviProvider.open(&Source::Url("https://example.com/a.avi".into())).unwrap().is_none());
        // an AVI with a codec this decoder does not read
        let mut bytes = clip(1, 2, 2);
        let strf = bytes.windows(4).position(|w| w == b"strf").unwrap();
        bytes[strf + 24..strf + 28].copy_from_slice(b"H264");
        assert!(AviProvider.open(&Source::Bytes(bytes.into())).unwrap().is_none());
        assert!(AviProvider.open(&Source::File("/no/such/file.avi".into())).is_err());
    }

    #[test]
    fn motion_jpeg_frames_are_small_and_close_to_the_picture() {
        let (w, h) = (32u32, 16u32);
        let picture = |n: u32| vec![0xFF00_0000 | (n * 40) << 16 | 0x80 << 8 | (200 - n * 40); (w * h) as usize];
        let mut avi = Writer::motion_jpeg(w, h, 25.0, 90);
        for n in 0..4 {
            avi.frame(&picture(n));
        }
        let bytes = avi.finish();
        assert!(bytes.len() < 4 * (w * h * 3) as usize / 2, "{} bytes", bytes.len());
        let mut d = open(bytes);
        assert_eq!(d.info(), StreamInfo { width: w, height: h, duration: 0.16, frame_rate: 25.0 });
        d.seek(0.08).unwrap();
        let mut f = Frame::default();
        for n in 2..4 {
            assert!(d.next_frame(&mut f).unwrap());
            let (got, want) = (f.pixels[(w * h / 2) as usize], picture(n)[0]);
            for shift in [0, 8, 16] {
                let (a, b) = ((got >> shift & 0xFF) as i32, (want >> shift & 0xFF) as i32);
                assert!((a - b).abs() <= 6, "frame {n}: {got:08x} is not close to {want:08x}");
            }
            assert_eq!(got >> 24, 0xFF);
            assert!((f.time - n as f64 / 25.0).abs() < 1e-9);
        }
        assert!(!d.next_frame(&mut f).unwrap());
    }

    #[test]
    fn a_file_that_was_cut_short_is_an_error_or_plays_what_is_there() {
        let whole = clip(4, 2, 2);
        // (cut inside the third frame: two frames play, the third is an error)
        let movi = whole.windows(4).position(|w| w == b"movi").unwrap();
        let cut = whole[..movi + 4 + 2 * (16 + 8) + 12].to_vec();
        let mut d = open(cut);
        let mut f = Frame::default();
        assert!(d.next_frame(&mut f).unwrap());
        assert!(d.next_frame(&mut f).unwrap());
        assert!(d.next_frame(&mut f).is_err());
    }
}
