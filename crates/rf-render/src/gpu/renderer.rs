//! [`GpuRenderer`]: the frame code of every GPU backend, over a [`Device`].
//!
//! A frame, in order (`record`):
//! 1. The builder makes the frame from the display list (and a tool's
//!    overlay on top).
//! 2. The pipelines the frame needs, the pool textures of its effect
//!    layers, and the textures of the render targets it shows are made.
//! 3. The commands: the changed atlas regions go to the page textures; the
//!    dirty render targets the frame shows are filled (scene or custom
//!    renderer) and get their mipmaps when they are shown smaller; the
//!    waiting reads of target pixels are copied; the instances and clips
//!    are written; then the steps of the frame run: render passes into
//!    pool textures and copies between them (effect layers), and the pass
//!    into the frame's attachment. Without effect layers there is one
//!    step: all batches into the attachment.
//! 4. The frame goes to the GPU: submitted (offscreen and target frames)
//!    or presented to a window.
//!
//! # Work that follows the change
//!
//! The builder keeps the instances of the parts of the display list that
//! did not change, and says what changed since the frame before
//! (`keep.rs`). The renderer uses that in two ways. Both give the same
//! pixels as a frame drawn in full.
//!
//! - **Buffers.** The instance and clip buffers of a slot stay as the
//!   slot's last frame wrote them. A frame writes only the bytes that
//!   changed since (`Device::write_frame_part`).
//! - **Pixels.** A window image (or the offscreen image) keeps the picture
//!   of the last frame drawn into it, when the device says so
//!   (`Device::retained`). A frame then draws only the damage: the pixels
//!   that changed since that image was drawn. The pass keeps the image,
//!   and for each box of damage it clears the box and draws the batches
//!   that can touch it, with the scissor at the box. A swapchain has
//!   several images: each one gets the damage of all frames since it was
//!   drawn. The damage of the frame against the frame shown before goes to
//!   the window system (`Device::present_damage`).
//!
//! A frame draws everything when nothing is known about the image: the
//! first frame, a new size, scale or clear color, after a frame for
//! another surface (a render target), and whenever the builder says that
//! all of the target is damaged. `RF_GPU_RETAIN=0` turns all of it off.
//!
//! The backend crates name the renderer of their device:
//! `rf_vulkan::VulkanRenderer` is `GpuRenderer<rf_vulkan::VulkanDevice>`.

use super::device::{CopySource, Device, PassTarget, PresentHook};
use super::{
    BuildStats, Builder, FRAMES_IN_FLIGHT, FillJob, FrameRing, FrameStats, LayerTextures, MAX_PAGE_TEXTURES, PageFormat, PageRef, PageUpload, PipelineKind,
    ReadSource, RenderTargets, Step, TargetFill, TargetPixels, TargetReads, TargetRenderer, TargetTable, TargetWork, as_bytes, clear_color, draws,
    pipelines_needed, plan_uploads, read_back, straight_pixels,
};
use super::keep::Changed;
use crate::damage::{PixelRect, add_rect, separate};
use crate::scene3d::Scene3d;
use crate::{DisplayList, Overlay, Surface};
use rf_text::FontCollection;
use rf_util::time::Instant;

/// How many buffers of finished target reads are kept for later reads.
const KEEP_READ_BUFFERS: usize = 4;

/// The renderer of a GPU backend: the shared frame code and state over the
/// device `D` (see the module text).
pub struct GpuRenderer<D: Device> {
    device: D,
    pub(super) builder: Builder,
    /// Picks the slot of each new frame.
    ring: FrameRing,
    /// Scratch list: where the changed atlas regions go.
    uploads: Vec<PageUpload>,
    /// The texture of each atlas page, by page index, and its format and size.
    pages: Vec<D::Texture>,
    page_formats: Vec<(PageFormat, u32)>,
    /// `BuildStats::atlas_resets` at the last upload.
    atlas_resets: usize,
    /// The pool textures of effect layers.
    layers: LayerTextures<D::Texture>,
    pub(super) targets: TargetTable<D::TargetTexture, D::TargetPass>,
    /// What binds each target the current frame shows, by index into
    /// `Builder::targets`.
    frame_bindings: Vec<D::Binding>,
    /// Pixels of targets on their way back to the app.
    pub(super) reads: TargetReads<D::ReadBuffer>,
    /// Buffers of finished reads, to use again (a few at most).
    read_buffers: Vec<D::ReadBuffer>,
    /// Gets the pixels of offscreen frames.
    offscreen_read: Option<D::ReadBuffer>,
    /// The numbers of the glass of frames on the GPU (`Frame::glass_stats`),
    /// as reads of one row each, and the names of the glass of each read
    /// (by ticket).
    glass_reads: TargetReads<D::ReadBuffer>,
    glass_keys: Vec<(u64, Vec<u64>)>,
    glass_ticket: u64,
    /// What the images and buffers still hold of earlier frames.
    kept: Kept,
    stats: FrameStats,
}

/// What is known about the pictures and buffers of earlier frames (see the
/// module text).
#[derive(Default)]
struct Kept {
    /// The surface and the view (size, scale, clear color) the builder's
    /// last frame was drawn for. `None`: for something that keeps no
    /// picture.
    last: Option<(u64, (u32, u32), u32, u32)>,
    /// For each image of that surface: the pixels that changed since it
    /// was drawn. `None`: all of them, or nothing is known.
    images: Vec<Option<Vec<PixelRect>>>,
    /// For each slot: the instances and clip entries that changed since
    /// its buffers were written. `None`: all of them.
    slots: [Option<Changed>; FRAMES_IN_FLIGHT],
}

impl Kept {
    /// Nothing is known any more: the next frames draw and write everything.
    fn forget(&mut self) {
        self.last = None;
        self.images.clear();
        self.slots = [None; FRAMES_IN_FLIGHT];
    }
}

/// What the commands of a frame were (`GpuRenderer::record_commands`).
struct Recorded {
    /// Bytes of atlas texels uploaded.
    atlas_bytes: usize,
    /// Render targets filled.
    target_fills: usize,
    /// Bytes of instances and clips written.
    written: usize,
    counts: Counts,
}

/// The calls of a frame's steps: see `FrameStats` for each.
#[derive(Default)]
struct Counts {
    draws: usize,
    passes: usize,
    pipelines: usize,
    textures: usize,
    copies: usize,
}

/// The union of two ranges (`start..end`; empty when `start >= end`).
fn join(a: (u32, u32), b: (u32, u32)) -> (u32, u32) {
    (a.0.min(b.0), a.1.max(b.1))
}

// SAFETY: see the safety text of `Device`: its objects may move between
// threads, and all use goes through `&mut self`.
unsafe impl<D: Device> Send for GpuRenderer<D> {}

