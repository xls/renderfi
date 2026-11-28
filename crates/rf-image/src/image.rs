//! Decoded pixels, file facts, orientation and errors.

use std::fmt;

/// Result of rf-image functions.
pub type Result<T> = std::result::Result<T, Error>;

/// Largest image side the decoders accept, in pixels.
pub const MAX_DIMENSION: u32 = 65_535;
/// Largest pixel count of one image: 2^30 (4 GiB of 32-bit pixels).
pub const MAX_PIXELS: u64 = 1 << 30;

thread_local! {
    /// The pixel limit of the decode that runs on this thread.
    static PIXEL_LIMIT: std::cell::Cell<u64> = const { std::cell::Cell::new(MAX_PIXELS) };
}

/// The most pixels the decode on this thread may make ([`with_pixel_limit`]).
pub(crate) fn pixel_limit() -> u64 {
    PIXEL_LIMIT.with(|l| l.get())
}

/// Run decoder code with a limit on the pixels of every image and canvas
/// it makes (None: [`MAX_PIXELS`]). The decoders check it before they
/// allocate, so a small file that claims a huge size fails at once with
/// `Error::TooLarge`. [`crate::Registry`] does this for
/// `DecodeOptions::max_pixels`; call it yourself around
/// `AnimationDecoder::next_frame` for frames decoded later. Inside
/// another call the lower of the two limits holds.
pub fn with_pixel_limit<T>(max_pixels: Option<u64>, work: impl FnOnce() -> T) -> T {
    struct Restore(u64);
    impl Drop for Restore {
        fn drop(&mut self) {
            PIXEL_LIMIT.with(|l| l.set(self.0));
        }
    }
    // a call inside another call can make the limit lower, never higher:
    // the outer limit is the caller's promise (an SVG's limit for the
    // pictures inside it holds though the registry sets its own)
    let new = max_pixels.unwrap_or(MAX_PIXELS).min(pixel_limit());
    let _restore = Restore(PIXEL_LIMIT.with(|l| l.replace(new)));
    work()
}

/// A decoded image: premultiplied 0xAARRGGBB pixels, `width * height` of
/// them, rows top to bottom, upright (the `rf_render::Image` layout).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageBuf {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
}

impl ImageBuf {
    /// Wrap pixels. Fails when a side is 0 or too large, or when `pixels`
    /// does not hold exactly `width * height` values.
    pub fn new(width: u32, height: u32, pixels: Vec<u32>) -> Result<ImageBuf> {
        let n = Self::pixel_count(width, height)?;
        if pixels.len() != n {
            return Err(Error::Invalid(format!("{} pixels given for {width} x {height}", pixels.len())));
        }
        Ok(ImageBuf { width, height, pixels })
    }

    /// The pixel count of an image of this size, with the limit checks:
    /// `Corrupt` for a zero side, `TooLarge` above the limits.
    pub fn pixel_count(width: u32, height: u32) -> Result<usize> {
        if width == 0 || height == 0 {
            return Err(Error::Corrupt(format!("empty image: {width} x {height}")));
        }
        let n = width as u64 * height as u64;
        if width > MAX_DIMENSION || height > MAX_DIMENSION || n > pixel_limit() {
            return Err(Error::TooLarge { width, height });
        }
        usize::try_from(n).map_err(|_| Error::TooLarge { width, height })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Premultiplied 0xAARRGGBB, rows top to bottom.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// The pixels, to change in place.
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.pixels
    }

    /// Width, height and pixels, without a copy.
    pub fn into_parts(self) -> (u32, u32, Vec<u32>) {
        (self.width, self.height, self.pixels)
    }

    /// The pixel at (x, y) as straight-alpha [r, g, b, a].
    pub fn rgba(&self, x: u32, y: u32) -> [u8; 4] {
        unpremul(self.pixels[(y * self.width + x) as usize])
    }
}

