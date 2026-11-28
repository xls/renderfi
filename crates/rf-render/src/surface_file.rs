//! Image files of a [`Surface`]: the same code for the fatmap surface and
//! the web's, with the encoders of rf-image.

use crate::Surface;
use rf_image::{EncodeOptions, ImageBuf, ImageFormat, Registry};
use std::path::Path;

impl Surface {
    /// A copy of the pixels as an image (premultiplied 0xAARRGGBB, rows top
    /// to bottom), for the encoders of rf-image.
    pub fn to_image(&self) -> ImageBuf {
        let pixels: Vec<u32> = self.rows().flat_map(|row| row.iter().copied()).collect();
        // a surface is never empty or larger than an image may be
        ImageBuf::new(self.width().max(1), self.height().max(1), pixels).expect("a surface fits in an image")
    }

    /// Write the pixels to a file in the format its extension names
    /// (`.png`, `.jpg`, `.bmp`, `.rgba`), with the built-in encoders.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        Registry::standard().save(&self.to_image(), path, &EncodeOptions::default())?;
        Ok(())
    }

    /// The bytes of an image file of the pixels in `format` (`Auto`: PNG).
    pub fn encode(&self, format: ImageFormat) -> std::io::Result<Vec<u8>> {
        let registry = Registry::standard();
        let mut out = Vec::new();
        registry.encoder_for(format, None)?.encode(&self.to_image(), &EncodeOptions::default(), &mut out)?;
        Ok(out)
    }
}