/// Bytes from one row to the next in a read buffer of `width` pixels.
fn read_pitch<D: Device>(width: u32) -> usize {
    (width as usize * 4).next_multiple_of(D::READ_ROW_ALIGN)
}

impl<D: Device> GpuRenderer<D> {
    /// Make the device and the renderer. Needs no window.
    pub fn new(options: &D::Options) -> Result<Self, D::Error> {
        let device = D::new(options)?;
        Ok(Self::with_device(device, options))
    }

    /// Another renderer on the same GPU, for another window: it has its
    /// own glyph atlas, frames and render targets, and shares the device
    /// and its queue. Use it from the same thread.
    pub fn share_device(&self, options: &D::Options) -> Result<Self, D::Error> {
        let _scope = self.device.scope();
        Ok(Self::with_device(self.device.share(options)?, options))
    }

    fn with_device(device: D, options: &D::Options) -> Self {
        // The device profile and its budgets: from the memory of the GPU
        // and of the machine, unless the app or the environment set them.
        let builder = D::builder_options(options);
        let system = rf_util::mem::physical_memory();
        let settings = super::ProfileSettings::resolve(&builder, device.memory(), system);
        if rf_util::env::on("RF_RENDER_LOG") {
            let mb = |bytes: Option<u64>| bytes.map_or("not known".to_string(), |m| format!("{} MB", m >> 20));
            eprintln!("[gpu] {}: GPU memory {}, memory of the machine {}, pages of {} px", device.name(), mb(device.memory()), mb(system), builder.page_size);
            eprintln!("[gpu] {}", settings.describe());
        }
        GpuRenderer {
            device,
            builder: Builder::with_settings(builder, settings),
            ring: FrameRing::default(),
            uploads: Vec::new(),
            pages: Vec::new(),
            page_formats: Vec::new(),
            atlas_resets: 0,
            layers: LayerTextures::default(),
            targets: TargetTable::default(),
            frame_bindings: Vec::new(),
            reads: TargetReads::default(),
            read_buffers: Vec::new(),
            offscreen_read: None,
            glass_reads: TargetReads::default(),
            glass_keys: Vec::new(),
            glass_ticket: 0,
            kept: Kept::default(),
            stats: FrameStats::default(),
        }
    }

    /// The device profile this renderer chose when it was made (see
    /// `profile.rs` and docs/device-profiles.md).
    pub fn device_profile(&self) -> super::DeviceProfile {
        self.builder.settings().profile
    }

    /// The budgets and the quality this renderer works with: the
    /// profile's, with what the app and the environment set.
    pub fn profile_settings(&self) -> super::ProfileSettings {
        self.builder.settings()
    }

    /// Keep nothing from frame to frame (`false`): every frame is built,
    /// written and drawn in full. The pictures are the same either way;
    /// this is for comparing the two, and for finding out whether a wrong
    /// picture comes from something kept.
    pub fn set_keep(&mut self, on: bool) {
        self.builder.set_keep(on);
        self.kept.forget();
    }

    /// Draw a shadow under its box as strips around a hole (on by
    /// default) or as one quad. The picture is the same; this is for
    /// comparing the two (`Builder::set_shadow_holes`).
    pub fn set_shadow_holes(&mut self, on: bool) {
        self.builder.set_shadow_holes(on);
        self.kept.forget();
    }

    /// Draw a rectangle that covers the target as the clear color (on by
    /// default), or as a rectangle. The picture is the same; this is for
    /// comparing the two (`Builder::set_background_clears`).
    pub fn set_background_clears(&mut self, on: bool) {
        self.builder.set_background_clears(on);
        self.kept.forget();
    }

    /// Make one pass of passes that can be one (on by default), or keep
    /// them apart. The picture is the same; this is for comparing the two
    /// (`Builder::set_merge_passes`).
    pub fn set_merge_passes(&mut self, on: bool) {
        self.builder.set_merge_passes(on);
        self.kept.forget();
    }

    /// Draw small layers that are not kept into sheets (on by default),
    /// or give each a texture and a pass. The picture is the same; this
    /// is for comparing the two (`Builder::set_layer_sheets`).
    pub fn set_layer_sheets(&mut self, on: bool) {
        self.builder.set_layer_sheets(on);
        self.kept.forget();
    }

    /// Draw only the part that can show of a large layer inside a
    /// transform (on by default), or all of it. This is for comparing
    /// the two (`Builder::set_layer_parts`).
    pub fn set_layer_parts(&mut self, on: bool) {
        self.builder.set_layer_parts(on);
        self.kept.forget();
    }

    /// Cut large pictures into small tiles in small atlas pages (on by
    /// default), or keep each in one tile as large as a page. This is for
    /// comparing the two (`Builder::set_picture_tiles`).
    pub fn set_picture_tiles(&mut self, on: bool) {
        self.builder.set_picture_tiles(on);
        self.kept.forget();
    }

    /// Keep a picture that is shown at twice its size or more in a large
    /// box at its own size, stretched by the shader (on by default), or
    /// scale it to the box on the CPU. This is for comparing the two
    /// (`Builder::set_stretched_pictures`).
    pub fn set_stretched_pictures(&mut self, on: bool) {
        self.builder.set_stretched_pictures(on);
        self.kept.forget();
    }

    /// The device, for what only its API has.
    pub fn device(&self) -> &D {
        &self.device
    }

    pub fn device_mut(&mut self) -> &mut D {
        &mut self.device
    }

    /// Name of the GPU in use.
    pub fn device_name(&self) -> &str {
        self.device.name()
    }

    /// True when LCD text is drawn as such (on opaque targets): the GPU has
    /// dual-source blending and it was not turned off. Otherwise it is
    /// drawn with gray smoothing.
    pub fn lcd_text(&self) -> bool {
        self.device.lcd()
    }

    /// True when the API's validation or debug layer is on.
    pub fn validation_enabled(&self) -> bool {
        self.device.validation()
    }

    /// Numbers of the last frame.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// What the last frame cost in textures and pixels: uploads, pictures
    /// made and made again, pictures that waited, pages cleared, the size
    /// of the atlas, the pixels drawn. Read it after each frame.
    pub fn render_stats(&self) -> super::RenderStats {
        self.stats.render()
    }

    /// How many pixels the quads of the last frame cover (overdraw). A
    /// measurement that reads every instance: for a test or a tool, not
    /// for every frame.
    pub fn coverage(&self) -> super::Coverage {
        self.builder.coverage()
    }

    /// The CPU-side numbers of the last frame.
    pub fn build_stats(&self) -> BuildStats {
        self.stats.build
    }

    /// How GPU work is timed for the profiler (rf-trace) while tracing is
    /// on: `None` when the GPU has no timestamps, `Some(true)` when GPU
    /// times are mapped to the CPU clock by a comparison of the clocks,
    /// `Some(false)` when each frame is placed at its submit time.
    pub fn gpu_timing(&self) -> Option<bool> {
        self.device.gpu_timing()
    }

