//! Decoder and encoder providers, and the registry that picks one per file.
//!
//! A provider is a small stateless object. Apps build a [`Registry`] at
//! startup (usually [`Registry::standard`]) and add their own providers.
//! Nothing loads code at run time.

use crate::anim::{AnimatedImage, AnimationDecoder, Still};
use crate::color::ColorMode;
use crate::deep::{DeepImage, ToneMap};
use crate::image::{Error, ImageBuf, ImageMeta, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Number of leading bytes given to [`DecoderProvider::sniff`].
pub const SNIFF_LEN: usize = 64;

/// A shared flag that asks long work to stop. Clones share the flag.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> CancelToken {
        CancelToken::default()
    }

    /// Ask the work to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// `Err(Error::Cancelled)` once cancelled. Decoders call it between rows.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }
}

#[derive(Clone, Debug)]
enum Bytes<'a> {
    Borrowed(&'a [u8]),
    Shared(Arc<[u8]>),
    Owned(Arc<Vec<u8>>),
}

/// The bytes of one file, and where they came from.
#[derive(Clone, Debug)]
pub struct Source<'a> {
    path: Option<PathBuf>,
    bytes: Bytes<'a>,
}

impl<'a> Source<'a> {
    /// Bytes in memory, not copied. `path` is only a hint for extension
    /// matching.
    pub fn from_bytes(bytes: &'a [u8], path: Option<PathBuf>) -> Source<'a> {
        Source { path, bytes: Bytes::Borrowed(bytes) }
    }

    /// The file contents.
    pub fn bytes(&self) -> &[u8] {
        match &self.bytes {
            Bytes::Borrowed(b) => b,
            Bytes::Shared(b) => b,
            Bytes::Owned(b) => b,
        }
    }

    /// The path the bytes came from, when known.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The lowercase extension without the dot.
    pub fn extension(&self) -> Option<String> {
        extension_of(self.path.as_deref()?)
    }

    /// The first [`SNIFF_LEN`] bytes (fewer for short files).
    pub fn header(&self) -> &[u8] {
        let b = self.bytes();
        &b[..b.len().min(SNIFF_LEN)]
    }
}

impl Source<'static> {
    /// Read a whole file.
    pub fn from_path(path: impl Into<PathBuf>) -> Result<Source<'static>> {
        let path = path.into();
        let bytes = std::fs::read(&path)?;
        Ok(Source::from_vec(bytes, Some(path)))
    }

    /// Own a buffer without copying it.
    pub fn from_vec(bytes: Vec<u8>, path: Option<PathBuf>) -> Source<'static> {
        Source { path, bytes: Bytes::Owned(Arc::new(bytes)) }
    }

    /// Share bytes that are already reference counted.
    pub fn from_shared(bytes: Arc<[u8]>, path: Option<PathBuf>) -> Source<'static> {
        Source { path, bytes: Bytes::Shared(bytes) }
    }
}

/// The lowercase extension of `path` without the dot.
pub fn extension_of(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

/// Options for one decode call. More hints may be added later, so build
/// it with `DecodeOptions::default()` and set fields.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct DecodeOptions {
    /// Lets the caller give up on a decode that is no longer needed.
    pub cancel: CancelToken,
    /// Convert colour profiles to sRGB (the default) or keep raw values.
    pub color: ColorMode,
    /// How HDR data becomes 8 bits (only data above 1.0 is mapped).
    pub tone_map: ToneMap,
    /// The most pixels an image (or the canvas of an animation) may have;
    /// None: [`crate::MAX_PIXELS`]. Checked before memory is taken, so a
    /// small file that claims a huge size fails at once. Set it for files
    /// that are not trusted.
    pub max_pixels: Option<u64>,
    /// The size the image is shown at, in pixels (upright, as `ImageMeta`
    /// gives it), or None for the full size. With it, [`Registry::decode`]
    /// and [`Registry::load`] give a still image at the smallest size that
    /// covers this box ([`crate::resize::cover_size`]): never larger than
    /// the file, the aspect ratio kept, a side of 0 does not count.
    /// Decoders that can scale while they decode do so (JPEG: 1/2, 1/4 or
    /// 1/8 in the inverse DCT, much faster); the rest is scaled down after
    /// ([`crate::resize::downscale`]). A decoder may ignore it: the
    /// registry makes the image the right size.
    pub target: Option<(u32, u32)>,
}

