//! rf-image: image file decoders and encoders with no dependencies.
//!
//! Each format is a [`DecoderProvider`] (reading) or an [`EncoderProvider`]
//! (writing). A [`Registry`] holds the providers and picks a decoder for a
//! file by its signature first and its extension second, and an encoder by
//! its id or a file extension ([`Registry::encode`], [`Registry::save`]). New formats are new providers; an app can add its own or replace
//! a built-in one (same id).
//!
//! Built-in decoders ([`Registry::standard`]). PNG is always built; each
//! other format has a Cargo feature of the same name (all on by default),
//! so an app can leave out the decoders it does not need:
//!
//! | id | formats |
//! |---|---|
//! | `png` | all colour types and bit depths, palette and tRNS, Adam7, colour chunks (sRGB, iCCP, cHRM, gAMA), 16-bit deep output, APNG animation |
//! | `jpeg` | baseline, extended and progressive, Huffman and arithmetic coding, 8 and 12-bit (12-bit as deep output), lossless (SOF3); any subsampling, restart markers, gray, YCbCr, RGB, CMYK, YCCK; EXIF orientation, ICC profile |
//! | `gif` | GIF87a/89a: LZW, transparency, interlace, every disposal method, loop count, animation |
//! | `bmp` | BMP and DIB: 1 to 32 bits, RLE4/RLE8, bit fields, embedded PNG/JPEG |
//! | `ico` | ICO and CUR (largest entry; PNG or BMP inside) |
//! | `tga` | Truevision TGA (by extension only) |
//! | `qoi` | Quite OK Image |
//! | `psd` | Photoshop PSD/PSB composite image |
//! | `hdr` | Radiance HDR (tone mapped to 8 bits; half floats as deep output) |
//! | `tiff` | baseline TIFF (first image): strips and tiles, none/LZW/PackBits/Deflate, predictors, 1 to 16-bit and float samples, gray, RGB, palette, CMYK, alpha, planar, orientation, ICC; 16-bit as deep output |
//! | `dds` | DirectDraw Surface: uncompressed and float layouts, BC1 to BC7 (BC6H as HDR) |
//! | `webp` | lossless (VP8L) and lossy (VP8) with alpha, animation, ICC profile, EXIF orientation |
//!
//! Built-in encoders: `png` and `rgba8` (raw pixels) always, `jpeg` and
//! `bmp` with their features.
//!
//! Every decoder gives premultiplied 0xAARRGGBB pixels, rows top to bottom,
//! upright (the `rf_render::Image` layout). Malformed files give an
//! [`Error`], never a panic or an out-of-bounds read.
//!
//! Colour profiles are converted to sRGB ([`color`], [`ColorMode`]); HDR
//! data is tone mapped ([`ToneMap`]) or kept with
//! [`Registry::decode_deep`]; animated files give their frames through
//! [`Registry::animation`] and [`AnimatedImage`].
//!
//! The provider design and the TGA, BMP, ICO, PSD, HDR, DDS, EXIF and
//! lossless JPEG decoders are ported from pandite
//! (github.com/xls/pandite, same author, MIT). PNG, JPEG, GIF, WebP, TIFF,
//! BC6H/BC7, inflate and QOI are written for rf-image.

// Shared helpers that only some decoders use are unused when those
// decoders are left out; the linker drops them.
#![cfg_attr(
    not(all(
        feature = "jpeg", feature = "webp", feature = "gif", feature = "tiff", feature = "bmp", feature = "ico",
        feature = "tga", feature = "qoi", feature = "psd", feature = "hdr", feature = "dds"
    )),
    allow(dead_code, unused_imports)
)]

mod anim;
#[cfg(feature = "bmp")]
mod bmp;
#[cfg(feature = "dds")]
mod bptc;
pub mod color;
#[cfg(feature = "dds")]
mod dds;
mod deep;
mod exif;
#[cfg(feature = "gif")]
mod gif;
#[cfg(feature = "hdr")]
mod hdr;
#[cfg(feature = "ico")]
mod ico;
mod image;
pub mod deflate;
pub mod inflate;
#[cfg(feature = "jpeg")]
pub mod jpeg;
#[cfg(feature = "jpeg")]
mod ljpeg;
mod orient;
pub mod png;
mod png_encode;
mod provider;
#[cfg(feature = "psd")]
mod psd;
#[cfg(feature = "qoi")]
mod qoi;
mod raw;
pub mod resize;
#[cfg(feature = "dds")]
mod texture;
#[cfg(feature = "tga")]
mod tga;
#[cfg(feature = "tiff")]
mod tiff;
mod util;
#[cfg(feature = "webp")]
mod webp;

pub use anim::{AnimFrame, AnimatedImage, AnimationDecoder};
pub use color::{ColorMode, Profile};
pub use deep::{DeepFormat, DeepImage, ToneMap, f16_to_f32, f32_to_f16};
pub use image::{Error, ImageBuf, ImageMeta, MAX_DIMENSION, MAX_PIXELS, Orientation, Result, with_pixel_limit};
pub use orient::apply_orientation;
pub use provider::{
    CancelToken, DecodeOptions, DecoderProvider, EncodeOptions, EncoderProvider, ImageFormat, Loaded, Registry, SNIFF_LEN, Source,
    extension_of,
};

/// The built-in encoders. PNG and raw RGBA8 are always built.
pub mod encoders {
    pub use crate::png_encode::PngEncoder;
    pub use crate::raw::RawRgba8Encoder;
    #[cfg(feature = "bmp")]
    pub use crate::bmp::BmpEncoder;
    #[cfg(feature = "jpeg")]
    pub use crate::jpeg::JpegEncoder;
}

/// The built-in decoders, one value per format.
pub mod decoders {
    #[cfg(feature = "bmp")]
    pub use crate::bmp::BmpDecoder;
    #[cfg(feature = "dds")]
    pub use crate::dds::DdsDecoder;
    #[cfg(feature = "gif")]
    pub use crate::gif::GifDecoder;
    #[cfg(feature = "hdr")]
    pub use crate::hdr::HdrDecoder;
    #[cfg(feature = "ico")]
    pub use crate::ico::IcoDecoder;
    #[cfg(feature = "jpeg")]
    pub use crate::jpeg::JpegDecoder;
    pub use crate::png::PngDecoder;
    #[cfg(feature = "psd")]
    pub use crate::psd::PsdDecoder;
    #[cfg(feature = "qoi")]
    pub use crate::qoi::QoiDecoder;
    #[cfg(feature = "tga")]
    pub use crate::tga::TgaDecoder;
    #[cfg(feature = "tiff")]
    pub use crate::tiff::TiffDecoder;
    #[cfg(feature = "webp")]
    pub use crate::webp::WebpDecoder;
}

/// Decode a file in memory with the built-in decoders.
pub fn decode(bytes: &[u8]) -> Result<ImageBuf> {
    Registry::standard().decode(&Source::from_bytes(bytes, None), &DecodeOptions::default())
}
