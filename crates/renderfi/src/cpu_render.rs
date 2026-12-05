//! Drawing a UI on the CPU with fatmap: `Ui::render` and friends. Builds
//! without fatmap (the web, which draws with WebGPU) do not have this file.

use crate::{FrameStats, NodeId, PixelRect, Surface, Ui};
use rf_image::{EncodeOptions, ImageFormat};
use rf_render::FatmapRenderer;
use std::io::{Error as IoError, ErrorKind};
use std::path::Path;
use std::sync::Arc;

/// Where [`Ui::render_to_image`] puts the picture: a file, or bytes in
/// memory. A path converts to `File`, a `&mut Vec<u8>` to `Memory`.
pub enum ImageTarget<'a> {
    File(&'a Path),
    /// The bytes of the file are put in the vector (what it held before is
    /// replaced).
    Memory(&'a mut Vec<u8>),
}

/// Any path: `"shot.png"`, a `&String`, a `&Path`, a `&PathBuf`.
impl<'a, P: AsRef<Path> + ?Sized> From<&'a P> for ImageTarget<'a> {
    fn from(path: &'a P) -> Self {
        ImageTarget::File(path.as_ref())
    }
}

impl<'a> From<&'a mut Vec<u8>> for ImageTarget<'a> {
    fn from(bytes: &'a mut Vec<u8>) -> Self {
        ImageTarget::Memory(bytes)
    }
}

/// What [`Ui::render_to_image`] draws and how it is stored. Start from
/// [`ImageOptions::new`] and change fields:
/// `ImageOptions { format: ImageFormat::Jpeg, ..ImageOptions::new(640, 360) }`.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageOptions {
    /// Logical size the root is laid out in; also the size of the picture
    /// when no `node` is given.
    pub width: u32,
    pub height: u32,
    /// Device pixels per logical pixel (2.0 for HiDPI). 1 by default.
    pub scale: f32,
    /// The file format. `Auto` (the default): from the file's extension,
    /// PNG in memory. The encoders come from [`Ui::decoders`] (the image
    /// registry), so an app can add its own.
    pub format: ImageFormat,
    /// 1 (smallest) to 100 (best), for lossy formats (JPEG). 90 by default.
    pub quality: u8,
    /// Draw only this node and its subtree, with its top left corner at the
    /// picture's; the picture has the size of the node's border box.
    pub node: Option<NodeId>,
    /// The color under the UI, straight alpha 0xAARRGGBB. `None`: the
    /// UI's clear color ([`Ui::set_clear_color`]).
    pub background: Option<u32>,
}

impl ImageOptions {
    /// A picture of `width` x `height` logical pixels at scale 1, in the
    /// format the file name asks for.
    pub fn new(width: u32, height: u32) -> ImageOptions {
        ImageOptions { width, height, scale: 1.0, format: ImageFormat::Auto, quality: 90, node: None, background: None }
    }
}

fn invalid(msg: impl Into<String>) -> IoError {
    IoError::new(ErrorKind::InvalidInput, msg.into())
}

/// How [`Ui`] renders a frame on the CPU.
enum Draw<'a> {
    /// Everything, on the clear color.
    Full(u32),
    /// Everything, over what the target shows.
    Over,
    /// Only what changed since the last frame; the boxes go to the list.
    Changes(u32, &'a mut Vec<PixelRect>),
}

impl Ui {
    /// Update, then render into `target` with the CPU backend (fatmap).
    /// The surface size sets the viewport: `surface size / scale`.
    pub fn render_into(&mut self, target: &mut Surface, scale: f32) -> FrameStats {
        self.render_with(target, scale, Draw::Full(self.clear_color))
    }

    /// Update, then render into `target`, which still shows the frame this
    /// UI rendered into it last: only what changed is drawn (see
    /// `FatmapRenderer::render_changes`). The pixels are the same as after
    /// [`Ui::render_into`]. `damage` gets the boxes that were drawn, in
    /// device pixels: what a window has to show again. Empty: nothing
    /// changed. A window's renderer does this for every frame.
    pub fn render_changes_into(&mut self, target: &mut Surface, scale: f32, damage: &mut Vec<PixelRect>) -> FrameStats {
        self.render_with(target, scale, Draw::Changes(self.clear_color, damage))
    }

    /// Like [`Ui::render_into`], drawn on top of what `target` shows: an
    /// overlay UI (a tool over an app) is drawn after the app's.
    pub fn render_over(&mut self, target: &mut Surface, scale: f32) -> FrameStats {
        self.render_with(target, scale, Draw::Over)
    }