    /// Make all GPU work of this renderer a tool's: it draws a tool's own
    /// window (the profiler's). Its GPU time then goes to the lane "GPU
    /// tools" and never counts as the app's.
    pub fn set_tool_timing(&mut self, on: bool) {
        self.device.set_tool_timing(on);
    }

    /// Read the GPU times of finished frames now (it never waits). Each new
    /// frame does this itself; call it when no frame follows.
    pub fn collect_gpu_timing(&mut self) {
        self.device.collect_timing();
    }

    /// Wait until the GPU has drawn every frame given to it so far.
    pub fn wait_idle(&mut self) {
        self.device.wait_idle();
    }

    /// Drop sprites made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.builder.clear_fonts();
    }

    // ---- offscreen frames --------------------------------------------------------------

    /// Render `list` offscreen into a new `width x height` surface (device
    /// pixels). `scale` = device pixels per logical pixel; `clear` is straight
    /// alpha 0xAARRGGBB. Waits for the GPU, so use it for tests and images.
    pub fn render_to_surface(&mut self, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32) -> Result<Surface, D::Error> {
        self.render_to_surface_with_overlay(list, None, fonts, width, height, scale, clear)
    }

    /// [`GpuRenderer::render_to_surface`] with a tool's picture on top (see
    /// [`GpuRenderer::present_with_overlay`]).
    #[allow(clippy::too_many_arguments)]
    pub fn render_to_surface_with_overlay(
        &mut self,
        list: &DisplayList,
        overlay: Option<Overlay>,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<Surface, D::Error> {
        let _scope = self.device.scope();
        let mut surface = Surface::new(width, height); // also checks the size
        self.draw_offscreen_with_overlay(list, overlay, fonts, width, height, scale, clear, true)?;
        let t0 = Instant::now();
        let pitch = read_pitch::<D>(width);
        let buffer = self.offscreen_read.as_mut().expect("made by draw_offscreen");
        read_back(&mut surface, self.device.read_buffer(buffer, pitch * height as usize), pitch);
        self.stats.readback_micros = t0.elapsed().as_micros();
        Ok(surface)
    }

    /// Render `list` into the offscreen image and wait until the GPU is done.
    /// With `read_back` the pixels are also copied to a CPU-visible buffer.
    /// Without it this is what a window frame costs: use it to measure.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_offscreen(&mut self, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32, read_back: bool) -> Result<(), D::Error> {
        self.draw_offscreen_with_overlay(list, None, fonts, width, height, scale, clear, read_back)
    }

    /// [`GpuRenderer::draw_offscreen`] with a tool's picture on top.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_offscreen_with_overlay(
        &mut self,
        list: &DisplayList,
        overlay: Option<Overlay>,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
        read_back: bool,
    ) -> Result<(), D::Error> {
        if !D::WAITS {
            return Err(D::error("this GPU backend cannot wait for the GPU: no offscreen frames".into()));
        }
        let _scope = self.device.scope();
        let slot = self.begin_frame()?;
        let attachment = self.device.offscreen(width, height)?;
        let pitch = read_pitch::<D>(width);
        if read_back {
            self.room_to_read(pitch * height as usize)?;
        }
        self.record(slot, &attachment, list, overlay, fonts, scale, clear)?;
        if read_back {
            let buffer = self.offscreen_read.as_mut().expect("made above");
            self.device.copy_to_buffer(slot, CopySource::Frame(&attachment), [0, 0, width, height], buffer, pitch);
        }
        let t0 = Instant::now();
        self.submit(slot)?;
        self.wait_slot(slot)?;
        self.stats.gpu_micros = t0.elapsed().as_micros();
        Ok(())
    }

    /// Make the buffer that gets the pixels of a frame hold `bytes`.
    fn room_to_read(&mut self, bytes: usize) -> Result<(), D::Error> {
        if self.offscreen_read.as_ref().is_none_or(|b| D::read_buffer_size(b) < bytes) {
            // no frame in flight copies into the old buffer: these frames are waited for
            let buffer = self.device.create_read_buffer(bytes.max(4))?;
            if let Some(old) = self.offscreen_read.replace(buffer) {
                self.device.destroy_read_buffer(old);
            }
        }
        Ok(())
    }

    // ---- windows -------------------------------------------------------------------------

    /// Draw `list` into the window and show it. `width` and `height` are the
    /// window size in device pixels; a change resizes the window's images.
    /// `scale` = device pixels per logical pixel; `clear` is straight alpha
    /// 0xAARRGGBB. Waits for the GPU when it is two frames behind.
    #[allow(clippy::too_many_arguments)]
    pub fn present(&mut self, window: &mut D::Window, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32) -> Result<(), D::Error> {
        self.present_frame(window, list, None, fonts, (width, height), scale, clear, &mut PresentHook::default())
    }

    /// [`GpuRenderer::present`] with a tool's picture on top (the
    /// profiler's overlay, from a UI of its own that shares `fonts`). Its
    /// CPU work is recorded on the overlay's lane and its GPU time on the
    /// lane "GPU tools", so neither counts as the app's.
    #[allow(clippy::too_many_arguments)]
    pub fn present_with_overlay(
        &mut self,
        window: &mut D::Window,
        list: &DisplayList,
        overlay: Option<Overlay>,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<(), D::Error> {
        self.present_frame(window, list, overlay, fonts, (width, height), scale, clear, &mut PresentHook::default())
    }

    /// [`GpuRenderer::present_with_overlay`] with a [`PresentHook`]: code
    /// that runs right before the frame is given to the window system,
    /// after the GPU work was submitted (or done, with `PresentHook::wait`).
    /// `size` is the window size in device pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn present_frame(
        &mut self,
        window: &mut D::Window,
        list: &DisplayList,
        overlay: Option<Overlay>,
        fonts: &FontCollection,
        size: (u32, u32),
        scale: f32,
        clear: u32,
        hook: &mut PresentHook,
    ) -> Result<(), D::Error> {
        if size.0 == 0 || size.1 == 0 {
            return Ok(()); // a minimized window: nothing to draw
        }
        let _scope = self.device.scope();
        let slot = self.begin_frame()?;
        // No image in time: nothing is recorded, the caller draws again later.
        let Some(attachment) = self.device.acquire(window, slot, size, scale, clear)? else { return Ok(()) };
        // (was the frame built before this one shown by the same window?)
        let before = self.kept.last;
        self.record(slot, &attachment, list, overlay, fonts, scale, clear)?;
        if let Some(rects) = self.builder.damage().filter(|_| before.is_some() && before == self.kept.last) {
            let rects: Vec<[u32; 4]> = rects.iter().map(|r| [r.x0, r.y0, r.x1, r.y1].map(|v| v.max(0) as u32)).collect();
            self.device.present_damage(window, &rects);
        }
        let t0 = Instant::now();
        {
            rf_trace::zone!("gpu.submit");
            self.device.present(slot, window, &attachment, hook)?;
        }
        self.submitted(slot, t0);
        Ok(())
    }

    /// [`GpuRenderer::present`], and the pixels of the window image as the
    /// frame left it. For tests of the window path (a frame that draws only
    /// its damage must leave the same image as a frame drawn in full): it
    /// waits for the GPU. `None`: no image came in time, nothing was drawn.
    /// Only on a device that can read its window images
    /// (`Device::READS_WINDOWS`; Vulkan, after `SwapchainTarget::set_readable`).
    #[allow(clippy::too_many_arguments)]
    pub fn present_and_read(&mut self, window: &mut D::Window, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32) -> Result<Option<Surface>, D::Error> {
        if !(D::WAITS && D::READS_WINDOWS) {
            return Err(D::error("this GPU backend cannot read the image of a window".into()));
        }
        let _scope = self.device.scope();
        let slot = self.begin_frame()?;
        let Some(attachment) = self.device.acquire(window, slot, (width, height), scale, clear)? else { return Ok(None) };
        let (w, h) = D::attachment_size(&attachment);
        let pitch = read_pitch::<D>(w);
        self.room_to_read(pitch * h as usize)?;
        let before = self.kept.last;
        self.record(slot, &attachment, list, None, fonts, scale, clear)?;
        if let Some(rects) = self.builder.damage().filter(|_| before.is_some() && before == self.kept.last) {
            let rects: Vec<[u32; 4]> = rects.iter().map(|r| [r.x0, r.y0, r.x1, r.y1].map(|v| v.max(0) as u32)).collect();
            self.device.present_damage(window, &rects);
        }
        let buffer = self.offscreen_read.as_mut().expect("made above");
        self.device.copy_to_buffer(slot, CopySource::Frame(&attachment), [0, 0, w, h], buffer, pitch);
        let t0 = Instant::now();
        self.device.present(slot, window, &attachment, &mut PresentHook { wait: true, before: None })?;
        self.submitted(slot, t0);
        self.wait_slot(slot)?;
        let mut surface = Surface::new(w, h);
        let buffer = self.offscreen_read.as_mut().expect("made above");
        read_back(&mut surface, self.device.read_buffer(buffer, pitch * h as usize), pitch);
        Ok(Some(surface))
    }

    // ---- render targets --------------------------------------------------------------------

    /// Make the render target `name`, or give it a new size in device pixels
    /// (its content is lost and it becomes dirty). The same size again does
    /// nothing. A frame that shows a target calls this by itself.
    pub fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), D::Error> {
        let (width, height) = (width.max(1), height.max(1));
        if self.targets.has_size(name, width, height) {
            return Ok(());
        }
        self.targets.room_for(name).map_err(D::error)?;
        let _scope = self.device.scope();
        // made first: when that fails, the target keeps what it has
        let texture = self.device.create_target(width, height)?;
        if let Some(old) = self.targets.set_texture(name, texture, width, height) {
            self.free_target(old);
        }
        Ok(())
    }

    /// Free a target's texture: no frame in flight may still use it.
    fn free_target(&mut self, texture: D::TargetTexture) {
        if !D::KEEPS_ALIVE {
            self.device.wait_idle();
        }
        self.device.destroy_target(texture);
    }

    /// Free the target's texture and forget its scene and renderer.
    pub fn destroy_target(&mut self, name: &str) {
        if let Some(texture) = self.targets.map.remove(name).and_then(|t| t.texture) {
            self.free_target(texture);
        }
    }

    /// Size of the target's texture in device pixels.
    pub fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        self.targets.size(name)
    }

    /// The target's scene or custom renderer draws again in the next frame
    /// that shows the target.
    pub fn mark_target_dirty(&mut self, name: &str) {
        self.targets.mark_dirty(name);
    }

    /// Fill the target with a 3D scene: 4x MSAA (or none,
    /// `Scene3d::samples`), depth tested, the same picture as
    /// `Soft3d::render`. Marks the target dirty. The texture may be made
    /// later (by `create_target` or by the first frame that shows it).
    pub fn set_target_scene(&mut self, name: &str, mut scene: Scene3d) {
        // (the profile of a small device has scenes without multisampling)
        scene.samples = scene.samples.min(self.builder.settings().scene_samples);
        self.targets.set_fill(name, TargetFill::Scene(scene));
    }

    /// Fill the target with app code (see the backend's `TargetPass` for
    /// the rules). It is called in each frame that shows the target while
    /// it is dirty. `None` removes the renderer.
    pub fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer<D::TargetPass>>) {
        self.targets.set_fill(name, renderer.map_or(TargetFill::None, TargetFill::Custom));
    }

    /// Draw `list` into the target now (UI to texture: thumbnails, cached
    /// panels, effects). `scale` = device pixels per logical pixel; `clear`
    /// is straight alpha 0xAARRGGBB. Does not wait for the GPU.
    pub fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), D::Error> {
        let missing = || D::error(format!("no render target named '{name}' (make it with create_target)"));
        let target = self.targets.map.get(name).ok_or_else(missing)?;
        let texture = target.texture.as_ref().ok_or_else(missing)?;
        let attachment = self.device.target_attachment(texture, target.width, target.height);
        let _scope = self.device.scope();
        let slot = self.begin_frame()?;
        self.record(slot, &attachment, list, None, fonts, scale, clear)?;
        self.submit(slot)?;
        if let Some(target) = self.targets.map.get_mut(name) {
            target.filled();
        }
        Ok(())
    }

    /// Ask for pixels of a target (`RenderTargets::request_target_pixels`):
    /// `rect` is x, y, width, height. Does not wait; the next frame copies
    /// them. `None`: there is no such target.
    pub fn request_target_pixels(&mut self, name: &str, rect: [u32; 4]) -> Option<u64> {
        self.targets.size(name)?;
        Some(self.reads.request(name, rect))
    }

    /// The reads that are done (`RenderTargets::take_target_pixels`). Asks
    /// the device which frames are done; does not wait.
    pub fn take_target_pixels(&mut self) -> Vec<TargetPixels> {
        let done: [bool; FRAMES_IN_FLIGHT] = std::array::from_fn(|slot| self.device.slot_done(slot));
        let GpuRenderer { device, reads, read_buffers, .. } = self;
        reads.collect(|slot| done[slot], |buffer, width, height| finish_read(device, read_buffers, buffer, width, height));
        reads.take()
    }

    /// What the GPU found behind the glass of the frames it finished
    /// since the last call (`Glass::stats`, see `crate::glass::stats`),
    /// oldest first. Asks the device which frames are done; does not wait.
    pub fn take_glass_stats(&mut self) -> Vec<crate::GlassStats> {
        if !cfg!(feature = "liquid-glass") || self.glass_keys.is_empty() {
            return Vec::new();
        }
        let done: [bool; FRAMES_IN_FLIGHT] = std::array::from_fn(|slot| self.device.slot_done(slot));
        let GpuRenderer { device, glass_reads, read_buffers, .. } = self;
        glass_reads.collect(|slot| done[slot], |buffer, width, height| finish_read(device, read_buffers, buffer, width, height));
        self.glass_answers()
    }

    /// A frame that measures glass is on the GPU: its numbers come with
    /// [`take_glass_stats`](Self::take_glass_stats) once it is done.
    pub fn glass_stats_pending(&self) -> bool {
        cfg!(feature = "liquid-glass") && !self.glass_keys.is_empty()
    }

    /// The numbers of the finished glass reads: two texels each, the mean
    /// luminance in red and twice the deviation in green, then the colour
    /// that spills onto the glass and how colourful it is (`glass_stats`
    /// in `shaders/ui.frag`).
    fn glass_answers(&mut self) -> Vec<crate::GlassStats> {
        let mut out = Vec::new();
        for answer in self.glass_reads.take() {
            let Some(i) = self.glass_keys.iter().position(|(ticket, _)| *ticket == answer.ticket) else { continue };
            let (_, keys) = self.glass_keys.swap_remove(i);
            for (key, texels) in keys.into_iter().zip(answer.pixels.as_chunks::<2>().0) {
                let channel = |i: usize, shift: u32| ((texels[i] >> shift) & 0xFF) as f32 / 255.0;
                let spill = [channel(1, 16), channel(1, 8), channel(1, 0), channel(1, 24)];
                out.push(crate::GlassStats { key, luminance: channel(0, 16), contrast: channel(0, 8) * 0.5, spill });
            }
        }
        out
    }

    // ---- the frame ---------------------------------------------------------------------------

    /// Wait until the GPU finished the last frame of `slot`.
    fn wait_slot(&mut self, slot: usize) -> Result<(), D::Error> {
        rf_trace::zone!("gpu.wait_gpu");
        self.device.wait_slot(slot)
    }

    /// Pick the slot for a new frame. Its buffers are free to reuse after this.
    fn begin_frame(&mut self) -> Result<usize, D::Error> {
        let slot = self.ring.advance();
        self.wait_slot(slot)?;
        if D::WAITS {
            // the reads of the slot's last frame are done
            let GpuRenderer { device, reads, glass_reads, read_buffers, .. } = self;
            reads.slot_free(slot, |buffer, width, height| finish_read(device, read_buffers, buffer, width, height));
            glass_reads.slot_free(slot, |buffer, width, height| finish_read(device, read_buffers, buffer, width, height));
        }
        self.device.collect_timing();
        Ok(slot)
    }

    /// Give a recorded offscreen or target frame to the GPU.
    fn submit(&mut self, slot: usize) -> Result<(), D::Error> {
        let t0 = Instant::now();
        {
            rf_trace::zone!("gpu.submit");
            self.device.submit(slot)?;
        }
        self.submitted(slot, t0);
        Ok(())
    }

    /// The frame of `slot` was given to the GPU (at `t0`).
    fn submitted(&mut self, slot: usize, t0: Instant) {
        self.reads.submitted(slot);
        self.glass_reads.submitted(slot);
        self.stats.submit_micros = t0.elapsed().as_micros();
    }

    /// Build the frame and record all of it for `slot` (see the module
    /// text), drawn into `target`. The caller submits or presents it.
    #[allow(clippy::too_many_arguments)]
    fn record(&mut self, slot: usize, target: &D::Attachment, list: &DisplayList, mut overlay: Option<Overlay>, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), D::Error> {
        rf_trace::zone!("gpu.record");
        let (width, height) = D::attachment_size(target);
        // LCD text needs a blend per channel and an opaque target
        self.builder.set_lcd(self.device.lcd() && clear >> 24 == 0xFF);
        self.builder.set_clear(clear);
        self.builder.build_with_overlay(list, overlay.as_mut(), fonts, width, height, scale);
        let build = self.builder.stats();
        let damage = self.frame_damage(target, scale, clear);
        // the buffers of every slot are one more frame behind
        let changed = self.builder.changed();
        for slot in self.kept.slots.iter_mut().flatten() {
            *slot = Changed { instances: join(slot.instances, changed.instances), clips: join(slot.clips, changed.clips) };
        }
        // The plain pipeline, and the ones for batches with a transform,
        // with LCD text or of effect instances. Those are only made when a
        // frame first needs them. `[0]`: for the frame's attachment, `[1]`:
        // for the pool textures of effect layers.
        let needed = pipelines_needed(&self.builder.frame());
        let formats = [D::attachment_format(target), self.device.texture_format()];
        let mut pipelines = [[D::Pipeline::default(); PipelineKind::COUNT]; 2];
        for kind in PipelineKind::ALL {
            for (i, format) in formats.into_iter().enumerate() {
                if needed[i][kind as usize] {
                    pipelines[i][kind as usize] = self.device.pipeline(format, kind)?;
                }
            }
        }
        let effects = self.builder.frame().steps.len() > 1;
        if effects || !self.layers.is_empty() {
            self.prepare_layers()?;
        }
        let t0 = Instant::now();
        let shows_targets = !self.builder.targets().is_empty();
        // pixels of targets the app asked for: this frame copies them
        let reads_targets = self.reads.has_waiting();
        if shows_targets || reads_targets {
            self.prepare_targets()?;
        }
        self.device.begin_commands(slot)?;
        match self.record_commands(slot, target, clear, &pipelines, shows_targets, reads_targets, damage.as_deref()) {
            Ok(Recorded { atlas_bytes, target_fills, written, counts }) => {
                self.stats = FrameStats::recorded(build, &self.builder.frame(), atlas_bytes, target_fills, t0);
                (self.stats.bytes_written, self.stats.draws_recorded) = (written, counts.draws);
                (self.stats.passes, self.stats.pipeline_binds, self.stats.texture_binds, self.stats.copies) = (counts.passes + target_fills, counts.pipelines, counts.textures, counts.copies);
                rf_trace::counter!("draw calls recorded", counts.draws);
                rf_trace::counter!("render passes", self.stats.passes);
                rf_trace::counter!("pipeline switches", counts.pipelines);
                rf_trace::counter!("texture binds", counts.textures);
                rf_trace::counter!("layer copies", counts.copies);
                rf_trace::counter!("buffer bytes written", written);
                rf_trace::counter!("layer bytes", build.layer_bytes);
                self.stats.atlas_uploads = if atlas_bytes > 0 { self.uploads.len() } else { 0 };
                self.stats.drawn_pixels = match &damage {
                    Some(rects) => rects.iter().map(PixelRect::area).sum(),
                    None => width as u64 * height as u64,
                };
                rf_trace::counter!("atlas uploads", self.stats.atlas_uploads);
                rf_trace::counter!("drawn pixels", self.stats.drawn_pixels);
                if rf_util::mem::watched() {
                    self.device.report_memory();
                }
                Ok(())
            }
            Err(e) => {
                self.device.abandon(slot);
                // (a glass read of the frame copies nothing: forget it)
                let GpuRenderer { device, glass_reads, glass_keys, read_buffers, .. } = self;
                glass_reads.slot_free(slot, |buffer, width, height| finish_read(device, read_buffers, buffer, width, height));
                for read in glass_reads.take_waiting() {
                    glass_keys.retain(|(ticket, _)| *ticket != read.ticket);
                }
                // (what the image and the buffers hold now is not known)
                self.kept.forget();
                // the atlas texels of this frame never reached the GPU:
                // all pages go up again with the next frame (and the kept
                // layers, drawn in this frame, are drawn again)
                self.builder.textures_lost();
                Err(e)
            }
        }
    }

    /// The pixels of `target` this frame must draw: the boxes that changed
    /// since the image behind `target` was drawn (they do not overlap), or
    /// `None` for all of it. Call it once per frame, right after the build:
    /// it also notes what the other images of the surface miss now.
    fn frame_damage(&mut self, target: &D::Attachment, scale: f32, clear: u32) -> Option<Vec<PixelRect>> {
        let image = if D::KEEPS_PICTURES { self.device.retained(target) } else { None };
        let this = image.map(|(surface, _)| (surface, D::attachment_size(target), scale.to_bits(), clear));
        // The builder compared this frame with the one it built before.
        // Was that the frame this surface showed last?
        let follows = this.is_some() && self.kept.last == this;
        if !follows {
            self.kept.images.clear();
        }
        self.kept.last = this;
        let (_, image) = image?;
        match self.builder.damage().filter(|_| follows) {
            // every image misses what this frame changed
            Some(rects) => {
                for missed in self.kept.images.iter_mut().flatten() {
                    rects.iter().for_each(|r| add_rect(missed, *r));
                    separate(missed);
                }
            }
            None => self.kept.images.iter_mut().for_each(|i| *i = None),
        }
        let image = image as usize;
        if self.kept.images.len() <= image {
            self.kept.images.resize(image + 1, None);
        }
        // after this frame the image is up to date
        self.kept.images[image].replace(Vec::new())
    }

    /// The commands of a frame. `damage`: the boxes of the frame's target
    /// to draw (`None`: all of it).
    #[allow(clippy::too_many_arguments)]
    fn record_commands(
        &mut self,
        slot: usize,
        target: &D::Attachment,
        clear: u32,
        pipelines: &[[D::Pipeline; PipelineKind::COUNT]; 2],
        shows_targets: bool,
        reads_targets: bool,
        damage: Option<&[PixelRect]>,
    ) -> Result<Recorded, D::Error> {
        self.device.zone_begin(slot, rf_trace::site!("gpu.upload"));
        let atlas_bytes = self.upload_atlas(slot);
        self.device.zone_end(slot);
        let atlas_bytes = atlas_bytes?;
        let mut target_fills = if shows_targets { self.fill_targets(slot, target)? } else { 0 };
        if reads_targets {
            target_fills += self.read_targets(slot, target)?;
        }

        // The frame borrows the builder; it was built by `record`, so this is only a view.
        let frame = self.builder.frame();
        let device = &mut self.device;
        let (instances, clips) = (as_bytes(frame.instances), as_bytes(frame.clips));
        let written = match self.kept.slots[slot].replace(Changed { instances: (u32::MAX, 0), clips: (u32::MAX, 0) }) {
            Some(changed) => {
                // (as bytes, inside what the frame has)
                let bytes = |range: (u32, u32), size: usize, len: usize| ((range.0 as usize).saturating_mul(size).min(len), (range.1 as usize).saturating_mul(size).min(len));
                let ranges = [bytes(changed.instances, size_of::<super::Instance>(), instances.len()), bytes(changed.clips, size_of::<super::Clip>(), clips.len())];
                device.write_frame_part(slot, instances, clips, ranges, frame.steps)?
            }
            None => {
                device.write_frame(slot, instances, clips, frame.steps)?;
                instances.len() + clips.len()
            }
        };
        let mut counts = Counts::default();
        let empty = [device.empty_binding(0), device.empty_binding(1)];
        let (pages, layers, frame_bindings) = (&self.pages, &mut self.layers, &self.frame_bindings);
        // the overlay's draws come last: a tool's GPU time
        let overlay_first = frame.overlay.map(|b| frame.batches[b].first);
        let effects = frame.steps.len() > 1;
        if effects {
            device.zone_begin(slot, rf_trace::site!("gpu.layers"));
        }
        for (index, step) in frame.steps.iter().enumerate() {
            let (to, first, count, clear_to, size) = match *step {
                Step::Copy { from, to, rect, at } => {
                    if let Some((from, to)) = layers.pair(from as usize, to as usize) {
                        device.copy(slot, from, to, rect, at);
                        counts.copies += 1;
                    }
                    continue;
                }
                Step::Draw { target, first, count, clear, size } => (target, first, count, clear, size),
            };
            // where the step draws, and its pipelines
            let (pass, pipelines) = match to {
                None => {
                    if effects {
                        device.zone_end(slot);
                    }
                    device.zone_begin(slot, rf_trace::site!("gpu.ui_pass"));
                    (PassTarget::Frame(target), &pipelines[0])
                }
                Some(pool_slot) => match layers.get_mut(pool_slot as usize) {
                    Some(texture) => (PassTarget::Pool(texture), &pipelines[1]),
                    None => continue,
                },
            };
            // the frame's own target, when only its damage is drawn: the
            // pass keeps the picture, and each box of damage is a part
            let parts = damage.filter(|_| to.is_none());
            let cleared = clear_color(clear_to, frame.background.map_or(clear, |b| b.color));
            if !device.begin_pass(slot, index, pass, if parts.is_some() { None } else { cleared }, size)? {
                continue;
            }
            counts.passes += 1;
            let batches = &frame.batches[first as usize..(first + count) as usize];
            // What is bound now: the pipeline, the mask and the color
            // texture. A texture cannot be bound while it is drawn into,
            // so each pass binds its textures anew.
            let mut bound: [Option<D::Binding>; 2] = [None; 2];
            let mut bound_pipeline = None;
            for part in 0..parts.map_or(1, <[PixelRect]>::len) {
                let rect = parts.map(|rects| {
                    let r = rects[part];
                    device.begin_part(slot, [r.x0, r.y0, r.x1, r.y1].map(|v| v.max(0) as u32), cleared.unwrap_or_default());
                    [r.x0, r.y0, r.x1, r.y1].map(|v| v as f32)
                });
                let mut overlay_open = false;
                for (index, batch) in batches.iter().enumerate().filter(|(_, b)| b.count > 0 && rect.is_none_or(|r| b.touches(r))) {
                    let Some(draw) = draws(std::slice::from_ref(batch)).next() else { continue };
                    // (the background is the clear color: its rectangle is left out)
                    let (draw_first, draw_count) = super::Background::without(frame.background, first as usize + index, draw.first, draw.count);
                    if draw_count == 0 {
                        continue;
                    }
                    if !overlay_open && overlay_first.is_some_and(|first| draw.first >= first) {
                        device.zone_begin_tool(slot, rf_trace::site!("gpu.overlay"));
                        overlay_open = true;
                    }
                    if bound_pipeline.replace(draw.pipeline) != Some(draw.pipeline) {
                        device.set_pipeline(slot, pipelines[draw.pipeline as usize]);
                        counts.pipelines += 1;
                    }
                    for (index, page) in [draw.mask, draw.color].into_iter().enumerate() {
                        let binding = match page {
                            PageRef::None => empty[index],
                            PageRef::Target(i) => frame_bindings[i],
                            PageRef::Page(i) => D::binding(&pages[i], index),
                            PageRef::Layer(i) => layers.get(i).map_or(empty[index], |t| D::binding(t, index)),
                        };
                        if bound[index] != Some(binding) {
                            device.bind(slot, index, binding);
                            bound[index] = Some(binding);
                            counts.textures += 1;
                        }
                    }
                    device.draw(slot, draw_first, draw_count);
                    counts.draws += 1;
                }
                if overlay_open {
                    device.zone_end(slot);
                }
            }
            device.end_pass(slot);
        }
        device.zone_end(slot);
        // the numbers of the frame's glass: one row back to the CPU
        if let Some((pool_slot, keys)) = frame.glass_stats
            && let Some(texture) = layers.get(pool_slot as usize)
        {
            // (two texels a glass: the luminance, the colour that spills)
            let width = keys.len() as u32 * 2;
            let pitch = read_pitch::<D>(width);
            let buffer = match self.read_buffers.iter().position(|b| D::read_buffer_size(b) >= pitch) {
                Some(i) => Some(self.read_buffers.swap_remove(i)),
                None => device.create_read_buffer(pitch.max(4)).ok(),
            };
            if let Some(mut buffer) = buffer {
                device.copy_to_buffer(slot, CopySource::Layer(texture), [0, 0, width, 1], &mut buffer, pitch);
                self.glass_ticket += 1;
                let read = super::TargetRead { ticket: self.glass_ticket, name: String::new(), rect: [0, 0, width, 1] };
                self.glass_reads.recorded(read, [0, 0, width, 1], buffer, slot);
                self.glass_keys.push((self.glass_ticket, keys.to_vec()));
            }
        }
        Ok(Recorded { atlas_bytes, target_fills, written, counts })
    }

    /// Make the pool textures the frame needs (`Frame::layers`) and free
    /// the ones it gave up. Nothing happens in a steady frame.
    fn prepare_layers(&mut self) -> Result<(), D::Error> {
        let wanted = self.builder.frame().layers;
        if !self.layers.changes(wanted) {
            return Ok(());
        }
        // frames in flight may still read a texture that goes away
        if !D::KEEPS_ALIVE {
            self.device.wait_idle();
        }
        self.layers.sync(&mut self.device, wanted, |device, width, height| device.create_layer(width, height), |device, old| device.destroy_texture(old))
    }

    /// Copy the changed atlas regions into the page textures (made here
    /// when a page is new or changed its format). Returns the number of
    /// bytes uploaded.
    fn upload_atlas(&mut self, slot: usize) -> Result<usize, D::Error> {
        let (row_align, offset_align) = D::UPLOAD_ALIGN;
        let total = plan_uploads(self.builder.atlas(), row_align, offset_align, &mut self.uploads);
        if total == 0 {
            return Ok(0);
        }
        // make the textures first: this can need the GPU to be idle
        for upload in &self.uploads {
            let index = upload.page;
            let page = &self.builder.atlas().pages()[index];
            let (format, size) = (page.format(), page.size());
            if self.page_formats.get(index) == Some(&(format, size)) {
                continue;
            }
            if index >= self.pages.len() && self.pages.len() as u32 >= MAX_PAGE_TEXTURES {
                return Err(D::error(format!("more than {MAX_PAGE_TEXTURES} atlas pages")));
            }
            let texture = self.device.create_page(format, size)?;
            if index < self.pages.len() {
                // the page changed its format after an atlas reset, or it grew
                if !D::KEEPS_ALIVE {
                    self.device.wait_idle();
                }
                let old = std::mem::replace(&mut self.pages[index], texture);
                self.device.destroy_texture(old);
                self.page_formats[index] = (format, size);
            } else {
                self.pages.push(texture);
                self.page_formats.push((format, size));
            }
        }
        let resets = self.builder.stats().atlas_resets;
        let reset = resets != self.atlas_resets;
        self.atlas_resets = resets;
        self.device.upload(slot, self.builder.atlas(), &self.uploads, &mut self.pages, total, reset)?;
        self.builder.uploads_done();
        Ok(total)
    }

    /// Before the frame's commands: make or resize the textures of the
    /// targets the frame shows, and get the 3D pipeline ready for the
    /// scenes the frame draws (of the targets it shows or reads).
    fn prepare_targets(&mut self) -> Result<(), D::Error> {
        for i in 0..self.builder.targets().len() {
            let image = self.builder.targets()[i].clone();
            if let Some(name) = image.target_name() {
                self.create_target(name, image.width, image.height)?;
            }
        }
        let GpuRenderer { device, builder, targets, reads, .. } = self;
        let drawn = builder.targets().iter().filter_map(|image| image.target_name().map(|name| &**name)).chain(reads.waiting_names());
        let mut scenes = drawn.filter_map(|name| targets.map.get(name)).filter_map(|t| match &t.fill {
            TargetFill::Scene(scene) if t.dirty => Some((scene, t.width, t.height)),
            _ => None,
        });
        device.prepare_scenes(&mut scenes)
    }

    /// Inside the frame, before the passes: run the scenes and custom
    /// renderers of the dirty targets this frame shows, and note what binds
    /// each target. `attachment` is where the frame draws: a target cannot
    /// show itself. Returns how many targets were filled.
    fn fill_targets(&mut self, slot: usize, attachment: &D::Attachment) -> Result<usize, D::Error> {
        let empty = self.device.empty_binding(1); // the transparent color texture
        let GpuRenderer { device, builder, targets, frame_bindings, .. } = self;
        targets.fill_shown(
            builder.targets(),
            builder.targets_minified(),
            frame_bindings,
            empty,
            |texture| !D::draws_into(texture, attachment),
            D::target_binding,
            |job| target_work(device, slot, job),
        )
    }

    /// Inside the frame, after `fill_targets`: record the copies of the
    /// waiting reads. A dirty target that the frame did not show is filled
    /// first. Returns how many targets were filled.
    fn read_targets(&mut self, slot: usize, attachment: &D::Attachment) -> Result<usize, D::Error> {
        let GpuRenderer { device, targets, reads, read_buffers, .. } = self;
        let mut filled = 0;
        let mut waiting = reads.take_waiting().into_iter();
        let mut result = Ok(());
        for read in waiting.by_ref() {
            let source = targets.fill_for_read(&read.name, |texture| !D::draws_into(texture, attachment), &mut filled, |job| target_work(device, slot, job));
            let (texture, rect) = match source {
                Ok(ReadSource::Ready { texture, width, height }) => (texture, read.clamped(width, height)),
                Ok(ReadSource::Later) => {
                    reads.wait_more(read);
                    continue;
                }
                Ok(ReadSource::Gone) => {
                    reads.answer_empty(read);
                    continue;
                }
                Err(e) => {
                    reads.wait_more(read);
                    result = Err(e);
                    break;
                }
            };
            let pitch = read_pitch::<D>(rect[2]);
            let bytes = pitch * rect[3] as usize;
            // a buffer of an earlier read that is large enough, or a new one
            let buffer = match read_buffers.iter().position(|b| D::read_buffer_size(b) >= bytes) {
                Some(i) => Ok(read_buffers.swap_remove(i)),
                None => device.create_read_buffer(bytes.max(4)),
            };
            let mut buffer = match buffer {
                Ok(buffer) => buffer,
                Err(e) => {
                    reads.wait_more(read);
                    result = Err(e);
                    break;
                }
            };
            if bytes > 0 {
                device.copy_to_buffer(slot, CopySource::Target(texture), rect, &mut buffer, pitch);
            }
            reads.recorded(read, rect, buffer, slot);
        }
        // after an error: the reads that were not looked at wait for the next frame
        waiting.for_each(|read| reads.wait_more(read));
        result.map(|()| filled)
    }
}

