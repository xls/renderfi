//! Colour management: ICC profiles (matrix/TRC: sRGB, Display P3, Adobe
//! RGB and friends) and the PNG colour chunks, converted to sRGB on decode.
//! (Work in progress: the transform is not applied yet.)

use crate::deep::DeepImage;
use crate::image::ImageBuf;
use crate::provider::DecodeOptions;

/// What decoders do with colour profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    /// Convert to sRGB when the file has a profile that is not sRGB.
    #[default]
    Srgb,
    /// Keep the stored values (ignore profiles and gamma).
    Raw,
}

/// The colour space of a file: RGB primaries and transfer curves.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    _p: (),
}

impl Profile {
    /// Parse an ICC profile. `None` for profiles that are not RGB or gray
    /// matrix/TRC profiles (CMYK, LUT-based), or broken ones.
    pub fn from_icc(_data: &[u8]) -> Option<Profile> {
        None
    }
}

/// A conversion to sRGB, built once per image (or animation).
pub struct Transform {
    _t: (),
}

impl Transform {
    /// The conversion from `profile` to sRGB. `None` when there is nothing
    /// to do: no profile, an sRGB profile, or `ColorMode::Raw`.
    pub fn new(_profile: Option<&Profile>, _options: &DecodeOptions) -> Option<Transform> {
        None
    }

    /// Convert an 8-bit image in place.
    pub fn apply(&self, _image: &mut ImageBuf) {}

    /// Convert a deep image in place.
    pub fn apply_deep(&self, _image: &mut DeepImage) {}
}

/// Convert `image` from `profile` to sRGB (see [`Transform::new`]).
pub(crate) fn convert(mut image: ImageBuf, profile: Option<&Profile>, options: &DecodeOptions) -> ImageBuf {
    if let Some(t) = Transform::new(profile, options) {
        t.apply(&mut image);
    }
    image
}
