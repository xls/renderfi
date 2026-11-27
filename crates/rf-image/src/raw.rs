//! Raw pixels as an "encoder": 4 bytes per pixel (R, G, B, A), straight
//! alpha, rows top to bottom, no header. For apps that want the pixels
//! themselves through the same calls that write image files.

use crate::image::{ImageBuf, Result};
use crate::provider::{EncodeOptions, EncoderProvider};
use crate::util;
use std::io::Write;

/// Writes raw RGBA8 pixels (id `rgba8`, extension `.rgba`).
#[derive(Clone, Copy, Debug, Default)]
pub struct RawRgba8Encoder;

impl EncoderProvider for RawRgba8Encoder {
    fn id(&self) -> &'static str {
        "rgba8"
    }
    fn name(&self) -> &'static str {
        "raw RGBA8 pixels"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rgba"]
    }
    fn supports_alpha(&self) -> bool {
        true
    }
    fn has_quality(&self) -> bool {
        false
    }
    fn encode(&self, image: &ImageBuf, _options: &EncodeOptions, out: &mut dyn Write) -> Result<()> {
        out.write_all(&util::to_rgba8(image))?;
        Ok(())
    }
}