impl DecodeOptions {
    /// Options with a cancel token.
    pub fn with_cancel(cancel: CancelToken) -> DecodeOptions {
        DecodeOptions { cancel, ..DecodeOptions::default() }
    }

    /// `image` at the size [`DecodeOptions::target`] asks for: scaled down
    /// when it is larger than the cover size, else as it is.
    pub fn fit(&self, image: ImageBuf) -> ImageBuf {
        let Some(target) = self.target else { return image };
        let (w, h) = crate::resize::cover_size(image.width(), image.height(), target);
        if (w, h) == (image.width(), image.height()) { image } else { crate::resize::downscale(&image, w, h) }
    }
}

/// A decoded still image or an opened animation (see [`Registry::load`]).
pub enum Loaded<'a> {
    Still(ImageBuf),
    Animated(Box<dyn AnimationDecoder + 'a>),
}

/// Reads one or more file formats.
pub trait DecoderProvider: Send + Sync {
    /// Stable lowercase id, for example `"jpeg"`. Unique in a registry.
    fn id(&self) -> &'static str;

    /// A name for people, for example `"JPEG image"`.
    fn name(&self) -> &'static str;

    /// Lowercase file extensions without the dot.
    fn extensions(&self) -> &'static [&'static str];

    /// True when `header` (the first [`SNIFF_LEN`] bytes) has this format's
    /// signature. Formats without a signature return false and are matched
    /// by extension only.
    fn sniff(&self, header: &[u8]) -> bool;

    /// Read the size and basic facts without decoding pixels. The default
    /// decodes the whole file.
    fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        let img = self.decode(source, &DecodeOptions::default())?;
        Ok(ImageMeta {
            width: img.width(),
            height: img.height(),
            format: self.id(),
            has_alpha: img.pixels().iter().any(|p| p >> 24 != 255),
            orientation: crate::Orientation::Normal,
        })
    }

    /// Decode the file, upright (any stored orientation applied). Must be
    /// safe to call from several threads at once. With
    /// `options.target`, the image may come back smaller than the file, as
    /// long as it still covers the target; the registry does the rest.
    fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf>;

    /// Decode keeping more than 8 bits per sample, when the file has them
    /// (16-bit PNG, HDR...). `None` (the default) means the format has no
    /// deep data; [`Registry::decode_deep`] then widens the 8-bit image.
    fn decode_deep(&self, _source: &Source<'_>, _options: &DecodeOptions) -> Result<Option<DeepImage>> {
        Ok(None)
    }

    /// The frames of an animated file. `None` (the default) for still
    /// images and formats without animation.
    fn decode_animation<'a>(&self, _source: &Source<'a>, _options: &DecodeOptions) -> Result<Option<Box<dyn AnimationDecoder + 'a>>> {
        Ok(None)
    }
}

/// Settings for one encode call.
#[derive(Clone, Debug)]
pub struct EncodeOptions {
    /// 1 (smallest) to 100 (best). Lossless formats ignore it.
    pub quality: u8,
    /// Ask for lossless output where the format has a choice.
    pub lossless: bool,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        EncodeOptions { quality: 90, lossless: false }
    }
}

/// The file formats the built-in encoders write, for APIs that name a
/// format with a value (the C enum `RfImageFormat` has the same values).
/// A new built-in encoder is one more value here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// From the file name's extension; PNG when there is no file name.
    #[default]
    Auto,
    Png,
    /// Lossy: [`EncodeOptions::quality`] applies. No alpha.
    Jpeg,
    Bmp,
    /// Raw pixels: 4 bytes per pixel (R, G, B, A), straight alpha, rows top
    /// to bottom, no header.
    RawRgba8,
}