/// Record the pass that fills one target (its scene or its custom
/// renderer), or the commands that make its mipmaps, in a GPU zone.
fn target_work<D: Device>(device: &mut D, slot: usize, job: FillJob<D::TargetTexture, D::TargetPass>) -> Result<(), D::Error> {
    let done = match job.work {
        TargetWork::Mipmaps => {
            device.zone_begin(slot, rf_trace::site!("gpu.mipmaps"));
            device.make_mipmaps(slot, job.texture, job.width, job.height)
        }
        TargetWork::Fill(fill) => {
            let site = if matches!(fill, TargetFill::Scene(_)) { rf_trace::site!("gpu.mesh3d") } else { rf_trace::site!("gpu.target") };
            device.zone_begin(slot, site);
            device.fill_target(slot, job.texture, job.width, job.height, job.ready, fill)
        }
    };
    device.zone_end(slot);
    done
}

/// The pixels a finished read copied into `buffer` (straight alpha
/// 0xAARRGGBB, rows top to bottom); the buffer is kept for a later read or
/// freed.
fn finish_read<D: Device>(device: &mut D, read_buffers: &mut Vec<D::ReadBuffer>, mut buffer: D::ReadBuffer, width: u32, height: u32) -> Vec<u32> {
    let (row, pitch) = (width as usize * 4, read_pitch::<D>(width));
    let mut colors = Vec::with_capacity(width as usize * height as usize);
    if row > 0 && height > 0 {
        let bytes = device.read_buffer(&mut buffer, pitch * height as usize);
        for line in bytes.chunks(pitch).take(height as usize) {
            colors.extend(straight_pixels(&line[..row]));
        }
    }
    if read_buffers.len() < KEEP_READ_BUFFERS {
        read_buffers.push(buffer);
    } else {
        device.destroy_read_buffer(buffer);
    }
    colors
}