/// Premultiplied 0xAARRGGBB to straight-alpha [r, g, b, a].
pub(crate) fn unpremul(p: u32) -> [u8; 4] {
    let a = p >> 24;
    let un = |c: u32| (c * 255 + a / 2).checked_div(a).map_or(0, |v| v.min(255) as u8);
    [un((p >> 16) & 255), un((p >> 8) & 255), un(p & 255), a as u8]
}

/// What a file says about itself, read without decoding the pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageMeta {
    /// Width in pixels after the orientation is applied.
    pub width: u32,
    /// Height in pixels after the orientation is applied.
    pub height: u32,
    /// The id of the provider that read the file, for example `"jpeg"`.
    pub format: &'static str,
    /// True when the file has an alpha channel.
    pub has_alpha: bool,
    /// The stored orientation (already applied to `width` and `height`).
    pub orientation: Orientation,
}

/// EXIF orientation. Decoders apply it, so images always come out upright.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    /// Stored upright.
    #[default]
    Normal,
    /// Mirrored left to right.
    FlipH,
    /// Rotated 180 degrees.
    Rotate180,
    /// Mirrored top to bottom.
    FlipV,
    /// Mirrored along the top-left to bottom-right diagonal.
    Transpose,
    /// Rotated 90 degrees clockwise.
    Rotate90,
    /// Mirrored along the top-right to bottom-left diagonal.
    Transverse,
    /// Rotated 270 degrees clockwise.
    Rotate270,
}

impl Orientation {
    /// Map an EXIF orientation value (1 to 8). Other values are `Normal`.
    pub fn from_exif(value: u16) -> Orientation {
        match value {
            2 => Orientation::FlipH,
            3 => Orientation::Rotate180,
            4 => Orientation::FlipV,
            5 => Orientation::Transpose,
            6 => Orientation::Rotate90,
            7 => Orientation::Transverse,
            8 => Orientation::Rotate270,
            _ => Orientation::Normal,
        }
    }

    /// True when applying the orientation swaps width and height.
    pub fn swaps_axes(self) -> bool {
        matches!(self, Orientation::Transpose | Orientation::Rotate90 | Orientation::Transverse | Orientation::Rotate270)
    }

    /// The size of a `w x h` image after this orientation.
    pub fn oriented(self, w: u32, h: u32) -> (u32, u32) {
        if self.swaps_axes() { (h, w) } else { (w, h) }
    }
}

/// Why an image could not be decoded.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No provider accepts the data, or the file uses a feature the
    /// provider does not have.
    Unsupported(String),
    /// The data is recognized but broken or truncated.
    Corrupt(String),
    /// The image is larger than [`MAX_DIMENSION`] or [`MAX_PIXELS`].
    TooLarge { width: u32, height: u32 },
    /// A bad argument (wrong pixel count).
    Invalid(String),
    /// The caller cancelled the work through a [`crate::CancelToken`].
    Cancelled,
    /// The file could not be read.
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unsupported(what) => write!(f, "unsupported: {what}"),
            Error::Corrupt(what) => write!(f, "corrupt data: {what}"),
            Error::TooLarge { width, height } => write!(f, "image too large: {width} x {height}"),
            Error::Invalid(what) => write!(f, "invalid argument: {what}"),
            Error::Cancelled => f.write_str("cancelled"),
            Error::Io(err) => write!(f, "i/o error: {err}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Error {
        Error::Io(err)
    }
}

/// For callers that report I/O errors: `Unsupported` keeps its kind, a bad
/// argument or size is `InvalidInput`, an I/O error stays itself.
impl From<Error> for std::io::Error {
    fn from(err: Error) -> std::io::Error {
        use std::io::ErrorKind;
        match err {
            Error::Io(e) => e,
            Error::Unsupported(_) => std::io::Error::new(ErrorKind::Unsupported, err.to_string()),
            Error::Invalid(_) | Error::TooLarge { .. } | Error::Corrupt(_) => std::io::Error::new(ErrorKind::InvalidInput, err.to_string()),
            Error::Cancelled => std::io::Error::new(ErrorKind::Interrupted, err.to_string()),
        }
    }
}