impl ImageFormat {
    /// The id of the encoder for this format; `None` for `Auto`.
    pub fn id(self) -> Option<&'static str> {
        match self {
            ImageFormat::Auto => None,
            ImageFormat::Png => Some("png"),
            ImageFormat::Jpeg => Some("jpeg"),
            ImageFormat::Bmp => Some("bmp"),
            ImageFormat::RawRgba8 => Some("rgba8"),
        }
    }
}

/// Writes images in one file format (built in: PNG, raw RGBA8, BMP and JPEG).
pub trait EncoderProvider: Send + Sync {
    /// Stable lowercase id, for example `"png"`. Unique in a registry.
    fn id(&self) -> &'static str;
    /// A name for people, for example `"PNG image"`.
    fn name(&self) -> &'static str;
    /// Lowercase file extensions without the dot. The first is the default.
    fn extensions(&self) -> &'static [&'static str];
    /// True when the format can store alpha.
    fn supports_alpha(&self) -> bool;
    /// True when [`EncodeOptions::quality`] changes the output.
    fn has_quality(&self) -> bool;
    /// Encode `image` to `out`.
    fn encode(&self, image: &ImageBuf, options: &EncodeOptions, out: &mut dyn Write) -> Result<()>;
}

/// The providers an app can use. Cheap to clone and shareable between
/// threads.
#[derive(Clone, Default)]
pub struct Registry {
    decoders: Vec<Arc<dyn DecoderProvider>>,
    encoders: Vec<Arc<dyn EncoderProvider>>,
}

impl Registry {
    /// An empty registry.
    pub fn new() -> Registry {
        Registry::default()
    }

    /// All built-in decoders and encoders (only those whose Cargo features
    /// are on; PNG and raw RGBA8 are always there).
    pub fn standard() -> Registry {
        use crate::decoders::*;
        let mut r = Registry::new();
        r.add_decoder(Arc::new(PngDecoder));
        #[cfg(feature = "jpeg")]
        r.add_decoder(Arc::new(JpegDecoder));
        #[cfg(feature = "gif")]
        r.add_decoder(Arc::new(GifDecoder));
        #[cfg(feature = "bmp")]
        r.add_decoder(Arc::new(BmpDecoder));
        #[cfg(feature = "ico")]
        r.add_decoder(Arc::new(IcoDecoder));
        #[cfg(feature = "qoi")]
        r.add_decoder(Arc::new(QoiDecoder));
        #[cfg(feature = "psd")]
        r.add_decoder(Arc::new(PsdDecoder));
        #[cfg(feature = "tiff")]
        r.add_decoder(Arc::new(TiffDecoder));
        #[cfg(feature = "hdr")]
        r.add_decoder(Arc::new(HdrDecoder));
        #[cfg(feature = "dds")]
        r.add_decoder(Arc::new(DdsDecoder));
        #[cfg(feature = "webp")]
        r.add_decoder(Arc::new(WebpDecoder));
        #[cfg(feature = "tga")]
        r.add_decoder(Arc::new(TgaDecoder));
        r.add_encoder(Arc::new(crate::encoders::PngEncoder));
        r.add_encoder(Arc::new(crate::encoders::RawRgba8Encoder));
        #[cfg(feature = "bmp")]
        r.add_encoder(Arc::new(crate::bmp::BmpEncoder));
        #[cfg(feature = "jpeg")]
        r.add_encoder(Arc::new(crate::jpeg::JpegEncoder));
        r
    }

    /// Add a decoder after the others. A decoder with the same id is
    /// replaced in place (this is how an app swaps in a faster JPEG decoder).
    pub fn add_decoder(&mut self, provider: Arc<dyn DecoderProvider>) {
        match self.decoders.iter_mut().find(|p| p.id() == provider.id()) {
            Some(slot) => *slot = provider,
            None => self.decoders.push(provider),
        }
    }

    /// Add a decoder before all others (it is asked first). A decoder with
    /// the same id is removed.
    pub fn add_decoder_first(&mut self, provider: Arc<dyn DecoderProvider>) {
        self.decoders.retain(|p| p.id() != provider.id());
        self.decoders.insert(0, provider);
    }