impl<D: Device> Drop for GpuRenderer<D> {
    fn drop(&mut self) {
        // The GPU must be done with everything before it is freed. The
        // device frees the rest of its objects when it is dropped.
        self.device.wait_idle();
        for texture in self.pages.drain(..) {
            self.device.destroy_texture(texture);
        }
        for texture in self.layers.drain() {
            self.device.destroy_texture(texture);
        }
        for (_, target) in self.targets.map.drain() {
            if let Some(texture) = target.texture {
                self.device.destroy_target(texture);
            }
        }
        let flying: Vec<D::ReadBuffer> = self.reads.drain().chain(self.glass_reads.drain()).collect();
        for buffer in flying.into_iter().chain(self.read_buffers.drain(..)).chain(self.offscreen_read.take()) {
            self.device.destroy_read_buffer(buffer);
        }
    }
}

impl<D: Device> RenderTargets for GpuRenderer<D> {
    type Error = D::Error;
    type Pass = D::TargetPass;

    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), D::Error> {
        GpuRenderer::create_target(self, name, width, height)
    }
    fn destroy_target(&mut self, name: &str) {
        GpuRenderer::destroy_target(self, name)
    }
    fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        GpuRenderer::target_size(self, name)
    }
    fn mark_target_dirty(&mut self, name: &str) {
        GpuRenderer::mark_target_dirty(self, name)
    }
    fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), D::Error> {
        GpuRenderer::render_to_target(self, name, list, fonts, scale, clear)
    }
    fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        GpuRenderer::set_target_scene(self, name, scene)
    }
    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer<D::TargetPass>>) {
        GpuRenderer::set_target_renderer(self, name, renderer)
    }
    fn request_target_pixels(&mut self, name: &str, rect: [u32; 4]) -> Option<u64> {
        GpuRenderer::request_target_pixels(self, name, rect)
    }
    fn take_target_pixels(&mut self) -> Vec<TargetPixels> {
        GpuRenderer::take_target_pixels(self)
    }
}

impl<D: Device> super::Renderer for GpuRenderer<D> {
    type Error = D::Error;
    type Target = D::Window;

    fn render_to_surface(&mut self, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32) -> Result<Surface, D::Error> {
        GpuRenderer::render_to_surface(self, list, fonts, width, height, scale, clear)
    }
    fn present(&mut self, target: &mut D::Window, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32) -> Result<(), D::Error> {
        GpuRenderer::present(self, target, list, fonts, width, height, scale, clear)
    }
    fn build_stats(&self) -> BuildStats {
        self.stats.build
    }
}