    fn render_with(&mut self, target: &mut Surface, scale: f32, draw: Draw) -> FrameStats {
        let (w, h) = (target.width() as f32 / scale, target.height() as f32 / scale);
        self.set_pixel_scale(scale);
        self.fill_cpu_targets();
        let threads = self.threads;
        let mut renderer = self.renderer.take().unwrap_or_else(|| FatmapRenderer::new(threads));
        let (dl, fonts) = self.prepare_frame(w, h);
        match draw {
            Draw::Full(clear) => renderer.render(dl, fonts, target, scale, clear),
            Draw::Over => renderer.render_over(dl, fonts, target, scale),
            Draw::Changes(clear, damage) => {
                damage.clear();
                damage.extend_from_slice(renderer.render_changes(dl, fonts, target, scale, clear));
            }
        }
        self.frame.stats.render_micros = renderer.stats().micros;
        self.frame.stats.glyphs = renderer.stats().glyphs;
        // what was behind the glass: the next frame follows it
        let glass = renderer.take_glass_stats();
        self.renderer = Some(renderer);
        if !glass.is_empty() {
            self.set_glass_stats(&glass);
        }
        self.frame.stats
    }

    /// The CPU path: draw the waiting render-target lists
    /// (`Ui::render_node_to_target`) into the pixels of their targets now.
    /// `render_into` does this by itself. A host that draws the display
    /// list with its own `FatmapRenderer` (rf-app's render thread) calls
    /// it before `prepare_frame`, on the UI thread: the targets' pixels
    /// are images of the UI.
    pub fn fill_cpu_targets(&mut self) {
        if self.target_jobs.is_empty() {
            return;
        }
        rf_trace::zone!("targets.fill");
        let threads = self.threads;
        let mut renderer = self.renderer.take().unwrap_or_else(|| FatmapRenderer::new(threads));
        self.run_target_jobs(&mut renderer);
        self.renderer = Some(renderer);
    }

    /// Update, then render to a new surface (`width x height` logical pixels).
    /// The surface has at most [`Surface::MAX_SIDE`] pixels on a side: a
    /// larger picture is cut there.
    pub fn render(&mut self, width: u32, height: u32, scale: f32) -> Surface {
        let side = |v: u32| ((v as f32 * scale).round() as u32).clamp(1, Surface::MAX_SIDE);
        let mut s = Surface::new(side(width), side(height));
        self.render_into(&mut s, scale);
        s
    }

    /// Update, render on the CPU, and store the picture as an image file
    /// (a path) or as its bytes (a `&mut Vec<u8>`):
    /// `ui.render_to_image("shot.png", &ImageOptions::new(640, 360))`.
    /// The picture has `width x height` times the scale pixels (for a
    /// node: the node's size times the scale), at most
    /// [`Surface::MAX_SIDE`] (32767) on a side.
    /// Errors: `InvalidInput` for a bad size, scale or node; `Unsupported`
    /// when no encoder writes the format (an unknown extension, or a format
    /// left out of the build); else the error of writing the file.
    pub fn render_to_image<'a>(&mut self, target: impl Into<ImageTarget<'a>>, options: &ImageOptions) -> std::io::Result<FrameStats> {
        let target = target.into();
        let o = options;
        if o.width == 0 || o.height == 0 || o.width > 16384 || o.height > 16384 {
            return Err(invalid(format!("render_to_image: the size {} x {} is not from 1 to 16384", o.width, o.height)));
        }
        if !(o.scale > 0.0 && o.scale <= 8.0) {
            return Err(invalid(format!("render_to_image: the scale {} is not above 0 and at most 8", o.scale)));
        }
        let path = match &target {
            ImageTarget::File(path) => Some(*path),
            ImageTarget::Memory(_) => None,
        };
        // the encoder first: an unknown format fails before anything is drawn
        let encoder = self.image_codecs().encoder_for(o.format, path)?.clone();
        let clear = o.background.unwrap_or(self.clear_color);
        let surface = match o.node {
            None => {
                let (w, h) = (((o.width as f32 * o.scale).round() as u32).max(1), ((o.height as f32 * o.scale).round() as u32).max(1));
                too_large(w, h)?;
                let mut s = Surface::new(w, h);
                self.render_with(&mut s, o.scale, Draw::Full(clear));
                s
            }
            Some(node) => self.render_node_surface(node, o, clear)?,
        };
        let mut bytes = Vec::new();
        encoder.encode(&surface.to_image(), &EncodeOptions { quality: o.quality.clamp(1, 100), lossless: false }, &mut bytes)?;
        match target {
            ImageTarget::File(path) => std::fs::write(path, bytes)?,
            ImageTarget::Memory(out) => *out = bytes,
        }
        Ok(self.frame.stats)
    }

    /// The root laid out at the size of `o`, then `node` and its subtree
    /// drawn alone into a surface of the node's size.
    fn render_node_surface(&mut self, node: NodeId, o: &ImageOptions, clear: u32) -> std::io::Result<Surface> {
        self.set_pixel_scale(o.scale);
        self.update(o.width as f32, o.height as f32);
        self.fill_cpu_targets();
        let r = self.frame.layout(node).map(|l| l.rect).ok_or_else(|| invalid("render_to_image: the node is not in the laid out tree"))?;
        let list = self.node_display_list(node).map_err(|e| invalid(format!("render_to_image: {e}")))?;
        let size = |v: f32| ((v * o.scale).ceil() as u32).max(1);
        too_large(size(r.width), size(r.height))?;
        let mut s = Surface::new(size(r.width), size(r.height));
        let threads = self.threads;
        let mut renderer = self.renderer.take().unwrap_or_else(|| FatmapRenderer::new(threads));
        renderer.render(&list, &self.fonts, &mut s, o.scale, clear);
        self.renderer = Some(renderer);
        Ok(s)
    }

    /// The CPU path: draw the waiting lists into the pixels of their targets.
    pub(crate) fn run_target_jobs(&mut self, renderer: &mut FatmapRenderer) {
        // (a destroyed target has no image any more: nothing to free here)
        for job in std::mem::take(&mut self.target_jobs).into_iter().filter(|j| !j.destroy) {
            let Some(image) = self.images.get(&job.name).filter(|i| i.target_name().is_some()) else { continue };
            // (`create_target` keeps the size inside what a surface can have)
            let (width, height) = (image.width.clamp(1, Surface::MAX_SIDE), image.height.clamp(1, Surface::MAX_SIDE));
            let mut surface = Surface::new(width, height);
            renderer.render(&job.list, &self.fonts, &mut surface, job.scale, job.clear);
            let pixels = surface.rows().flat_map(|row| row[..width as usize].iter().copied()).collect();
            let filled = image.next(width, height, pixels);
            self.images.insert(job.name, Arc::new(filled));
            self.frame.repaint_outside();
        }
    }
}