    /// Add an encoder. One with the same id is replaced.
    pub fn add_encoder(&mut self, provider: Arc<dyn EncoderProvider>) {
        match self.encoders.iter_mut().find(|p| p.id() == provider.id()) {
            Some(slot) => *slot = provider,
            None => self.encoders.push(provider),
        }
    }

    /// Take the decoder with this id out. A built-in decoder that it
    /// replaced does not come back by itself (add it again from
    /// [`Registry::standard`]). False when there was none.
    pub fn remove_decoder(&mut self, id: &str) -> bool {
        let before = self.decoders.len();
        self.decoders.retain(|p| p.id() != id);
        self.decoders.len() != before
    }

    /// Take the encoder with this id out. False when there was none.
    pub fn remove_encoder(&mut self, id: &str) -> bool {
        let before = self.encoders.len();
        self.encoders.retain(|p| p.id() != id);
        self.encoders.len() != before
    }

    /// All decoders, in the order they are asked.
    pub fn decoders(&self) -> &[Arc<dyn DecoderProvider>] {
        &self.decoders
    }

    pub fn encoders(&self) -> &[Arc<dyn EncoderProvider>] {
        &self.encoders
    }

    pub fn decoder_by_id(&self, id: &str) -> Option<&Arc<dyn DecoderProvider>> {
        self.decoders.iter().find(|p| p.id() == id)
    }

    pub fn encoder_by_id(&self, id: &str) -> Option<&Arc<dyn EncoderProvider>> {
        self.encoders.iter().find(|p| p.id() == id)
    }

    /// The encoder for files with this extension (no dot, any case).
    pub fn encoder_for_extension(&self, ext: &str) -> Option<&Arc<dyn EncoderProvider>> {
        let ext = ext.to_ascii_lowercase();
        self.encoders.iter().find(|p| p.extensions().contains(&ext.as_str()))
    }

    /// The encoder for `format`. `Auto` picks it by the extension of
    /// `path`, or PNG without a path. `Unsupported` when no encoder fits
    /// (an unknown extension, or a format left out of this build).
    pub fn encoder_for(&self, format: ImageFormat, path: Option<&Path>) -> Result<&Arc<dyn EncoderProvider>> {
        match (format.id(), path) {
            (Some(id), _) => self.encoder_by_id(id).ok_or_else(|| Error::Unsupported(format!("this build has no '{id}' encoder"))),
            (None, None) => self.encoder_by_id("png").ok_or_else(|| Error::Unsupported("this build has no 'png' encoder".into())),
            (None, Some(path)) => extension_of(path)
                .and_then(|ext| self.encoder_for_extension(&ext))
                .ok_or_else(|| Error::Unsupported(format!("no encoder writes files named like '{}'", path.display()))),
        }
    }

    /// The bytes of `image` in the format of the encoder with id `id`
    /// (`"png"`, `"jpeg"`...). `Unsupported` when no encoder has that id.
    pub fn encode(&self, image: &ImageBuf, id: &str, options: &EncodeOptions) -> Result<Vec<u8>> {
        let encoder = self.encoder_by_id(id).ok_or_else(|| Error::Unsupported(format!("no encoder for the format '{id}'")))?;
        let mut out = Vec::new();
        encoder.encode(image, options, &mut out)?;
        Ok(out)
    }

    /// Write `image` to a file, in the format its extension names
    /// (`.png`, `.jpg`...). `Unsupported` when no encoder writes that
    /// extension.
    pub fn save(&self, image: &ImageBuf, path: &Path, options: &EncodeOptions) -> Result<()> {
        let encoder = self.encoder_for(ImageFormat::Auto, Some(path))?;
        let mut out = Vec::new();
        encoder.encode(image, options, &mut out)?;
        std::fs::write(path, out)?;
        Ok(())
    }

    /// True when some decoder lists this path's extension (for filtering
    /// folder listings without opening files).
    pub fn can_open_path(&self, path: &Path) -> bool {
        extension_of(path).is_some_and(|ext| self.decoders.iter().any(|p| p.extensions().contains(&ext.as_str())))
    }

