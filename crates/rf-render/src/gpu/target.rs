//! Render targets: textures the GPU backend owns and the UI shows.
//!
//! A display list shows a target with a plain `Cmd::Image` whose image was
//! made by [`Image::target`](crate::Image::target). So the UI side is the
//! same for CPU pixels and for targets: fit, clip and corner radius work as
//! for every image.
//!
//! The builder turns such an image into one [`KIND_TARGET`] instance. Its
//! batch names the target instead of a color page: `color_page` is
//! [`TARGET_PAGE`]` | index` into [`Builder::targets`]. The backend binds the
//! target's texture (with linear filtering) where the color page goes.
//!
//! **Mipmaps.** A target's texture has all mip levels, but only the first
//! one is drawn into. A frame that shows a target smaller than it is
//! ([`Builder::targets_minified`]) needs the smaller levels: the backend
//! makes them on the GPU once after each fill
//! (`TargetTable::fill_shown`), and the instance asks the shader to read
//! them (trilinear filtering). A target shown at its size or larger never
//! pays for this.
//!
//! [`RenderTargets`] is the API every GPU backend offers to make and fill
//! targets. A frame that shows no target pays nothing for any of this.

use super::{Builder, Instance, PageFormat};
use crate::scene3d::Scene3d;
use crate::{DisplayList, Image};
use rf_text::FontCollection;
use std::sync::Arc;

/// A render target's texture, stretched over `rect` (linear filtering).
pub const KIND_TARGET: u32 = 4;

/// Set in `Batch::color_page` when the batch samples a render target. The
/// other bits are the index into [`Builder::targets`]. (`NO_PAGE` has all
/// bits set: test for it first.)
pub const TARGET_PAGE: u32 = 1 << 31;

impl Builder {
    /// The render targets the last frame shows, in the order of first use.
    /// Each image gives the target's name and its size in device pixels.
    pub fn targets(&self) -> &[Arc<Image>] {
        &self.targets
    }

    /// For each of [`targets`](Self::targets): the frame shows the target
    /// smaller than its texture, so the texture's mipmaps must be up to date.
    pub fn targets_minified(&self) -> &[bool] {
        &self.targets_minified
    }

    /// Add the quad that shows the target of `image` in `rect`: device
    /// pixels, or local pixels when `local` is `KIND_LOCAL` (else 0).
    /// `tint` is white with the opacity as alpha.
    pub(super) fn push_target(&mut self, image: &Arc<Image>, rect: [f32; 4], local: u32, tint: u32) {
        self.keep.passing();
        let name = image.target_name();
        let index = match self.targets.iter().position(|t| t.target_name() == name) {
            Some(i) => i,
            None => {
                self.targets.push(image.clone());
                self.targets_minified.push(false);
                self.targets.len() - 1
            }
        };
        // the size on screen: the transform's axes say how much it scales
        let (mut width, mut height) = (rect[2] - rect[0], rect[3] - rect[1]);
        if local != 0 {
            let (sx, sy) = self.clips[self.top().0].scale_at((rect[0] + rect[2]) * 0.5, (rect[1] + rect[3]) * 0.5);
            (width, height) = (width * sx, height * sy);
        }
        // more than a rounding error smaller
        let minified = image.width as f32 > width + 1.0 || image.height as f32 > height + 1.0;
        let instance = Instance { rect, radius: if minified { 1.0 } else { 0.0 }, color0: tint, kind: KIND_TARGET | local, ..Instance::default() };
        if self.push(instance, Some((PageFormat::Bgra8, TARGET_PAGE | index as u32))) {
            self.targets_minified[index] |= minified;
        }
    }
}

/// The size in device pixels at which a frame shows an image whose box is
/// `width x height` at `x, y` (logical pixels, in the window), at `scale`
/// device pixels per logical pixel. The GPU rounds the box's edges to
/// whole pixels, so this is the distance between the rounded edges.
///
/// A render target of this size is shown 1:1, one texel per pixel: sharp.
/// Make the target of a 3D view this size, from the box of its node
/// (`Ui::layout(node).content`) and the window's scale, and make it again
/// when either changes. A target of `width x height` would be stretched
/// to `scale` times its size (blurred on a display at 125, 150 or 200 %),
/// and `(width * scale).round()` is one pixel off at some places, which
/// stretches the whole picture by one pixel.
pub fn shown_size(x: f32, y: f32, width: f32, height: f32, scale: f32) -> (u32, u32) {
    let r = super::device_rect(&crate::Rect::new(x, y, width, height), (0.0, 0.0), scale).map(f32::round);
    ((r[2] - r[0]).max(1.0) as u32, (r[3] - r[1]).max(1.0) as u32)
}

/// App code that fills a render target. `P` is the backend's pass type: its
/// native handles (see [`RenderTargets::Pass`]).
pub type TargetRenderer<P> = Box<dyn FnMut(&P) + Send>;