/// The error for a picture of `w x h` pixels that no surface can hold.
fn too_large(w: u32, h: u32) -> std::io::Result<()> {
    if w > Surface::MAX_SIDE || h > Surface::MAX_SIDE {
        return Err(invalid(format!("render_to_image: the picture is {w} x {h} pixels; the most is {} on a side (use a smaller size or scale)", Surface::MAX_SIDE)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ImageOptions, ImageTarget};
    use crate::{ImageFormat, Ui};
    use std::io::ErrorKind;

    fn ui() -> Ui {
        let mut ui = Ui::with_threads(1);
        let root = ui
            .load_markup(r##"<box style="padding: 10; background-color: #204060"><box id="card" style="width: 30; height: 20; background-color: #ff0000"/></box>"##)
            .unwrap();
        ui.set_root(root).unwrap();
        ui
    }

    #[test]
    fn memory_output_has_the_format_asked_for() {
        let mut ui = ui();
        let mut bytes = Vec::new();
        ui.render_to_image(&mut bytes, &ImageOptions::new(60, 40)).unwrap();
        assert!(bytes.starts_with(&[137, b'P', b'N', b'G']), "Auto in memory is PNG");
        ui.render_to_image(&mut bytes, &ImageOptions { format: ImageFormat::RawRgba8, scale: 2.0, ..ImageOptions::new(60, 40) }).unwrap();
        assert_eq!(bytes.len(), 120 * 80 * 4);
        assert_eq!(&bytes[..4], &[0x20, 0x40, 0x60, 0xFF]);
    }

    #[test]
    fn a_node_alone_and_a_background() {
        let mut ui = ui();
        let card = ui.find("card").unwrap();
        let mut bytes = Vec::new();
        let options = ImageOptions { format: ImageFormat::RawRgba8, node: Some(card), background: Some(0xFF00_FF00), ..ImageOptions::new(200, 100) };
        ui.render_to_image(ImageTarget::Memory(&mut bytes), &options).unwrap();
        assert_eq!(bytes.len(), 30 * 20 * 4);
        assert_eq!(&bytes[..4], &[0xFF, 0, 0, 0xFF]);
    }

    #[test]
    fn unknown_formats_and_bad_sizes_are_errors() {
        let mut ui = ui();
        let path = std::env::temp_dir().join(format!("renderfi-render-image-{}.webp", std::process::id()));
        let e = ui.render_to_image(&path, &ImageOptions::new(10, 10)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Unsupported, "{e}");
        assert!(!path.exists());
        let e = ui.render_to_image(&mut Vec::new(), &ImageOptions::new(0, 10)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidInput);
    }
}