    /// Every decodable extension, sorted, without duplicates.
    pub fn decodable_extensions(&self) -> Vec<&'static str> {
        let mut all: Vec<&'static str> = self.decoders.iter().flat_map(|p| p.extensions().iter().copied()).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The decoders that accept a source, best first: those whose signature
    /// matches (in order), then those that list its extension. Signatures
    /// win, so a PNG named `.jpg` still opens.
    pub fn candidates<'r>(&'r self, source: &Source<'_>) -> Vec<&'r Arc<dyn DecoderProvider>> {
        let header = source.header();
        let mut out: Vec<_> = self.decoders.iter().filter(|p| p.sniff(header)).collect();
        if let Some(ext) = source.extension() {
            for p in &self.decoders {
                if p.extensions().contains(&ext.as_str()) && !out.iter().any(|q| q.id() == p.id()) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// The decoder for a source (the first candidate).
    pub fn decoder_for(&self, source: &Source<'_>) -> Option<&Arc<dyn DecoderProvider>> {
        self.candidates(source).into_iter().next()
    }

    /// Probe a source with the matching decoder.
    pub fn probe(&self, source: &Source<'_>) -> Result<ImageMeta> {
        self.run(source, None, |p| p.probe(source))
    }

    /// Decode a source. If the first candidate says `Unsupported` (a
    /// variant it does not handle), the next candidate is tried. A panic in
    /// a decoder becomes `Error::Corrupt`.
    pub fn decode(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<ImageBuf> {
        options.cancel.check()?;
        self.run(source, options.max_pixels, |p| p.decode(source, options)).map(|img| options.fit(img))
    }

    /// Decode a source keeping 16-bit or float samples when the file has
    /// them; other files come back as `Rgba16` widened from 8 bits.
    pub fn decode_deep(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<DeepImage> {
        options.cancel.check()?;
        self.run(source, options.max_pixels, |p| match p.decode_deep(source, options)? {
            Some(img) => Ok(img),
            None => Ok(DeepImage::from_image(&p.decode(source, options)?)),
        })
    }

    /// The frames of a source, one by one. A still image gives one frame.
    pub fn animation<'a>(&self, source: &Source<'a>, options: &DecodeOptions) -> Result<Box<dyn AnimationDecoder + 'a>> {
        options.cancel.check()?;
        self.run(source, options.max_pixels, |p| match p.decode_animation(source, options)? {
            Some(dec) => Ok(dec),
            None => Ok(Box::new(Still::new(p.decode(source, options)?)) as Box<dyn AnimationDecoder + 'a>),
        })
    }

    /// Decode a still image, or open an animation (a file with more than
    /// one frame) without decoding its frames yet. Players use this: still
    /// images are not copied into a one-frame animation.
    pub fn load<'a>(&self, source: &Source<'a>, options: &DecodeOptions) -> Result<Loaded<'a>> {
        options.cancel.check()?;
        self.run(source, options.max_pixels, |p| match p.decode_animation(source, options)? {
            Some(dec) if dec.frame_count() > 1 => Ok(Loaded::Animated(dec)),
            _ => Ok(Loaded::Still(options.fit(p.decode(source, options)?))),
        })
    }

    /// Decode every frame of a source (one frame for a still image).
    pub fn decode_animated(&self, source: &Source<'_>, options: &DecodeOptions) -> Result<AnimatedImage> {
        let mut dec = self.animation(source, options)?;
        crate::image::with_pixel_limit(options.max_pixels, || crate::util::guard("animation", || AnimatedImage::from_decoder(dec.as_mut(), &options.cancel)))
    }

    fn run<T>(&self, source: &Source<'_>, max_pixels: Option<u64>, f: impl Fn(&dyn DecoderProvider) -> Result<T>) -> Result<T> {
        let mut first_err = None;
        for p in self.candidates(source) {
            match crate::image::with_pixel_limit(max_pixels, || crate::util::guard(p.id(), || f(p.as_ref()))) {
                Err(e @ Error::Unsupported(_)) => {
                    first_err.get_or_insert(e);
                }
                r => return r,
            }
        }
        Err(first_err.unwrap_or_else(|| {
            Error::Unsupported(match source.path() {
                Some(p) => format!("unknown image format: {}", p.display()),
                None => "unknown image format".into(),
            })
        }))
    }
}