/// What the UI asks the renderer to do with a render target: draw a display
/// list into it (`Ui::render_node_to_target`), or free it
/// (`Ui::destroy_target`). A GPU app gives each job to
/// [`RenderTargets::run_target_job`]: that one call is all a target of the
/// UI needs from the app.
#[derive(Clone, Debug)]
pub struct TargetJob {
    /// Name of the target.
    pub name: String,
    /// Size of the target in device pixels.
    pub width: u32,
    pub height: u32,
    pub list: DisplayList,
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// Background, straight alpha 0xAARRGGBB.
    pub clear: u32,
    /// The UI destroyed the target: free its texture. Nothing is drawn.
    pub destroy: bool,
}

impl TargetJob {
    /// The job that frees the texture of the target `name`.
    pub fn destroy(name: &str) -> TargetJob {
        TargetJob { name: name.to_string(), width: 0, height: 0, list: DisplayList::new(), scale: 1.0, clear: 0, destroy: true }
    }
}

/// Pixels of a render target, read back from the GPU
/// ([`RenderTargets::take_target_pixels`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TargetPixels {
    /// What [`RenderTargets::request_target_pixels`] returned.
    pub ticket: u64,
    /// The target's name.
    pub name: String,
    /// x, y, width, height in the target's pixels: the rectangle that was
    /// asked for, cut to the target. All zero (and no pixels) when the
    /// target was destroyed or never had content.
    pub rect: [u32; 4],
    /// Straight alpha 0xAARRGGBB, `width * height` of them, rows top to
    /// bottom.
    pub pixels: Vec<u32>,
}

/// Render targets of a GPU backend. A target is a named texture, sized in
/// device pixels, that `Cmd::Image` shows (see the module text).
///
/// Ways to fill a target:
/// - [`render_to_target`](Self::render_to_target): draw a display list into
///   it now (thumbnails, cached UI, effects);
/// - [`set_target_scene`](Self::set_target_scene): the backend's built-in 3D
///   pipeline draws a [`Scene3d`];
/// - [`set_target_renderer`](Self::set_target_renderer): app code draws with
///   the native API (bring your own engine).
///
/// Scenes and custom renderers run only in frames where the target is
/// **dirty** and shown, inside the frame's command buffer and before the UI
/// pass. A frame with no dirty target does no target work.
pub trait RenderTargets {
    type Error: std::fmt::Debug;
    /// What a custom renderer gets: the native handles of this backend
    /// (device, command buffer, image, size, frame index).
    type Pass;

    /// Make the target, or give it a new size (its content is lost and it
    /// becomes dirty). The same size again does nothing. A backend also does
    /// this by itself for every target a frame shows, from the image's size.
    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Self::Error>;

    /// Free the target's texture and forget its scene and renderer. For a
    /// target the UI made, `Ui::destroy_target` is enough: its job comes
    /// here through [`run_target_job`](Self::run_target_job).
    fn destroy_target(&mut self, name: &str);

    /// Size of the target's texture in device pixels.
    fn target_size(&self, name: &str) -> Option<(u32, u32)>;

    /// The target's scene or custom renderer must draw again in the next
    /// frame that shows it.
    fn mark_target_dirty(&mut self, name: &str);

    /// Draw `list` into the target now. `scale` = device pixels per logical
    /// pixel; `clear` is straight alpha 0xAARRGGBB. The target must exist.
    fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Self::Error>;

    /// Do what the UI asked for: make the job's target if it is missing or
    /// has another size and draw the job's list into it now, or free the
    /// target the UI destroyed.
    fn run_target_job(&mut self, job: &TargetJob, fonts: &FontCollection) -> Result<(), Self::Error> {
        if job.destroy {
            self.destroy_target(&job.name);
            return Ok(());
        }
        self.create_target(&job.name, job.width, job.height)?;
        self.render_to_target(&job.name, &job.list, fonts, job.scale, job.clear)
    }

    /// Fill the target with a 3D scene (antialiased, depth tested). Marks the
    /// target dirty. The target may be made later.
    fn set_target_scene(&mut self, name: &str, scene: Scene3d);

    /// Fill the target with app code. `renderer` is called in each frame that
    /// shows the target while it is dirty. `None` removes it.
    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer<Self::Pass>>);

    /// Ask for the pixels of a part of a target (`rect` is x, y, width,
    /// height in its pixels; it is cut to the target). For picking: draw
    /// ids as colors into a target (`Scene3d::samples` = 1) and read the
    /// pixel under the pointer.
    ///
    /// The call does not wait. The next frame the renderer draws (of any
    /// kind) first fills the target if it is dirty, also when the frame
    /// does not show it, and then copies the pixels. They arrive through
    /// [`take_target_pixels`](Self::take_target_pixels) when the GPU has
    /// finished that frame. The target must exist (`create_target`).
    ///
    /// Returns a ticket that names the answer. `None`: this backend cannot
    /// read targets back (the default), or there is no such target. Then
    /// draw the scene on the CPU (`Soft3d`) to pick.
    fn request_target_pixels(&mut self, _name: &str, _rect: [u32; 4]) -> Option<u64> {
        None
    }

    /// The reads that are done, oldest first. It does not wait: call it
    /// once per frame. Every ticket gets one answer (see
    /// [`TargetPixels::rect`] for a target that is gone).
    fn take_target_pixels(&mut self) -> Vec<TargetPixels> {
        Vec::new()
    }
}
