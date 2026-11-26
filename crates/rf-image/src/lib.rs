//! rf-image: image file decoders with no dependencies.
//!
//! Each format is a [`DecoderProvider`]. A [`Registry`] holds the providers
//! and picks one for a file by its signature first and its extension
//! second. New formats are new providers; an app can add its own or replace
//! a built-in one (same id).
//!
//! Built-in decoders ([`Registry::standard`]):
//!
//! | id | formats |
//! |---|---|
//! | `png` | all colour types and bit depths, palette and tRNS, Adam7; 16-bit reduced to 8; gamma ignored |
//! | `jpeg` | baseline, extended and progressive Huffman, lossless (SOF3); any subsampling, restart markers, gray, YCbCr, RGB, CMYK, YCCK; EXIF orientation |
//! | `bmp` | BMP and DIB: 1 to 32 bits, RLE4/RLE8, bit fields, embedded PNG/JPEG |
//! | `ico` | ICO and CUR (largest entry; PNG or BMP inside) |
//! | `tga` | Truevision TGA (by extension only) |
//! | `qoi` | Quite OK Image |
//! | `psd` | Photoshop PSD/PSB composite image |
//! | `hdr` | Radiance HDR (tone mapped to 8 bits) |
//! | `tiff` | baseline TIFF (first image): strips and tiles, none/LZW/PackBits/Deflate, predictors, 1 to 16-bit and float samples, gray, RGB, palette, CMYK, alpha, planar, orientation, ICC; 16-bit as deep output |
//! | `dds` | DirectDraw Surface: uncompressed and float layouts, BC1 to BC7 (BC6H as HDR) |
//! | `webp` | lossless (VP8L) and lossy (VP8) with alpha, animation, ICC profile, EXIF orientation |
//!
//! Every decoder gives premultiplied 0xAARRGGBB pixels, rows top to bottom,
//! upright (the `rf_render::Image` layout). Malformed files give an
//! [`Error`], never a panic or an out-of-bounds read.
//!
//! The provider design and the TGA, BMP, ICO, PSD, HDR, DDS, EXIF and
//! lossless JPEG decoders are ported from pandite
//! (github.com/xls/pandite, same author, MIT). PNG, JPEG, inflate and QOI
//! are written for rf-image.

mod anim;
mod bmp;
mod bptc;
pub mod color;
mod dds;
mod deep;
mod exif;
mod gif;
mod hdr;
mod ico;
mod image;
pub mod inflate;
pub mod jpeg;
mod ljpeg;
mod orient;
pub mod png;
mod provider;
mod psd;
mod qoi;
mod texture;
mod tga;
mod tiff;
mod util;
mod webp;

pub use anim::{AnimFrame, AnimatedImage, AnimationDecoder};
pub use color::{ColorMode, Profile};
pub use deep::{DeepFormat, DeepImage, ToneMap, f16_to_f32, f32_to_f16};
pub use image::{Error, ImageBuf, ImageMeta, MAX_DIMENSION, MAX_PIXELS, Orientation, Result};
pub use orient::apply_orientation;
pub use provider::{
    CancelToken, DecodeOptions, DecoderProvider, EncodeOptions, EncoderProvider, Loaded, Registry, SNIFF_LEN, Source,
    extension_of,
};

/// The built-in encoders.
pub mod encoders {
    pub use crate::bmp::BmpEncoder;
}

/// The built-in decoders, one value per format.
pub mod decoders {
    pub use crate::bmp::BmpDecoder;
    pub use crate::dds::DdsDecoder;
    pub use crate::gif::GifDecoder;
    pub use crate::hdr::HdrDecoder;
    pub use crate::ico::IcoDecoder;
    pub use crate::jpeg::JpegDecoder;
    pub use crate::png::PngDecoder;
    pub use crate::psd::PsdDecoder;
    pub use crate::qoi::QoiDecoder;
    pub use crate::tga::TgaDecoder;
    pub use crate::tiff::TiffDecoder;
    pub use crate::webp::WebpDecoder;
}

/// Decode a file in memory with the built-in decoders.
pub fn decode(bytes: &[u8]) -> Result<ImageBuf> {
    Registry::standard().decode(&Source::from_bytes(bytes, None), &DecodeOptions::default())
}
