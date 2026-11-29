//! Image previews: the picture that a `src="..."` or `url(...)` names,
//! found and loaded the way the app does it, with its size and format,
//! or with the reason it cannot be shown.

use renderfi::Ui;

/// The smallest and the largest side a preview is drawn with. A small
/// icon is drawn larger by a whole factor (its pixels stay sharp), a big
/// picture is drawn smaller.
pub const MIN_SIDE: f32 = 48.0;
pub const MAX_SIDE: f32 = 256.0;

/// The name the previewed file is loaded under when the UI does not have
/// the picture yet (one name: the next preview replaces it).
pub const PREVIEW_IMAGE: &str = "rf-complete:preview";

/// A picture for a hover tooltip.
#[derive(Clone, Debug, PartialEq)]
pub struct ImagePreview {
    /// The name or path as the text has it.
    pub src: String,
    /// What to draw: the name of an image of the UI, or for `vector` the
    /// name or source of an SVG. Empty when there is an `error`.
    pub image: String,
    pub vector: bool,
    /// The size of the picture in pixels (for an SVG: its own size).
    pub width: u32,
    pub height: u32,
    /// The size to draw it at.
    pub draw: (f32, f32),
    /// `PNG`, `JPEG`, `SVG`...
    pub format: String,
    /// Why there is no picture: the file is missing, or cannot be read.
    pub error: Option<String>,
}

impl ImagePreview {
    /// The line under the picture: `64 x 64 px, PNG`, or the error.
    pub fn caption(&self) -> String {
        match &self.error {
            Some(e) => e.clone(),
            None => format!("{} x {} px, {}", self.width, self.height, self.format),
        }
    }
}

/// The size to draw a `w` by `h` picture at: between [`MIN_SIDE`] and
/// [`MAX_SIDE`] on its longer side, with its shape kept.
pub fn fit(w: f32, h: f32) -> (f32, f32) {
    let long = w.max(h);
    if long <= 0.0 {
        return (MIN_SIDE, MIN_SIDE);
    }
    let k = if long > MAX_SIDE {
        MAX_SIDE / long
    } else if long < MIN_SIDE {
        // a whole factor keeps the pixels of an icon sharp
        (MIN_SIDE / long).ceil().min((MAX_SIDE / long).floor().max(1.0))
    } else {
        1.0
    };
    ((w * k).max(1.0).round(), (h * k).max(1.0).round())
}

/// The format of an image file, from its first bytes (and its name).
pub fn format_of(bytes: &[u8], path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let text_start = || String::from_utf8_lossy(&bytes[..bytes.len().min(256)]).trim_start().to_ascii_lowercase();
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => "PNG",
        [0xFF, 0xD8, 0xFF, ..] => "JPEG",
        [b'G', b'I', b'F', b'8', ..] => "GIF",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "WebP",
        [b'B', b'M', ..] if ext == "bmp" || ext.is_empty() => "BMP",
        [b'q', b'o', b'i', b'f', ..] => "QOI",
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => "TIFF",
        [b'D', b'D', b'S', b' ', ..] => "DDS",
        [b'8', b'B', b'P', b'S', ..] => "PSD",
        [b'#', b'?', ..] => "HDR",
        [0, 0, 1, 0, ..] => "ICO",
        _ if ext == "svg" || text_start().starts_with("<svg") || (text_start().starts_with("<?xml") && text_start().contains("<svg")) => "SVG",
        _ if ext == "tga" => "TGA",
        _ => "image",
    }
}

/// The preview of the picture `src`: an SVG the UI has under that name
/// (`Ui::add_svg`, the icons of the widgets), an image it has (`set_image`,
/// a loaded image, a file an `<image>` shows), or a file of the assets.
/// A file the UI does not show yet is decoded with the UI's own decoders
/// and kept as [`PREVIEW_IMAGE`].
pub fn image_preview(ui: &mut Ui, src: &str) -> ImagePreview {
    let src = src.trim();
    let mut out = ImagePreview { src: src.to_string(), image: String::new(), vector: false, width: 0, height: 0, draw: (0.0, 0.0), format: String::new(), error: None };
    let vector = |mut out: ImagePreview, image: &str, (w, h): (f32, f32)| {
        out.image = image.to_string();
        out.vector = true;
        (out.width, out.height) = (w.round() as u32, h.round() as u32);
        out.draw = fit(w, h);
        out.format = "SVG".into();
        out
    };
    if let Ok(size) = ui.svg_size(src) {
        return vector(out, src, size);
    }
    let bytes = ui.read_asset(src);
    if let Some((w, h)) = ui.image_size(src) {
        out.image = src.to_string();
        (out.width, out.height) = (w, h);
        out.draw = fit(w as f32, h as f32);
        out.format = bytes.as_deref().map_or("image", |b| format_of(b, src)).to_string();
        return out;
    }
    let Some(bytes) = bytes else {
        out.error = Some(if ui.has_assets() { format!("{src}: no such file in the assets") } else { format!("{src}: no image has this name, and the app has no asset folder") });
        return out;
    };
    let format = format_of(&bytes, src);
    if format == "SVG" {
        let name = format!("{PREVIEW_IMAGE}.svg");
        return match ui.add_svg(&name, &String::from_utf8_lossy(&bytes)).map_err(|e| e.message).and_then(|()| ui.svg_size(&name)) {
            Ok(size) => vector(out, &name, size),
            Err(e) => {
                out.error = Some(format!("{src}: the SVG cannot be read: {e}"));
                out
            }
        };
    }
    match ui.load_image(PREVIEW_IMAGE, &bytes) {
        Ok(()) => {
            let (w, h) = ui.image_size(PREVIEW_IMAGE).unwrap_or((0, 0));
            out.image = PREVIEW_IMAGE.to_string();
            (out.width, out.height) = (w, h);
            out.draw = fit(w as f32, h as f32);
            out.format = format.to_string();
        }
        Err(e) => out.error = Some(format!("{src}: the picture cannot be read: {e}")),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_stay_between_the_limits() {
        assert_eq!(fit(16.0, 16.0), (48.0, 48.0), "a small icon grows by a whole factor");
        assert_eq!(fit(20.0, 10.0), (60.0, 30.0));
        assert_eq!(fit(64.0, 48.0), (64.0, 48.0), "a middle size stays");
        assert_eq!(fit(1024.0, 512.0), (256.0, 128.0), "a big picture shrinks");
        assert_eq!(fit(4000.0, 10.0), (256.0, 1.0));
        assert_eq!(fit(0.0, 0.0), (48.0, 48.0));
    }

    #[test]
    fn formats_by_their_first_bytes() {
        assert_eq!(format_of(b"\x89PNG\r\n\x1a\n", "a"), "PNG");
        assert_eq!(format_of(&[0xFF, 0xD8, 0xFF, 0xE0], "a.bin"), "JPEG");
        assert_eq!(format_of(b"GIF89a", ""), "GIF");
        assert_eq!(format_of(b"RIFF\0\0\0\0WEBPVP8 ", ""), "WebP");
        assert_eq!(format_of(b"  <svg xmlns='x'/>", "icon"), "SVG");
        assert_eq!(format_of(b"<?xml version='1.0'?><svg/>", "icon"), "SVG");
        assert_eq!(format_of(b"\0\0\0\0", "x.tga"), "TGA");
        assert_eq!(format_of(b"??", "x"), "image");
    }
}
