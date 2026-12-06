//! What every GPU backend needs besides the frame, and that does not touch a
//! GPU API: the numbers of a frame, frame pacing ([`FrameRing`]), which
//! pipeline and textures a batch uses and its draw call ([`draws`]), colors,
//! where changed atlas texels go in a staging buffer ([`plan_uploads`]),
//! reading pixels back ([`read_back`]), the bookkeeping of render targets,
//! the data of the built-in 3D pipeline, and the GPU zones of the profiler
//! ([`GpuZones`]).
//!
//! A backend (rf-vulkan, rf-metal, rf-d3d12) keeps only the calls into its API.

use super::{Atlas, Batch, BuildStats, Clear, Clip, EVERYTHING, Effect, Frame, Instance, LAYER_PAGE, LayerTexture, NO_PAGE, Page, Step, TARGET_PAGE, TargetPixels, TargetRenderer};
use crate::Surface;
use rf_trace::{Lane, LaneKind, Site};
use rf_util::time::Instant;
use crate::mesh3d::{MeshVertex, PrimitiveKind, expand_indices, expand_vertices};
use crate::scene3d::{Material3d, Scene3d, Texture3d};
use crate::soft3d::Mesh;
use std::collections::HashMap;
use std::sync::Arc;

/// Numbers of the last frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// The CPU work of `rf-render::gpu` (batching, new sprites).
    pub build: BuildStats,
    /// Draw calls of the frame when all of it is drawn.
    pub draws: usize,
    /// Bytes of instance and clip data of the frame.
    pub buffer_bytes: usize,
    /// Draw calls recorded: fewer than `draws` when only a part of the
    /// picture was drawn again.
    pub draws_recorded: usize,
    /// Bytes of instance and clip data written to the GPU's buffers: fewer
    /// than `buffer_bytes` when the buffers still held a part of them.
    pub bytes_written: usize,
    /// Render passes recorded: the passes into pool textures (effect
    /// layers), the pass into the frame's target, and the passes that
    /// filled render targets.
    pub passes: usize,
    /// Pipelines bound, and textures bound (a pass binds its textures
    /// anew; a draw call binds only what differs from the call before).
    pub pipeline_binds: usize,
    pub texture_binds: usize,
    /// Copies between pool textures (`Step::Copy`: what is behind a
    /// backdrop or a blend mode).
    pub copies: usize,
    /// Pixels of the frame's target that were drawn again (all of them
    /// unless the renderer kept the picture of the frame before).
    pub drawn_pixels: u64,
    /// Bytes of atlas texels uploaded (0 in a steady frame), and the
    /// regions they were in (one per atlas page with new texels).
    pub atlas_bytes: usize,
    pub atlas_uploads: usize,
    /// Render targets filled by a scene or a custom renderer in this frame
    /// (0 when no shown target was dirty).
    pub target_fills: usize,
    /// CPU time to upload buffers and atlas regions and to record the draw
    /// calls, without `build.micros`.
    pub record_micros: u128,
    /// CPU time of the submit call.
    pub submit_micros: u128,
    /// Offscreen only: time from submit until the GPU finished the frame
    /// (includes `submit_micros`).
    pub gpu_micros: u128,
    /// Offscreen only: time to copy the pixels into the `Surface`.
    pub readback_micros: u128,
}

/// Frames the CPU can record while the GPU still draws older ones. Two:
/// the frame the GPU draws and the one being recorded. More would only
/// add latency (input is one more frame old when it shows).
pub const FRAMES_IN_FLIGHT: usize = 2;

/// How a window target hands frames to the display. The same three
/// choices on every GPU backend (`set_present_mode` of its window target).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentMode {
    /// The newest frame is shown at the display's next frame, and a
    /// present never waits: the lowest latency without tearing. For apps
    /// that draw when the frame clock says so (one frame per display
    /// frame), which is what paces them. Vulkan: mailbox, else relaxed
    /// FIFO, else FIFO. Direct3D 12: sync interval 0 on a flip swapchain.
    /// Metal: as `Vsync`.
    LowLatency,
    /// Frames queue up and each is shown for one display frame (FIFO); a
    /// present waits when the queue is full. The safe choice for a loop
    /// that draws as fast as it can, and the one that uses least power.
    #[default]
    Vsync,
    /// Never wait for the display, tearing allowed where the system does
    /// it: tool windows that must not hold up the app, and benchmarks.
    Immediate,
}

impl PresentMode {
    /// From a name: the values of `RF_PRESENT_MODE` (`low-latency` or
    /// `mailbox`; `vsync`, `fifo` or `power`; `immediate`).
    pub fn parse(name: &str) -> Option<PresentMode> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "low-latency" | "lowlatency" | "mailbox" => PresentMode::LowLatency,
            "vsync" | "fifo" | "power" => PresentMode::Vsync,
            "immediate" | "off" => PresentMode::Immediate,
            _ => return None,
        })
    }
}
/// Most atlas pages with a texture at one time.
pub const MAX_PAGE_TEXTURES: u32 = 256;
/// Most render targets at one time.
pub const MAX_TARGETS: u32 = 64;

/// What a frame cost in textures and pixels: the numbers for a test of an
/// app's speed on a device ([`GpuRenderer::render_stats`], after each
/// frame). The profiler gets the same numbers as counters with the names
/// in quotes. All are for the last frame, unless it says "now".
///
/// A healthy scroll: `pictures_made` is the pictures that came into
/// view, `pictures_made_again` and `pages_cleared` are 0 or rare, and
/// `pictures_waiting` goes back to 0 in a few frames. Numbers above 0 in
/// every frame say that the picture budget is too small
/// ([`BuilderOptions::picture_budget`]).
///
/// [`GpuRenderer::render_stats`]: super::GpuRenderer::render_stats
/// [`BuilderOptions::picture_budget`]: super::BuilderOptions::picture_budget
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderStats {
    /// "atlas uploads": regions of atlas pages copied to the GPU.
    pub uploads: usize,
    /// "atlas bytes": the bytes of those regions.
    pub upload_bytes: usize,
    /// "pictures made": pictures scaled and copied into the atlas.
    pub pictures_made: usize,
    /// "pictures made again": of those, the ones the atlas had before
    /// and dropped (a page was cleared).
    pub pictures_made_again: usize,
    /// "pictures waiting": new pictures left out of the frame (over the
    /// upload budget) whose place showed nothing.
    pub pictures_waiting: usize,
    /// "pictures stood in": new pictures left out of the frame, with a
    /// kept copy at another size drawn in their place (also a large
    /// picture that is being made in parts).
    pub pictures_stood_in: usize,
    /// "pictures in parts": of the pictures made, the large ones that
    /// were made over some frames, a part in each, and are whole now.
    pub pictures_in_parts: usize,
    /// "picture pages cleared": atlas pages of pictures cleared for new
    /// pictures or given up.
    pub pages_cleared: usize,
    /// "picture bytes cleared": the bytes of those pages.
    pub bytes_cleared: usize,
    /// "atlas pages": atlas pages now (glyphs, paths and pictures).
    pub atlas_pages: usize,
    /// "atlas size": their bytes now. The CPU and the GPU each hold them.
    pub atlas_bytes: usize,
    /// "picture bytes": the bytes of the pages of pictures now.
    pub picture_bytes: usize,
    /// The bytes pictures may take before pages are cleared.
    pub picture_budget: usize,
    /// "drawn pixels": pixels of the target that were drawn again (all of
    /// them unless the renderer kept the picture of the frame before).
    pub drawn_pixels: u64,
    /// "draw calls recorded": draw calls given to the GPU (one per batch
    /// that can touch the pixels drawn again).
    pub draw_calls: usize,
    /// "render passes": passes into pool textures (effect layers: group
    /// opacity, filters, masks, backdrops), the pass into the frame's
    /// target, and passes that filled render targets. 1 for a frame
    /// without effects. A phone's GPU loads and stores the tiles of each
    /// pass, so this is the number to keep small there.
    pub render_passes: usize,
    /// "filter passes": of the render passes, the steps of SVG filter
    /// graphs (`filter: url(#id)`). A graph on a layer that is kept, or
    /// on a backdrop with nothing new behind it, adds none; the steps
    /// that do not read the source (noise, an image) run once.
    pub filter_passes: usize,
    /// "pipeline switches": pipelines bound (1 for a frame of plain shapes
    /// and text; more with transforms, LCD text and effects).
    pub pipeline_switches: usize,
    /// "texture binds": textures bound for draw calls.
    pub texture_binds: usize,
    /// "layer copies": copies between pool textures (the pixels behind a
    /// backdrop filter or a blend mode).
    pub layer_copies: usize,
    /// "instances": quads of the frame (4 vertices each).
    pub instances: usize,
    /// "buffer bytes written": bytes of instances and clips written to
    /// the GPU's buffers (0 for a frame that changed nothing).
    pub buffer_bytes: usize,
    /// "layer bytes": bytes of the textures that kept layers hold now.
    pub layer_bytes: usize,
    /// "glass": sheets of the glass material drawn (`material:
    /// liquid-glass`: one for a node, one for a glass group with all its
    /// shapes). Each is one instance; it adds passes only for the blur of
    /// its backdrop, and none while that backdrop is kept.
    pub glass: usize,
}

impl FrameStats {
    /// The numbers of [`RenderStats`] in these stats.
    pub fn render(&self) -> RenderStats {
        let (b, f) = (&self.build, &self.build.frame_pictures);
        RenderStats {
            uploads: self.atlas_uploads,
            upload_bytes: self.atlas_bytes,
            pictures_made: f.made as usize,
            pictures_made_again: f.made_again as usize,
            pictures_waiting: f.waited as usize,
            pictures_stood_in: f.stood_in as usize,
            pictures_in_parts: f.in_parts as usize,
            pages_cleared: f.pages_cleared as usize,
            bytes_cleared: f.bytes_cleared as usize,
            atlas_pages: b.atlas_pages,
            atlas_bytes: b.atlas_size,
            picture_bytes: b.picture_bytes,
            picture_budget: b.picture_budget,
            drawn_pixels: self.drawn_pixels,
            draw_calls: self.draws_recorded,
            render_passes: self.passes,
            filter_passes: b.filter_passes,
            pipeline_switches: self.pipeline_binds,
            texture_binds: self.texture_binds,
            layer_copies: self.copies,
            instances: b.instances,
            buffer_bytes: self.bytes_written,
            layer_bytes: b.layer_bytes,
            glass: b.glass,
        }
    }

    /// The stats of a frame that was just recorded (since `started`). Also
    /// gives the frame's counters to the profiler.
    pub fn recorded(build: BuildStats, frame: &Frame, atlas_bytes: usize, target_fills: usize, started: Instant) -> FrameStats {
        let draws = draw_count(frame.batches);
        let buffer_bytes = std::mem::size_of_val(frame.instances) + std::mem::size_of_val(frame.clips);
        rf_trace::counter!("draw calls", draws);
        rf_trace::counter!("upload bytes", buffer_bytes);
        rf_trace::counter!("atlas bytes", atlas_bytes);
        rf_trace::counter!("target fills", target_fills);
        FrameStats { build, draws, buffer_bytes, atlas_bytes, target_fills, record_micros: started.elapsed().as_micros(), ..FrameStats::default() }
    }
}

/// Frame pacing: the CPU records at most [`FRAMES_IN_FLIGHT`] frames ahead
/// of the GPU. Each frame in flight has a slot with its own buffers. A new
/// frame takes the oldest slot and first waits until the GPU finished the
/// frame that used it.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameRing {
    next: usize,
}

impl FrameRing {
    /// The slot of a new frame. The caller waits for the slot's last frame
    /// before it writes the slot's buffers.
    pub fn advance(&mut self) -> usize {
        let slot = self.next;
        self.next = (slot + 1) % FRAMES_IN_FLIGHT;
        slot
    }

    /// The slot used longest ago: the one the next `advance` gives.
    pub fn oldest(&self) -> usize {
        self.next
    }

    /// Every slot, the one used longest ago first: the order the GPU
    /// finishes their frames in.
    pub fn oldest_first(&self) -> impl Iterator<Item = usize> + use<> {
        let oldest = self.oldest();
        (0..FRAMES_IN_FLIGHT).map(move |i| (oldest + i) % FRAMES_IN_FLIGHT)
    }
}

/// What a batch needs from its pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineKind {
    /// Nearly everything: the plain fragment shader and blend.
    Plain,
    /// The fragment shader built with `TRANSFORMS`.
    Transforms,
    /// The blend per color channel, for LCD text.
    Lcd,
    /// The fragment shader built with `EFFECTS`, for effect instances
    /// (`Batch::effect`), with the plain blend.
    Effects,
    /// The same shader with the blend off: the instance writes the final pixel.
    Replace,
    /// The fragment shader built with `FILTERS`, with the blend off: a
    /// step of an SVG filter graph (`graph.rs`).
    Filter,
}

impl PipelineKind {
    /// The kinds a backend makes only when a frame first needs them.
    pub const LAZY: [PipelineKind; 5] = [PipelineKind::Transforms, PipelineKind::Lcd, PipelineKind::Effects, PipelineKind::Replace, PipelineKind::Filter];
    /// How many kinds there are (`kind as usize` is below this).
    pub const COUNT: usize = 6;
    /// Every kind, in the order of `kind as usize`.
    pub const ALL: [PipelineKind; PipelineKind::COUNT] = [PipelineKind::Plain, PipelineKind::Transforms, PipelineKind::Lcd, PipelineKind::Effects, PipelineKind::Replace, PipelineKind::Filter];

    /// The builder never sets `lcd` and `transformed` on one batch.
    pub fn of(batch: &Batch) -> PipelineKind {
        match (batch.effect, batch.lcd, batch.transformed) {
            (Effect::Over, ..) => PipelineKind::Effects,
            (Effect::Replace, ..) => PipelineKind::Replace,
            (Effect::Filter, ..) => PipelineKind::Filter,
            (_, true, _) => PipelineKind::Lcd,
            (_, false, true) => PipelineKind::Transforms,
            (_, false, false) => PipelineKind::Plain,
        }
    }
}

/// The pipelines the steps of `frame` need, by `kind as usize`: `[0]` for
/// the steps into the frame's target, `[1]` for the steps into pool
/// textures (which have the offscreen format). The plain pipeline for the
/// frame's target is always among them.
pub fn pipelines_needed(frame: &Frame) -> [[bool; PipelineKind::COUNT]; 2] {
    let mut needed = [[false; PipelineKind::COUNT]; 2];
    needed[0][PipelineKind::Plain as usize] = true;
    for step in frame.steps {
        if let Step::Draw { target, first, count, .. } = *step {
            for batch in &frame.batches[first as usize..(first + count) as usize] {
                needed[target.is_some() as usize][PipelineKind::of(batch) as usize] |= batch.count > 0;
            }
        }
    }
    needed
}

/// The color a step's target is cleared to, premultiplied r g b a.
/// `None`: keep what the target holds. `frame_clear` is the frame's clear
/// color, straight alpha 0xAARRGGBB.
pub fn clear_color(clear: Clear, frame_clear: u32) -> Option<[f32; 4]> {
    match clear {
        Clear::Load => None,
        Clear::Transparent => Some([0.0; 4]),
        Clear::Frame => Some(premultiplied_rgba(frame_clear)),
    }
}

/// The texture a batch reads in one of its two slots (mask, color).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageRef {
    /// The batch uses no texture here: bind an empty one.
    None,
    /// An atlas page, by index.
    Page(usize),
    /// A render target, by index into `Builder::targets`.
    Target(usize),
    /// A pool texture of the effect layers, by slot (`Frame::layers`).
    Layer(usize),
}

impl PageRef {
    pub fn of(page: u32) -> PageRef {
        match page {
            NO_PAGE => PageRef::None,
            p if p & TARGET_PAGE != 0 => PageRef::Target((p & !TARGET_PAGE) as usize),
            p if p & LAYER_PAGE != 0 => PageRef::Layer((p & !LAYER_PAGE) as usize),
            p => PageRef::Page(p as usize),
        }
    }
}

/// One draw call: 4 vertices (a triangle strip) times `count` instances,
/// starting at instance `first`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    pub pipeline: PipelineKind,
    /// The pipeline differs from the one of the draw call before: bind it.
    pub bind_pipeline: bool,
    pub mask: PageRef,
    pub color: PageRef,
    pub first: u32,
    pub count: u32,
}

/// The draw calls of a frame, in order: one per batch that is not empty.
pub fn draws(batches: &[Batch]) -> impl Iterator<Item = Draw> + '_ {
    let mut bound = None;
    batches.iter().filter(|b| b.count > 0).map(move |b| {
        let pipeline = PipelineKind::of(b);
        let bind_pipeline = bound.replace(pipeline) != Some(pipeline);
        Draw { pipeline, bind_pipeline, mask: PageRef::of(b.mask_page), color: PageRef::of(b.color_page), first: b.first, count: b.count }
    })
}

/// How many draw calls [`draws`] gives.
pub fn draw_count(batches: &[Batch]) -> usize {
    batches.iter().filter(|b| b.count > 0).count()
}

/// A straight alpha 0xAARRGGBB color as r g b a in 0..1.
pub fn straight_rgba(color: u32) -> [f32; 4] {
    let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    [channel(16), channel(8), channel(0), channel(24)]
}

/// A straight alpha 0xAARRGGBB color as premultiplied r g b a in 0..1: what
/// a target is cleared to.
pub fn premultiplied_rgba(color: u32) -> [f32; 4] {
    let [r, g, b, a] = straight_rgba(color);
    [r * a, g * a, b * a, a]
}

// ---- atlas uploads and read-back ----------------------------------------------

/// The changed region of one atlas page and its place in a staging buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageUpload {
    /// Index of the page in `Atlas::pages`.
    pub page: usize,
    /// The region in texels: x0, y0, x1, y1.
    pub rect: [u32; 4],
    /// Where the region's first row starts in the staging buffer.
    pub offset: usize,
    /// Bytes from one row to the next in the staging buffer.
    pub row_pitch: usize,
}

impl PageUpload {
    pub fn width(&self) -> u32 {
        self.rect[2] - self.rect[0]
    }

    pub fn height(&self) -> u32 {
        self.rect[3] - self.rect[1]
    }

    /// Copy the region's texels from `page` into the staging buffer.
    pub fn write(&self, page: &Page, staging: &mut [u8]) {
        let [x0, y0, x1, y1] = self.rect;
        for (i, y) in (y0..y1).enumerate() {
            let row = page.row(y, x0, x1);
            let at = self.offset + i * self.row_pitch;
            staging[at..at + row.len()].copy_from_slice(row);
        }
    }
}

/// Lay out the changed regions of all atlas pages in one staging buffer.
/// `uploads` gets one entry per changed region (it is cleared first): one
/// for a page, or a few for a page of pictures (`Page::dirty_parts`).
/// Rows start at multiples of `row_align` bytes from the region's start and
/// regions at multiples of `offset_align`: what the GPU API asks for.
/// Returns the size the staging buffer needs (0: nothing changed).
pub fn plan_uploads(atlas: &Atlas, row_align: usize, offset_align: usize, uploads: &mut Vec<PageUpload>) -> usize {
    uploads.clear();
    let mut offset = 0;
    for (index, page) in atlas.pages().iter().enumerate() {
        for &rect in page.dirty_parts() {
            let row_pitch = ((rect[2] - rect[0]) as usize * page.format().bytes_per_pixel()).next_multiple_of(row_align);
            uploads.push(PageUpload { page: index, rect, offset, row_pitch });
            offset = (offset + row_pitch * (rect[3] - rect[1]) as usize).next_multiple_of(offset_align);
        }
    }
    offset
}

/// Copy pixels the GPU wrote into a surface. `bytes` holds rows of B G R A
/// pixels (a little-endian 0xAARRGGBB, premultiplied), `row_pitch` bytes
/// from one row to the next.
pub fn read_back(surface: &mut Surface, bytes: &[u8], row_pitch: usize) {
    let width = surface.width() as usize;
    let (pixels, stride) = surface.pixels_mut();
    for (row, from) in pixels.chunks_mut(stride as usize).zip(bytes.chunks(row_pitch)) {
        for (to, px) in row.iter_mut().zip(from[..width * 4].as_chunks::<4>().0) {
            *to = u32::from_le_bytes(*px);
        }
    }
}

// ---- render targets -----------------------------------------------------------

/// How a render target gets its content when it is dirty. `P` is the
/// backend's pass type (see `RenderTargets::Pass`).
#[derive(Default)]
pub enum TargetFill<P> {
    /// Only by `render_to_target`.
    #[default]
    None,
    Scene(Scene3d),
    Custom(TargetRenderer<P>),
}

/// One render target. `T` is what the backend keeps for its texture.
pub struct TargetState<T, P> {
    /// `None` until a size is known.
    pub texture: Option<T>,
    pub width: u32,
    pub height: u32,
    /// The texture has content the UI can show.
    pub ready: bool,
    pub dirty: bool,
    /// The smaller mip levels hold the content of the first one.
    pub mipmapped: bool,
    pub fill: TargetFill<P>,
}

impl<T, P> Default for TargetState<T, P> {
    fn default() -> Self {
        TargetState { texture: None, width: 0, height: 0, ready: false, dirty: false, mipmapped: false, fill: TargetFill::None }
    }
}

impl<T, P> TargetState<T, P> {
    /// A scene or a custom renderer must draw before the target is shown.
    pub fn needs_fill(&self) -> bool {
        self.dirty && !matches!(self.fill, TargetFill::None)
    }

    /// The target was drawn: its first mip level has new content.
    pub fn filled(&mut self) {
        (self.ready, self.dirty, self.mipmapped) = (true, false, false);
    }
}

/// What a target needs in this frame: given to the backend's closure by
/// [`TargetTable::fill_shown`].
pub struct FillJob<'a, T, P> {
    pub texture: &'a T,
    pub width: u32,
    pub height: u32,
    /// False the first time and after a resize: the texture has no content.
    pub ready: bool,
    pub work: TargetWork<'a, P>,
}

/// The two things a frame can do to a target before the UI pass.
pub enum TargetWork<'a, P> {
    /// Run the scene or the custom renderer (never `TargetFill::None`).
    Fill(&'a mut TargetFill<P>),
    /// Make the smaller mip levels from the first one: the frame shows the
    /// target smaller than it is.
    Mipmaps,
}

/// The render targets of a backend by name, with the rules of
/// `RenderTargets` that are the same for every API.
pub struct TargetTable<T, P> {
    pub map: HashMap<String, TargetState<T, P>>,
}

impl<T, P> Default for TargetTable<T, P> {
    fn default() -> Self {
        TargetTable { map: HashMap::new() }
    }
}

impl<T, P> TargetTable<T, P> {
    /// The target has a texture of this size: `create_target` has nothing to do.
    pub fn has_size(&self, name: &str, width: u32, height: u32) -> bool {
        self.map.get(name).is_some_and(|t| t.texture.is_some() && (t.width, t.height) == (width, height))
    }

    /// An error when `name` would be one target too many ([`MAX_TARGETS`]).
    pub fn room_for(&self, name: &str) -> Result<(), String> {
        if !self.map.contains_key(name) && self.map.len() as u32 >= MAX_TARGETS {
            return Err(format!("more than {MAX_TARGETS} render targets"));
        }
        Ok(())
    }

    /// Inside a frame, before the UI pass: run the scenes and custom
    /// renderers of the dirty targets the frame shows.
    ///
    /// - `shown` is `Builder::targets`. `bindings` gets, for each of them,
    ///   what the UI pass binds to show it: `binding(texture)`, or `empty`
    ///   (a transparent texture) for a target without content.
    /// - `minified` is `Builder::targets_minified`: which of them the frame
    ///   shows smaller than they are.
    /// - `usable(texture)` is false for the texture the frame itself draws
    ///   into: a target cannot show itself.
    /// - `work(job)` records the pass that fills one target, or the commands
    ///   that make its mipmaps. An error stops the frame; the target still
    ///   counts as drawn, so a failing scene is not tried again in every frame.
    ///
    /// Mipmaps are made only for a target that is shown smaller and whose
    /// content changed since they were last made.
    ///
    /// Returns how many targets were filled.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_shown<B: Copy, E>(
        &mut self,
        shown: &[Arc<crate::Image>],
        minified: &[bool],
        bindings: &mut Vec<B>,
        empty: B,
        usable: impl Fn(&T) -> bool,
        binding: impl Fn(&T) -> B,
        mut work: impl FnMut(FillJob<T, P>) -> Result<(), E>,
    ) -> Result<usize, E> {
        bindings.clear();
        let mut filled = 0;
        for (image, minified) in shown.iter().zip(minified) {
            let target = image.target_name().and_then(|name| self.map.get_mut(&**name));
            let Some(target) = target else {
                bindings.push(empty);
                continue;
            };
            let Some(texture) = target.texture.as_ref().filter(|t| usable(t)) else {
                bindings.push(empty);
                continue;
            };
            let (width, height) = (target.width, target.height);
            if target.needs_fill() {
                let drawn = work(FillJob { texture, width, height, ready: target.ready, work: TargetWork::Fill(&mut target.fill) });
                (target.ready, target.dirty, target.mipmapped) = (true, false, false);
                drawn?;
                filled += 1;
            }
            if *minified && target.ready && !target.mipmapped {
                target.mipmapped = true;
                work(FillJob { texture, width, height, ready: true, work: TargetWork::Mipmaps })?;
            }
            bindings.push(if target.ready { binding(texture) } else { empty });
        }
        Ok(filled)
    }

    /// Inside a frame, after `fill_shown`: get the target `name` ready to
    /// be read back. A dirty target that the frame does not show is filled
    /// now with `work` (as in `fill_shown`; `filled` is counted up).
    /// `usable(texture)` is false for the texture the frame itself draws into.
    pub fn fill_for_read<E>(
        &mut self,
        name: &str,
        usable: impl Fn(&T) -> bool,
        filled: &mut usize,
        work: impl FnOnce(FillJob<T, P>) -> Result<(), E>,
    ) -> Result<ReadSource<'_, T>, E> {
        let Some(target) = self.map.get_mut(name) else { return Ok(ReadSource::Gone) };
        let Some(texture) = target.texture.as_ref() else { return Ok(ReadSource::Gone) };
        if !usable(texture) {
            return Ok(ReadSource::Later);
        }
        let (width, height) = (target.width, target.height);
        if target.needs_fill() {
            let drawn = work(FillJob { texture, width, height, ready: target.ready, work: TargetWork::Fill(&mut target.fill) });
            (target.ready, target.dirty, target.mipmapped) = (true, false, false);
            drawn?;
            *filled += 1;
        }
        Ok(if target.ready { ReadSource::Ready { texture, width, height } } else { ReadSource::Gone })
    }

    /// The target `name`, made empty when it is new.
    pub fn entry(&mut self, name: &str) -> &mut TargetState<T, P> {
        if !self.map.contains_key(name) {
            self.map.insert(name.to_string(), TargetState::default());
        }
        self.map.get_mut(name).expect("just added")
    }

    /// Give the target a new texture: its content is lost and it is dirty.
    /// Returns the old texture for the backend to free.
    pub fn set_texture(&mut self, name: &str, texture: T, width: u32, height: u32) -> Option<T> {
        let target = self.entry(name);
        let old = target.texture.replace(texture);
        (target.width, target.height, target.ready, target.dirty, target.mipmapped) = (width, height, false, true, false);
        old
    }

    pub fn size(&self, name: &str) -> Option<(u32, u32)> {
        self.map.get(name).filter(|t| t.texture.is_some()).map(|t| (t.width, t.height))
    }

    pub fn mark_dirty(&mut self, name: &str) {
        if let Some(target) = self.map.get_mut(name) {
            target.dirty = true;
        }
    }

    /// Set how the target is filled (the target may get its texture later).
    pub fn set_fill(&mut self, name: &str, fill: TargetFill<P>) {
        let target = self.entry(name);
        (target.fill, target.dirty) = (fill, true);
    }

    /// The size the shared 3D images need for this frame: the largest of
    /// the dirty scene targets among `shown`, if there is one.
    pub fn scene_size<'a>(&self, shown: impl Iterator<Item = &'a str>) -> Option<(u32, u32)> {
        self.scene_size_where(shown, |_| true)
    }

    /// [`TargetTable::scene_size`] for the scenes that `wanted` picks (for
    /// a backend with other images for scenes without anti-aliasing).
    pub fn scene_size_where<'a>(&self, shown: impl Iterator<Item = &'a str>, wanted: impl Fn(&Scene3d) -> bool) -> Option<(u32, u32)> {
        let mut size = None::<(u32, u32)>;
        for target in shown.filter_map(|name| self.map.get(name)) {
            if target.dirty && matches!(&target.fill, TargetFill::Scene(scene) if wanted(scene)) {
                let (w, h) = size.unwrap_or((0, 0));
                size = Some((w.max(target.width), h.max(target.height)));
            }
        }
        size
    }
}

/// What [`TargetTable::fill_for_read`] found.
pub enum ReadSource<'a, T> {
    /// No such target, or it never had content: the read gets no pixels.
    Gone,
    /// The frame draws into this target: read it in the next frame.
    Later,
    /// The first mip level of `texture` has the content to copy.
    Ready { texture: &'a T, width: u32, height: u32 },
}

// ---- reading targets back ---------------------------------------------------------

/// A request for pixels of a target (`RenderTargets::request_target_pixels`).
#[derive(Clone, Debug, PartialEq)]
pub struct TargetRead {
    pub ticket: u64,
    pub name: String,
    /// x, y, width, height.
    pub rect: [u32; 4],
}

impl TargetRead {
    /// The rectangle cut to a target of `width x height` pixels.
    pub fn clamped(&self, width: u32, height: u32) -> [u32; 4] {
        let [x, y, w, h] = self.rect;
        let (x, y) = (x.min(width), y.min(height));
        [x, y, w.min(width - x), h.min(height - y)]
    }
}

/// A read whose copy commands are in the frame of `slot`.
struct FlyingRead<B> {
    read: TargetRead,
    /// The read's rectangle, cut to the target: what is copied.
    rect: [u32; 4],
    /// Gets the pixels: BGRA bytes, premultiplied.
    buffer: B,
    slot: usize,
    /// The frame was given to the GPU.
    submitted: bool,
}

/// The reads of a backend, from the request to the answer. The rules are
/// the same for every API, so they are here. `B` is the backend's buffer
/// that the GPU copies the pixels into.
///
/// 1. `request` queues a read.
/// 2. The next frame takes the queue (`take_waiting`), records a copy for
///    each read and says so (`recorded`), or puts it back (`wait_more`),
///    or answers it without pixels (`answer_empty`).
/// 3. `submitted` when the frame was given to the GPU.
/// 4. The read is done when the GPU finished that frame: `collect` asks
///    the backend (a poll), and `slot_free` knows it (the backend waited
///    for the slot's frame to use the slot again).
/// 5. `take` hands out the answers.
pub struct TargetReads<B> {
    next_ticket: u64,
    waiting: Vec<TargetRead>,
    flying: Vec<FlyingRead<B>>,
    done: Vec<TargetPixels>,
}

impl<B> Default for TargetReads<B> {
    fn default() -> Self {
        TargetReads { next_ticket: 1, waiting: Vec::new(), flying: Vec::new(), done: Vec::new() }
    }
}

impl<B> TargetReads<B> {
    pub fn request(&mut self, name: &str, rect: [u32; 4]) -> u64 {
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.waiting.push(TargetRead { ticket, name: name.to_string(), rect });
        ticket
    }

    /// A frame has reads to record.
    pub fn has_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// The names of the targets with a waiting read.
    pub fn waiting_names(&self) -> impl Iterator<Item = &str> {
        self.waiting.iter().map(|r| &*r.name)
    }

    pub fn take_waiting(&mut self) -> Vec<TargetRead> {
        std::mem::take(&mut self.waiting)
    }

    /// The read cannot be recorded in this frame: the next one tries again.
    pub fn wait_more(&mut self, read: TargetRead) {
        self.waiting.push(read);
    }

    /// The target is gone or never had content: answer without pixels.
    pub fn answer_empty(&mut self, read: TargetRead) {
        self.done.push(TargetPixels { ticket: read.ticket, name: read.name, rect: [0; 4], pixels: Vec::new() });
    }

    /// The frame of `slot` copies the pixels of `rect` (the read's
    /// rectangle, cut to the target) into `buffer`.
    pub fn recorded(&mut self, read: TargetRead, rect: [u32; 4], buffer: B, slot: usize) {
        self.flying.push(FlyingRead { read, rect, buffer, slot, submitted: false });
    }

    /// The frame of `slot` was given to the GPU.
    pub fn submitted(&mut self, slot: usize) {
        self.flying.iter_mut().filter(|f| f.slot == slot).for_each(|f| f.submitted = true);
    }

    /// The GPU finished the last frame of `slot`, and the slot starts a new
    /// frame: its reads are done. `finish(buffer, width, height)` gives the
    /// pixels of a buffer and takes the buffer back. A frame that was
    /// recorded but never given to the GPU copied nothing: its reads wait
    /// again.
    pub fn slot_free(&mut self, slot: usize, finish: impl FnMut(B, u32, u32) -> Vec<u32>) {
        self.finish_where(|f| f.slot == slot, finish);
    }

    /// Without waiting: `finished(slot)` says if the GPU finished the frame
    /// of `slot`. See `slot_free` for `finish`.
    pub fn collect(&mut self, finished: impl Fn(usize) -> bool, finish: impl FnMut(B, u32, u32) -> Vec<u32>) {
        self.finish_where(|f| f.submitted && finished(f.slot), finish);
    }

    fn finish_where(&mut self, pick: impl Fn(&FlyingRead<B>) -> bool, mut finish: impl FnMut(B, u32, u32) -> Vec<u32>) {
        let mut i = 0;
        while i < self.flying.len() {
            if !pick(&self.flying[i]) {
                i += 1;
                continue;
            }
            // in the order of the requests
            let f = self.flying.remove(i);
            let colors = finish(f.buffer, f.rect[2], f.rect[3]);
            if f.submitted {
                self.done.push(TargetPixels { ticket: f.read.ticket, name: f.read.name, rect: f.rect, pixels: colors });
            } else {
                self.waiting.push(f.read);
            }
        }
    }

    /// The answers that are ready, oldest first.
    pub fn take(&mut self) -> Vec<TargetPixels> {
        let mut done = std::mem::take(&mut self.done);
        rf_util::sort::sort_by_key(&mut done, |d| d.ticket);
        done
    }

    /// Take every buffer out, for the backend to free. The GPU must be idle.
    pub fn drain(&mut self) -> impl Iterator<Item = B> + '_ {
        self.flying.drain(..).map(|f| f.buffer)
    }
}

/// The pixels of a target as the GPU copied them (B G R A bytes,
/// premultiplied alpha) as straight alpha 0xAARRGGBB. A color with alpha
/// 255 comes out as it is.
pub fn straight_pixels(bytes: &[u8]) -> Vec<u32> {
    let straight = |c: u8, a: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255);
    let pixel = |p: &[u8; 4]| {
        let [b, g, r, a] = *p;
        match a {
            255 => u32::from_le_bytes(*p),
            0 => 0,
            _ => (a as u32) << 24 | straight(r, a) << 16 | straight(g, a) << 8 | straight(b, a),
        }
    };
    bytes.as_chunks::<4>().0.iter().map(pixel).collect()
}


/// For a backend without a command that scales one mip level into the next
/// (Direct3D 12): the frame data to draw a target's mipmaps with the UI
/// pipeline. Level `i + 1` is level `i` drawn at half the size.
///
/// Instance `i` is the quad for level `i + 1`: a `KIND_TARGET` over the
/// whole level. Draw it into that level with a viewport of the level's size
/// (`mip::level_size`), with level `i` alone bound as the color texture.
/// The quad reads the middle of each 2x2 block of level `i`: their mean.
/// Every instance uses the one clip entry, which cuts nothing.
pub fn mipmap_quads(width: u32, height: u32) -> (Vec<Instance>, Clip) {
    let quad = |level: u32| {
        let (w, h) = crate::mip::level_size(width, height, level);
        Instance { rect: [0.0, 0.0, w as f32, h as f32], color0: 0xFFFF_FFFF, kind: super::KIND_TARGET, ..Instance::default() }
    };
    let clip = Clip {
        bounds: EVERYTHING,
        round: EVERYTHING,
        local: EVERYTHING,
        transform: [1.0, 0.0, 0.0, 1.0],
        offset: [0.0; 2],
        radius: 0.0,
        transformed: 0.0,
        round_space: [1.0, 0.0, 0.0, 1.0],
        round_offset: [0.0; 2],
        perspective: [0.0; 2],
        cut: [0.0; 4],
    };
    ((1..crate::mip::level_count(width, height)).map(quad).collect(), clip)
}

// ---- pool textures of the effect layers -----------------------------------------

/// The pool textures of a backend, by slot (see `layers.rs`). `T` is what
/// the backend keeps for a texture: a color target the UI pipeline can also
/// read, in the format of offscreen frames (BGRA8, not sRGB).
pub struct LayerTextures<T> {
    textures: Vec<Option<(T, LayerTexture)>>,
}

impl<T> Default for LayerTextures<T> {
    fn default() -> Self {
        LayerTextures { textures: Vec::new() }
    }
}

impl<T> LayerTextures<T> {
    /// True when `sync` would make or free a texture. A backend that must
    /// wait for the GPU before it frees one asks this first.
    pub fn changes(&self, wanted: &[LayerTexture]) -> bool {
        let have = |i: usize| self.textures.get(i).and_then(|t| t.as_ref()).map_or(LayerTexture::default(), |t| t.1);
        (0..wanted.len().max(self.textures.len())).any(|i| have(i) != wanted.get(i).copied().unwrap_or_default())
    }

    /// Make the textures match `wanted` (`Frame::layers`): `create(width,
    /// height)` for a slot that needs one, `destroy` for one that has the
    /// wrong size or is not needed any more. In a steady frame it does nothing.
    /// `context` is given to both (the backend's device).
    pub fn sync<C, E>(
        &mut self,
        context: &mut C,
        wanted: &[LayerTexture],
        mut create: impl FnMut(&mut C, u32, u32) -> Result<T, E>,
        mut destroy: impl FnMut(&mut C, T),
    ) -> Result<(), E> {
        if self.textures.len() < wanted.len() {
            self.textures.resize_with(wanted.len(), || None);
        }
        for (i, slot) in self.textures.iter_mut().enumerate() {
            let want = wanted.get(i).copied().unwrap_or_default();
            if slot.as_ref().map_or(LayerTexture::default(), |t| t.1) == want {
                continue;
            }
            if let Some((old, _)) = slot.take() {
                destroy(context, old);
            }
            if want.width > 0 {
                *slot = Some((create(context, want.width, want.height)?, want));
            }
        }
        Ok(())
    }

    /// True when no slot has a texture.
    pub fn is_empty(&self) -> bool {
        self.textures.iter().all(|t| t.is_none())
    }

    /// The texture of `slot`.
    pub fn get(&self, slot: usize) -> Option<&T> {
        self.textures.get(slot).and_then(|t| t.as_ref()).map(|t| &t.0)
    }

    pub fn get_mut(&mut self, slot: usize) -> Option<&mut T> {
        self.textures.get_mut(slot).and_then(|t| t.as_mut()).map(|t| &mut t.0)
    }

    /// The textures of two different slots: `from` to read, `to` to write
    /// (a copy between them). `None` when one is missing or both are one.
    pub fn pair(&mut self, from: usize, to: usize) -> Option<(&T, &mut T)> {
        if from == to || from.max(to) >= self.textures.len() {
            return None;
        }
        let (low, high) = self.textures.split_at_mut(from.max(to));
        let (a, b) = (low[from.min(to)].as_mut()?, high[0].as_mut()?);
        Some(if from < to { (&a.0, &mut b.0) } else { (&b.0, &mut a.0) })
    }

    /// Take every texture out, for the backend to free.
    pub fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.textures.drain(..).flatten().map(|t| t.0)
    }
}

// ---- the built-in 3D pipeline ---------------------------------------------------
//
// The vertex format, the data of a draw call and the states are in
// `crate::mesh3d`, shared with the CPU renderer. Here: the meshes on the GPU.

/// What a renderer made from things the app shares by `Arc` (meshes,
/// textures): made once, found again by the `Arc` pointer (and a kind
/// `K`), and freed some frames after the app dropped the `Arc`.
pub struct ArcCache<T, K, B> {
    entries: Vec<ArcEntry<T, K, B>>,
    /// Counts the frames that draw scenes.
    frame: u64,
}

struct ArcEntry<T, K, B> {
    owner: Arc<T>,
    kind: K,
    value: B,
    /// The frame (of the cache) that used it last.
    last_used: u64,
}

impl<T, K, B> Default for ArcCache<T, K, B> {
    fn default() -> Self {
        ArcCache { entries: Vec::new(), frame: 0 }
    }
}

impl<T, K: PartialEq, B> ArcCache<T, K, B> {
    /// Call once per frame that draws scenes. Frees (with `free`) every
    /// entry that only this cache holds and that was not used for more
    /// than `in_flight + 1` frames: the GPU is done with it.
    pub fn begin_frame(&mut self, in_flight: usize, mut free: impl FnMut(&mut B)) {
        self.frame += 1;
        let frame = self.frame;
        let stale = |e: &ArcEntry<T, K, B>| frame - e.last_used > in_flight as u64 + 1;
        if !self.entries.iter().any(stale) {
            return;
        }
        // Only the cache holds an `Arc` when all its owners are entries
        // here: there is one per kind.
        let own = |e: &ArcEntry<T, K, B>| self.entries.iter().filter(|o| Arc::ptr_eq(&o.owner, &e.owner)).count();
        let mut gone = self.entries.iter().map(|e| stale(e) && Arc::strong_count(&e.owner) <= own(e)).collect::<Vec<bool>>().into_iter();
        self.entries.retain_mut(|e| {
            let keep = !gone.next().unwrap_or(false);
            if !keep {
                free(&mut e.value);
            }
            keep
        });
    }

    /// The frame count of the cache (it goes up in `begin_frame`).
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Index of the entry for `owner` and `kind`. A new one is made with `make`.
    pub fn get<E>(&mut self, owner: &Arc<T>, kind: K, make: impl FnOnce() -> Result<B, E>) -> Result<usize, E> {
        if let Some(i) = self.entries.iter().position(|e| e.kind == kind && Arc::ptr_eq(&e.owner, owner)) {
            self.entries[i].last_used = self.frame;
            return Ok(i);
        }
        let value = make()?;
        self.entries.push(ArcEntry { owner: owner.clone(), kind, value, last_used: self.frame });
        Ok(self.entries.len() - 1)
    }

    pub fn value(&self, index: usize) -> &B {
        &self.entries[index].value
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut B> {
        self.entries.iter_mut().map(|e| &mut e.value)
    }

    /// Take every entry out, for the owner of the cache to free.
    pub fn drain(&mut self) -> impl Iterator<Item = B> + '_ {
        self.entries.drain(..).map(|e| e.value)
    }
}

/// The textures of 3D draws a renderer has made, by `Arc` pointer. Every
/// target (every 3D view) of a renderer shares them: a picture is uploaded
/// once.
pub type TextureCache<B> = ArcCache<Texture3d, (), B>;

/// How many ways there are to read a texture of a 3D draw: three wraps for
/// u, three for v, smooth or nearest. A backend makes one sampler for each
/// way it meets.
pub const SAMPLER_KINDS: usize = 18;

/// Which way `texture` is read: a number below [`SAMPLER_KINDS`].
pub fn sampler_kind(texture: &Texture3d) -> usize {
    texture.wrap[0] as usize * 6 + texture.wrap[1] as usize * 2 + texture.nearest as usize
}

/// The way of reading a texture that [`sampler_kind`] numbers `kind`:
/// the wrap of u and v, and whether it is nearest.
pub fn sampler_of_kind(kind: usize) -> ([crate::scene3d::Wrap; 2], bool) {
    use crate::scene3d::Wrap;
    let wrap = |n: usize| [Wrap::Repeat, Wrap::Clamp, Wrap::Mirror][n % 3];
    ([wrap(kind / 6), wrap(kind / 2 % 3)], kind % 2 == 1)
}

/// The map of a material that has none: one white texel.
pub fn white_texture() -> Arc<Texture3d> {
    Arc::new(Texture3d::new(1, 1, vec![0xFFFF_FFFF]))
}

/// The materials of 3D draws a renderer has made, by `Arc` pointer.
pub type MaterialCache<B> = ArcCache<Material3d, (), B>;

/// A mesh on the GPU: `buffer` holds the vertices, then the indices.
pub struct CachedMesh<B> {
    pub buffer: B,
    /// Where the indices start in the buffer, in bytes.
    pub index_offset: usize,
    /// How many indices to draw (lines and points are uploaded as quads).
    pub index_count: u32,
}

/// The meshes a backend has uploaded. A mesh is uploaded once for each
/// kind of primitive it is drawn as (triangles, lines, points) and found
/// again by its `Arc` pointer; it is freed some frames after the app
/// dropped it.
pub struct MeshCache<B> {
    meshes: ArcCache<Mesh, PrimitiveKind, CachedMesh<B>>,
}

impl<B> Default for MeshCache<B> {
    fn default() -> Self {
        MeshCache { meshes: ArcCache::default() }
    }
}

impl<B> MeshCache<B> {
    /// Call once per frame that draws scenes. Frees (with `free`) every mesh
    /// that only this cache holds and that was not drawn for more than
    /// `in_flight + 1` frames: the GPU is done with it.
    pub fn begin_frame(&mut self, in_flight: usize, mut free: impl FnMut(&mut B)) {
        self.meshes.begin_frame(in_flight, |m| free(&mut m.buffer));
    }

    /// Index of the GPU copy of `mesh` drawn as `kind`. A new mesh is
    /// uploaded with `upload(vertices, indices)`, which makes one buffer
    /// with both.
    pub fn get<E>(&mut self, mesh: &Arc<Mesh>, kind: PrimitiveKind, upload: impl FnOnce(&[u8], &[u8]) -> Result<B, E>) -> Result<usize, E> {
        self.meshes.get(mesh, kind, || {
            let mut vertices: Vec<MeshVertex> = Vec::new();
            expand_vertices(mesh, kind, |v| vertices.push(v));
            let indices = expand_indices(mesh, kind);
            let (vertex_bytes, index_bytes) = (super::as_bytes(&vertices), super::as_bytes(&indices));
            Ok(CachedMesh { buffer: upload(vertex_bytes, index_bytes)?, index_offset: vertex_bytes.len(), index_count: indices.len() as u32 })
        })
    }

    pub fn mesh(&self, index: usize) -> &CachedMesh<B> {
        self.meshes.value(index)
    }

    /// Take every mesh out, for the backend to free.
    pub fn drain(&mut self) -> impl Iterator<Item = B> + '_ {
        self.meshes.drain().map(|m| m.buffer)
    }
}

// ---- GPU zones for the profiler --------------------------------------------------
//
// GPU timing for the profiler (rf-trace), the part every backend shares:
// which zones a frame has, which timestamp query belongs to which zone,
// and how GPU ticks become times on the CPU clock of the trace.
//
// A backend owns the timestamp queries. It asks `GpuZones` where to write
// a timestamp, writes it with its API, reads the results back when the
// frame is done and gives them to `GpuZones::emit`.
//
// - While tracing is on, a frame writes a timestamp before and after each
//   part (uploads, each render target fill, the UI pass). Each frame in
//   flight has its own `GPU_QUERIES` queries: frame `slot` uses the queries
//   from `slot * QUERIES`.
// - GPU ticks are mapped to the CPU clock with a pair of readings of both
//   clocks at the same moment (`GpuZones::set_sync`). The backend reads
//   one for every traced frame: a GPU's tick rate is only known to about
//   0.01 %, which would be 50 us after half a second. Without a pair the
//   submit times place the frames (`SubmitClock`).
// - The zones go to a lane called "GPU" (`rf_trace::LaneKind::Gpu`). The
//   zone of a whole frame is tied to the CPU frame that recorded it
//   (`rf_trace::frame_number`, `Lane::frame_zone`): with vsync a frame's GPU
//   work shows under that frame even when it runs during the next one.
// - A tool's picture drawn over the frame (the profiler's overlay) has its
//   own zone on the lane "GPU tools" (`LaneKind::GpuTool`, `begin_tool`),
//   so the profiler can leave it out of the app's GPU time.
//
// While tracing is off nothing here runs: no queries are written or read.

/// Timestamps per frame: 63 zones and one spare.
pub const GPU_QUERIES: u32 = 128;

/// A zone of one frame: its name, its two queries, how deep it is nested.
struct GpuZone {
    site: &'static Site,
    begin: u32,
    end: Option<u32>,
    depth: u16,
    /// A tool's work: it goes to the tool lane.
    tool: bool,
}

#[derive(Default)]
struct FrameZones {
    zones: Vec<GpuZone>,
    /// Indices into `zones` of the open ones.
    open: Vec<usize>,
    used: u32,
    /// Timestamps are written into this frame.
    active: bool,
    /// The frame was submitted and its results were not read yet.
    pending: bool,
    /// The CPU clock just before the frame was submitted.
    submit_ns: u64,
    /// The number of the submit (`GpuZones::submits`): the order of the frames.
    submit: u64,
    /// The CPU frame that recorded it (`rf_trace::frame_number`).
    frame: u64,
    /// When the CPU saw the frame done, if a wait for it blocked (CPU ns).
    seen_done: Option<u64>,
    /// When the CPU saw the frame done, blocked or not (CPU ns).
    done_by: Option<u64>,
    /// The same moment on both clocks, read when the frame was recorded:
    /// (GPU ticks, CPU ns).
    sync: Option<(u64, u64)>,
}

/// The GPU zones of the frames in flight.
pub struct GpuZones {
    /// Nanoseconds per GPU tick.
    period: f64,
    /// The bits of a timestamp that count.
    mask: u64,
    lane: Lane,
    /// Tools' work (see [`GpuZones::begin_tool`]).
    tool_lane: Lane,
    frames: Vec<FrameZones>,
    /// Places frames that have no clock pair.
    submit_clock: SubmitClock,
    /// Frames submitted so far.
    submits: u64,
    /// All of this renderer's work is a tool's (see [`GpuZones::set_tool`]).
    tool: bool,
}

impl GpuZones {
    /// `frames` slots. `period` is nanoseconds per GPU tick and `valid_bits`
    /// how many bits of a timestamp count (64 for all).
    pub fn new(frames: usize, period: f64, valid_bits: u32) -> GpuZones {
        GpuZones {
            period,
            mask: if valid_bits >= 64 { u64::MAX } else { (1u64 << valid_bits) - 1 },
            lane: Lane::new("GPU", LaneKind::Gpu),
            tool_lane: Lane::new("GPU tools", LaneKind::GpuTool),
            frames: (0..frames).map(|_| FrameZones::default()).collect(),
            submit_clock: SubmitClock::default(),
            submits: 0,
            tool: false,
        }
    }

    /// Make all zones a tool's: the renderer draws a tool's own window
    /// (the profiler's). They go to the lane "GPU tools" and are not tied
    /// to the app's frames, so they never count as the app's GPU time.
    pub fn set_tool(&mut self, on: bool) {
        self.tool = on;
    }

    /// The bits of a timestamp that count.
    pub fn mask(&self) -> u64 {
        self.mask
    }

    /// Start the frame in `slot`. True when tracing is on: the backend then
    /// resets the slot's queries, reads the clocks ([`set_sync`](Self::set_sync))
    /// and opens the frame's zone with [`begin`](Self::begin).
    pub fn begin_frame(&mut self, slot: usize) -> bool {
        let frame = &mut self.frames[slot];
        // results that were not read by now are dropped: the queries are used again
        *frame = FrameZones { zones: std::mem::take(&mut frame.zones), open: std::mem::take(&mut frame.open), ..FrameZones::default() };
        frame.zones.clear();
        frame.open.clear();
        frame.active = rf_trace::enabled();
        frame.frame = rf_trace::frame_number();
        frame.active
    }

    /// The same moment on both clocks: (GPU ticks, CPU ns of the trace).
    pub fn set_sync(&mut self, slot: usize, sync: Option<(u64, u64)>) {
        self.frames[slot].sync = sync.map(|(gpu, cpu)| (gpu & self.mask, cpu));
    }

    /// Open a zone: the GPU work recorded from here to the matching
    /// [`end`](Self::end). Returns the query (counted from the slot's first
    /// one) to write a timestamp into now, or `None` (tracing is off, or
    /// the frame has no query left).
    pub fn begin(&mut self, slot: usize, site: &'static Site) -> Option<u32> {
        self.open(slot, site, false)
    }

    /// Open a zone of a tool's work (the profiler's overlay): it goes to
    /// the lane "GPU tools" and does not count as the app's GPU time.
    /// Closed by [`end`](Self::end) like any zone.
    pub fn begin_tool(&mut self, slot: usize, site: &'static Site) -> Option<u32> {
        self.open(slot, site, true)
    }

    fn open(&mut self, slot: usize, site: &'static Site, tool: bool) -> Option<u32> {
        let tool = tool || self.tool;
        let frame = &mut self.frames[slot];
        // room for this zone's two timestamps and the ends of the open ones
        if !frame.active || frame.used + 2 + frame.open.len() as u32 > GPU_QUERIES {
            return None;
        }
        // a tool's zones nest among themselves, on their own lane
        let depth = frame.open.iter().filter(|&&z| frame.zones[z].tool == tool).count() as u16;
        frame.open.push(frame.zones.len());
        frame.zones.push(GpuZone { site, begin: frame.used, end: None, depth, tool });
        frame.used += 1;
        Some(frame.used - 1)
    }

    /// Close the zone opened last. Returns the query to write a timestamp
    /// into now, or `None` when no zone is open.
    pub fn end(&mut self, slot: usize) -> Option<u32> {
        let frame = &mut self.frames[slot];
        let zone = frame.open.pop()?;
        frame.zones[zone].end = Some(frame.used);
        frame.used += 1;
        Some(frame.used - 1)
    }

    /// Queries the frame in `slot` wrote so far.
    pub fn used(&self, slot: usize) -> u32 {
        self.frames[slot].used
    }

    /// The frame in `slot` was given to the GPU.
    pub fn submitted(&mut self, slot: usize) {
        self.submitted_at(slot, rf_trace::now_ns());
    }

    /// The frame in `slot` was given to the GPU. `submit_ns`: the CPU clock
    /// just before the submit call (the GPU cannot start before it).
    pub fn submitted_at(&mut self, slot: usize, submit_ns: u64) {
        self.submits += 1;
        let frame = &mut self.frames[slot];
        frame.pending = frame.active && frame.used > 0;
        frame.active = false;
        frame.submit_ns = submit_ns;
        frame.submit = self.submits;
    }

    /// The CPU waited for the frame in `slot` and saw it done at `ns`.
    /// `blocked`: the wait blocked, so the frame ended just before; that
    /// narrows down where frames without a clock pair are placed. A wait
    /// that did not block says only that the frame ended before `ns`
    /// (maybe long before): such a frame is never placed to end later.
    pub fn seen_done(&mut self, slot: usize, ns: u64, blocked: bool) {
        let frame = &mut self.frames[slot];
        frame.done_by = Some(ns);
        if blocked {
            frame.seen_done = Some(ns);
        }
    }

    /// How many results of the frame in `slot` wait to be read (`None`:
    /// nothing to read).
    pub fn pending(&self, slot: usize) -> Option<u32> {
        let frame = &self.frames[slot];
        frame.pending.then_some(frame.used)
    }

    /// The slot of the oldest frame with results to read that was submitted
    /// after the frame `after` (0: any), and its number. A `collect` reads
    /// the frames in this order: frames are placed one after the other, so
    /// a frame is never read before an older one (the order of the slots
    /// is not the order of the frames).
    pub fn oldest_pending(&self, after: u64) -> Option<(usize, u64)> {
        self.frames.iter().enumerate().filter(|(_, f)| f.pending && f.submit > after).min_by_key(|(_, f)| f.submit).map(|(slot, f)| (slot, f.submit))
    }

    /// The results of the frame in `slot` are lost: do not wait for them.
    pub fn discard(&mut self, slot: usize) {
        self.frames[slot].pending = false;
    }

    /// Add the zones of the frame in `slot` to the GPU lanes. `results` are
    /// the timestamps of its queries, in GPU ticks.
    pub fn emit(&mut self, slot: usize, results: &[u64]) {
        let frame = &mut self.frames[slot];
        frame.pending = false;
        let (mask, period) = (self.mask, self.period);
        let ticks = |query: u32| results.get(query as usize).copied().unwrap_or(0) & mask;
        // GPU ticks to CPU ns: from the clock comparison, or from the submit times
        let (gpu0, cpu0) = match frame.sync {
            Some(sync) => sync,
            None => {
                // the end of the whole frame's zone is its last timestamp
                let last = frame.zones.first().and_then(|z| z.end).map(ticks);
                if let (Some(seen), Some(last)) = (frame.seen_done, last) {
                    self.submit_clock.finished(last, seen, period, mask);
                }
                // (the latest start that still ends before the CPU saw it done)
                let latest = frame.done_by.zip(last).map(|(done, last)| done as f64 - ticks_between(ticks(0), last, mask) as f64 * period);
                self.submit_clock.place(ticks(0), frame.submit_ns, latest, period, mask)
            }
        };
        let to_cpu = |t: u64| (cpu0 as f64 + ticks_between(gpu0, t, mask) as f64 * period).max(0.0) as u64;
        for zone in &frame.zones {
            let Some(end) = zone.end else { continue };
            let (start, end) = (to_cpu(ticks(zone.begin)), to_cpu(ticks(end)));
            let lane = if zone.tool { &mut self.tool_lane } else { &mut self.lane };
            // a tool window's frames are not the app's: not tied to a frame
            if zone.depth == 0 && !self.tool {
                lane.frame_zone(zone.site, start, end.max(start), frame.frame);
            } else {
                lane.zone(zone.site, start, end.max(start), zone.depth);
            }
        }
    }
}

/// GPU ticks from `from` to `to` on a clock with `mask` bits, which may
/// wrap: negative when `to` is earlier.
fn ticks_between(from: u64, to: u64, mask: u64) -> i64 {
    let ahead = to.wrapping_sub(from) & mask;
    if ahead > mask / 2 { -((from.wrapping_sub(to) & mask) as i64) } else { ahead as i64 }
}

/// How fast the two clocks may drift apart: the GPU's tick rate is only
/// known to about 0.01 %.
const DRIFT: f64 = 1e-4;
/// An upper bound older than this (CPU ns) is not used: its drift
/// allowance would be larger than what it tells.
const HIGH_AGE: f64 = 1e9;

/// Places GPU times on the CPU clock without a pair of clock readings
/// (a Vulkan GPU without `VK_EXT_calibrated_timestamps`).
///
/// - A frame cannot start on the GPU before it was submitted, so each
///   frame gives a lower bound for where the GPU clock is. The largest
///   bound seen is kept. Frames that find the GPU idle (most frames) give
///   a bound that is right to within the time the submit call takes to
///   start the work. A frame that waited behind earlier GPU work starts
///   later than its submit, and is placed there.
/// - When the CPU waits for a frame and the wait blocks, the frame's end
///   was at the latest when the wait returned: an upper bound. While a
///   recent one is known, a frame is put in the middle between the bounds
///   (the submit call can take long, under a validation layer 70 us).
///   A wait that did not block is not a bound for other frames (the frame
///   may have ended long before), but its own frame never ends after it.
/// - The GPU's tick rate is not exact: an old bound is widened by
///   [`DRIFT`] of the time since it was found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SubmitClock {
    /// GPU ticks and a CPU time (ns) they are at least at.
    low: Option<(u64, f64)>,
    /// GPU ticks and a CPU time (ns) they are at most at.
    high: Option<(u64, f64)>,
}

impl SubmitClock {
    /// The CPU time of the GPU tick `t`, by the bound `(gpu, cpu)`, widened
    /// for drift towards `widen` (-1: earlier, for a lower bound; 1: later).
    fn by(bound: (u64, f64), t: u64, period: f64, mask: u64, widen: f64) -> f64 {
        let since = ticks_between(bound.0, t, mask) as f64 * period;
        bound.1 + since + widen * DRIFT * since.abs()
    }

    /// A frame's last timestamp (`last`, GPU ticks) was written by the
    /// time the CPU saw the frame done (`seen_ns`).
    fn finished(&mut self, last: u64, seen_ns: u64, period: f64, mask: u64) {
        if self.high.is_none_or(|h| (seen_ns as f64) < SubmitClock::by(h, last, period, mask, 1.0)) {
            self.high = Some((last, seen_ns as f64));
        }
    }

    /// The CPU time of `first` (the GPU ticks of a frame's first
    /// timestamp) for a frame submitted at `submit_ns`: (`first`, CPU ns).
    /// `latest`: the frame must start by then (CPU ns) to end before the
    /// CPU saw it done.
    fn place(&mut self, first: u64, submit_ns: u64, latest: Option<f64>, period: f64, mask: u64) -> (u64, u64) {
        let submit = submit_ns as f64;
        let low = match self.low.map(|l| SubmitClock::by(l, first, period, mask, -1.0)) {
            // the frame waited on the GPU: it starts later than its submit
            Some(at) if at >= submit => at,
            // a new, higher bound
            _ => {
                self.low = Some((first, submit));
                submit
            }
        };
        if self.high.is_some_and(|h| submit - h.1 > HIGH_AGE) {
            self.high = None;
        }
        let mut at = match self.high.map(|h| SubmitClock::by(h, first, period, mask, 1.0)) {
            Some(high) if high >= low => (low + high) / 2.0,
            _ => low,
        };
        // An upper bound found by an earlier frame holds for this one too,
        // but it is as late as the CPU was then: when this frame's own wait
        // saw it done sooner, the frame ended before that.
        if let Some(latest) = latest {
            at = at.min(latest.max(low));
        }
        (first, at.max(0.0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(first: u32, count: u32, mask_page: u32, color_page: u32, transformed: bool, lcd: bool) -> Batch {
        Batch { first, count, mask_page, color_page, transformed, lcd, effect: crate::gpu::Effect::None, bounds: crate::gpu::NOTHING }
    }

    #[test]
    fn draws_skip_empty_batches_and_bind_a_pipeline_only_when_it_changes() {
        let batches = [
            batch(0, 3, NO_PAGE, NO_PAGE, false, false),
            batch(3, 0, NO_PAGE, NO_PAGE, false, false),
            batch(3, 2, 1, TARGET_PAGE | 2, false, false),
            batch(5, 1, 0, 4, true, false),
            batch(6, 1, 0, 4, false, true),
        ];
        let all: Vec<Draw> = draws(&batches).collect();
        assert_eq!(all.len(), draw_count(&batches));
        assert_eq!(all.iter().map(|d| d.bind_pipeline).collect::<Vec<_>>(), [true, false, true, true]);
        assert_eq!(all.iter().map(|d| d.pipeline).collect::<Vec<_>>(), [PipelineKind::Plain, PipelineKind::Plain, PipelineKind::Transforms, PipelineKind::Lcd]);
        assert_eq!((all[0].mask, all[0].color), (PageRef::None, PageRef::None));
        assert_eq!((all[1].mask, all[1].color, all[1].first, all[1].count), (PageRef::Page(1), PageRef::Target(2), 3, 2));
    }

    #[test]
    fn only_dirty_targets_with_a_fill_are_filled() {
        use crate::Image;
        use crate::scene3d::Scene3d;
        let mut t = TargetTable::<u32, ()>::default();
        t.set_texture("scene", 1, 30, 20);
        t.set_fill("scene", TargetFill::Scene(Scene3d::default()));
        t.set_texture("plain", 2, 10, 10); // dirty, but nothing fills it
        t.set_texture("self", 3, 10, 10);
        t.set_fill("self", TargetFill::Scene(Scene3d::default()));
        let frame: Vec<Arc<Image>> = ["scene", "plain", "missing", "self"].iter().map(|n| Arc::new(Image::target(n, 8, 8))).collect();
        let mut bindings = Vec::new();
        let mut calls = Vec::new();
        let minified = std::cell::Cell::new([false; 4]);
        let mipmaps = std::cell::RefCell::new(Vec::new());
        let run = |t: &mut TargetTable<u32, ()>, bindings: &mut Vec<u32>, calls: &mut Vec<(u32, bool)>| {
            t.fill_shown(&frame, &minified.get(), bindings, 0, |tex| *tex != 3, |tex| *tex * 10, |job| {
                match job.work {
                    TargetWork::Fill(_) => calls.push((*job.texture, job.ready)),
                    TargetWork::Mipmaps => mipmaps.borrow_mut().push(*job.texture),
                }
                Ok::<(), ()>(())
            })
        };
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        // "plain" has no content yet, "self" is the frame's own texture
        assert_eq!((bindings.clone(), calls.clone()), (vec![10, 0, 0, 0], vec![(1, false)]));
        // not dirty: nothing runs
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(0));
        assert_eq!(calls.len(), 1);
        t.map.get_mut("plain").unwrap().filled();
        t.mark_dirty("scene");
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        assert_eq!((bindings.clone(), calls.clone()), (vec![10, 20, 0, 0], vec![(1, false), (1, true)]));
        // Mipmaps: only for a target shown smaller, once per new content,
        // and never for one without content.
        assert!(mipmaps.borrow().is_empty(), "no frame showed a target smaller so far");
        minified.set([true, false, true, true]);
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(0));
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(0));
        assert_eq!(*mipmaps.borrow(), [1]);
        t.mark_dirty("scene");
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        assert_eq!(*mipmaps.borrow(), [1, 1], "made again after the fill");
        t.mark_dirty("scene");
        let failed = t.fill_shown(&frame, &[false; 4], &mut Vec::new(), 0, |_| true, |tex| *tex, |_| Err("no"));
        assert_eq!(failed, Err("no"));
        assert!(!t.map["scene"].dirty, "a failed fill is not tried again");
        assert!(t.room_for("new").is_ok());
    }

    #[test]
    fn mipmap_quads_cover_each_level() {
        let (quads, clip) = mipmap_quads(40, 12);
        // 40x12, then 20x6, 10x3, 5x1, 2x1, 1x1
        let sizes: Vec<[f32; 2]> = quads.iter().map(|q| [q.rect[2], q.rect[3]]).collect();
        assert_eq!(sizes, [[20.0, 6.0], [10.0, 3.0], [5.0, 1.0], [2.0, 1.0], [1.0, 1.0]]);
        assert!(quads.iter().all(|q| (q.kind, q.clip, q.radius, q.color0) == (crate::gpu::KIND_TARGET, 0, 0.0, 0xFFFF_FFFF)));
        assert_eq!((clip.transformed, clip.bounds), (0.0, EVERYTHING));
        assert!(mipmap_quads(1, 1).0.is_empty());
    }

    #[test]
    fn frames_take_the_slots_in_turn() {
        let mut ring = FrameRing::default();
        let slots: Vec<usize> = (0..FRAMES_IN_FLIGHT * 2).map(|_| ring.advance()).collect();
        assert_eq!(slots[..FRAMES_IN_FLIGHT], slots[FRAMES_IN_FLIGHT..]);
        assert_eq!(slots[0], 0);
        // the next frame takes the slot used longest ago
        let last = ring.advance();
        let order: Vec<usize> = ring.oldest_first().collect();
        assert_eq!((order.len(), *order.last().unwrap()), (FRAMES_IN_FLIGHT, last));
        assert_eq!((ring.oldest(), ring.advance()), (order[0], order[0]));
    }

    /// GPU frames at a known truth (GPU clock = CPU clock + 5 s), placed
    /// by the submit clock. Returns the worst error and the frames as placed.
    fn run_clock(frames: u64, mut frame: impl FnMut(u64) -> (u64, u64, u64, Option<(u64, bool)>)) -> (i64, Vec<(u64, u64)>) {
        let offset = 5_000_000_000u64;
        let mut clock = SubmitClock::default();
        let (mut worst, mut placed) = (0i64, Vec::new());
        for i in 0..frames {
            // (submit, GPU start, GPU end, when the CPU saw it done and
            // whether its wait blocked)
            let (submit, start, end, seen) = frame(i);
            if let Some((seen, true)) = seen {
                clock.finished(end + offset, seen, 1.0, u64::MAX);
            }
            let latest = seen.map(|(seen, _)| seen as f64 - (end - start) as f64);
            let (gpu, cpu) = clock.place(start + offset, submit, latest, 1.0, u64::MAX);
            let at = cpu as i64 + (start + offset) as i64 - gpu as i64;
            worst = worst.max((at - start as i64).abs());
            placed.push((at as u64, at as u64 + (end - start)));
        }
        (worst, placed)
    }

    /// Some frames wait behind earlier GPU work (a GPU-bound app); the CPU
    /// never waits for a frame (vsync).
    #[test]
    fn frames_that_wait_on_the_gpu_are_placed_where_they_ran() {
        let mut gpu_free = 0u64; // when the GPU finishes its queue
        let (worst, placed) = run_clock(400, |i| {
            let submit = 1_000_000 + i * 4_000_000; // a frame every 4 ms
            // the driver needs 5..25 us to start the work; frames of 6 ms
            // in every fourth group of ten make the GPU fall behind
            let latency = 5_000 + (i * 7919 % 20) * 1_000;
            let busy = if (i / 10) % 4 == 3 { 6_000_000 } else { 1_000_000 };
            let start = (submit + latency).max(gpu_free);
            gpu_free = start + busy;
            (submit, start, gpu_free, None)
        });
        // within the driver's start time of the truth, never overlapping by more
        assert!(worst <= 25_000, "{worst} ns off");
        assert!(placed.windows(2).all(|w| w[0].1 <= w[1].0 + 25_000), "frames overlap");
    }

    /// A slow submit call (a validation layer): the CPU waits for each
    /// frame, so the end of the wait narrows it down.
    #[test]
    fn a_slow_submit_is_narrowed_down_by_the_wait_for_the_frame() {
        let (worst, _) = run_clock(50, |i| {
            let submit = i * 1_000_000;
            let start = submit + 70_000 + i % 3 * 1_000;
            (submit, start, start + 25_000, Some((start + 25_000 + 15_000, true)))
        });
        assert!(worst <= 30_000, "{worst} ns off");
        // without the waits the submit is all there is
        let (worst, _) = run_clock(50, |i| (i * 1_000_000, i * 1_000_000 + 70_000, i * 1_000_000 + 95_000, None));
        assert_eq!(worst, 70_000);
    }

    /// The first wait came 400 us late (the CPU was busy elsewhere), so
    /// the upper bound it gives is loose. Later frames are done before
    /// the CPU waits for them (the waits do not block): such a frame is
    /// never placed to end after its own wait saw it done.
    #[test]
    fn a_frame_never_ends_after_the_cpu_saw_it_done() {
        let (_, placed) = run_clock(20, |i| {
            let submit = i * 1_000_000;
            let start = submit + 20_000 + i % 4 * 5_000;
            let end = start + 60_000;
            if i == 0 { (submit, start, end, Some((end + 400_000, true))) } else { (submit, start, end, Some((end + 3_000, false))) }
        });
        for (i, &(_, end)) in placed.iter().enumerate() {
            let seen = i as u64 * 1_000_000 + 20_000 + i as u64 % 4 * 5_000 + 60_000 + 3_000;
            assert!(i == 0 || end <= seen, "frame {i} is placed to end {} ns after the CPU saw it done", end - seen);
        }
    }

    #[test]
    fn a_wrapping_gpu_clock() {
        let mask = (1u64 << 36) - 1;
        assert_eq!(ticks_between(mask - 5, 4, mask), 10);
        assert_eq!(ticks_between(4, mask - 5, mask), -10);
        let mut clock = SubmitClock::default();
        assert_eq!(clock.place(mask - 100, 1000, None, 1.0, mask), (mask - 100, 1000));
        // across the wrap: 1000 ticks later, submitted 500 ns later, so it waited
        let (gpu, cpu) = clock.place(899, 1500, None, 1.0, mask);
        assert_eq!(gpu, 899);
        assert!((1999..=2000).contains(&cpu), "{cpu}");
    }

    #[test]
    fn a_tool_renderers_gpu_time_is_on_the_tool_lane_and_tied_to_no_frame() {
        // the only test here that turns tracing on
        rf_trace::set_enabled(true);
        let mut collector = rf_trace::Collector::new(10.0);
        collector.collect();
        let mut zones = GpuZones::new(2, 1.0, 64);
        zones.set_tool(true);
        assert!(zones.begin_frame(0));
        zones.set_sync(0, Some((0, rf_trace::now_ns())));
        assert_eq!(zones.begin(0, rf_trace::site!("gpu.frame")), Some(0));
        assert_eq!(zones.begin(0, rf_trace::site!("gpu.ui_pass")), Some(1));
        assert_eq!((zones.end(0), zones.end(0)), (Some(2), Some(3)));
        zones.submitted(0);
        zones.emit(0, &[0, 100, 200, 300]);
        collector.collect();
        rf_trace::set_enabled(false);
        let c = collector.capture();
        let lane = |kind| c.threads.iter().filter(move |t| t.kind == kind).flat_map(|t| t.rows.iter().flatten()).count();
        assert_eq!(lane(rf_trace::LaneKind::GpuTool), 2, "both zones on \"GPU tools\"");
        assert_eq!(lane(rf_trace::LaneKind::Gpu), 0, "none on the app's GPU lane");
        assert!(c.work.is_empty(), "not tied to an app frame");
    }

    #[test]
    fn read_back_skips_the_padding_of_each_row() {
        let mut surface = Surface::new(2, 2);
        let mut bytes = vec![0u8; 32];
        bytes[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        bytes[16..24].copy_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
        read_back(&mut surface, &bytes, 16);
        let rows: Vec<Vec<u32>> = surface.rows().map(|r| r[..2].to_vec()).collect();
        assert_eq!(rows, [[0x0403_0201, 0x0807_0605], [0x0C0B_0A09, 0x100F_0E0D]]);
    }

    #[test]
    fn a_mesh_is_uploaded_once_per_kind_and_freed_after_the_app_drops_it() {
        use crate::mesh3d::MESH_VERTEX_SIZE;
        let mesh = Arc::new(Mesh { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], indices: vec![0, 1, 2], ..Mesh::default() });
        let mut cache: MeshCache<u32> = MeshCache::default();
        let mut uploads = Vec::new();
        let mut get = |cache: &mut MeshCache<u32>, kind| {
            let upload = |vertices: &[u8], indices: &[u8]| {
                uploads.push((vertices.len() / MESH_VERTEX_SIZE, indices.len() / 4));
                Ok::<u32, ()>(uploads.len() as u32)
            };
            cache.get(&mesh, kind, upload).unwrap()
        };
        cache.begin_frame(2, |_| {});
        let triangles = get(&mut cache, PrimitiveKind::Triangles);
        let points = get(&mut cache, PrimitiveKind::Points);
        // the same mesh and kind again: no upload
        assert_eq!((get(&mut cache, PrimitiveKind::Triangles), get(&mut cache, PrimitiveKind::Points)), (triangles, points));
        let lines = get(&mut cache, PrimitiveKind::Lines);
        // vertices and indices: as they are, a quad per index, a quad per pair of indices
        assert_eq!(uploads, [(3, 3), (12, 18), (4, 6)]);
        assert_eq!((cache.mesh(points).index_count, cache.mesh(points).index_offset, cache.mesh(lines).buffer), (18, 12 * MESH_VERTEX_SIZE, 3));
        // the app holds the mesh: it stays, drawn or not
        let mut freed = Vec::new();
        for _ in 0..10 {
            cache.begin_frame(2, |b| freed.push(*b));
        }
        assert!(freed.is_empty());
        // The app drops it: all three copies go once no frame can use them.
        // (The cache holds the mesh three times itself.)
        drop(mesh);
        cache.begin_frame(2, |b| freed.push(*b));
        assert_eq!(freed, [1, 2, 3]);
        assert_eq!(cache.drain().count(), 0);
    }

    #[test]
    fn target_reads_go_from_the_request_to_the_answer() {
        // a "buffer" is the bytes the GPU would write
        let mut reads: TargetReads<Vec<u8>> = TargetReads::default();
        let finish = |buffer: Vec<u8>, width: u32, height: u32| straight_pixels(&buffer[..width as usize * height as usize * 4]);
        let (a, b, c) = (reads.request("ids", [1, 1, 2, 1]), reads.request("ids", [90, 60, 20, 20]), reads.request("gone", [0, 0, 1, 1]));
        assert!(a < b && b < c && reads.has_waiting());
        assert_eq!(reads.waiting_names().collect::<Vec<_>>(), ["ids", "ids", "gone"]);
        // the frame of slot 1 records them
        let mut waiting = reads.take_waiting();
        assert_eq!(waiting[1].clamped(96, 64), [90, 60, 6, 4]);
        assert_eq!(TargetRead { ticket: 0, name: String::new(), rect: [200, 100, 5, 5] }.clamped(96, 64), [96, 64, 0, 0]);
        reads.answer_empty(waiting.pop().unwrap());
        reads.wait_more(waiting.pop().unwrap());
        // B G R A bytes: opaque as it is; half transparent is made straight
        reads.recorded(waiting.pop().unwrap(), [1, 1, 2, 1], vec![3, 2, 1, 255, 64, 0, 128, 128, 9, 9, 9, 9], 1);
        // not given to the GPU yet: a poll finds nothing but the empty answer
        reads.collect(|_| true, finish);
        assert_eq!(reads.take(), [TargetPixels { ticket: c, name: "gone".into(), rect: [0; 4], pixels: vec![] }]);
        reads.submitted(1);
        reads.collect(|slot| slot != 1, finish);
        assert!(reads.take().is_empty(), "the GPU is not done");
        reads.collect(|slot| slot == 1, finish);
        assert_eq!(reads.take(), [TargetPixels { ticket: a, name: "ids".into(), rect: [1, 1, 2, 1], pixels: vec![0xFF01_0203, 0x80FF_0080] }]);
        // the second read: recorded in slot 0, but the frame is never given
        // to the GPU. When the slot starts its next frame the read waits again.
        let again = reads.take_waiting();
        assert_eq!(again.len(), 1);
        reads.recorded(again.into_iter().next().unwrap(), [90, 60, 6, 4], vec![0; 96], 0);
        reads.slot_free(0, finish);
        assert!(reads.take().is_empty() && reads.has_waiting());
        // recorded and submitted: done when the slot is free, without a poll
        let again = reads.take_waiting().remove(0);
        assert_eq!((again.ticket, again.rect), (b, [90, 60, 20, 20]), "the rectangle that was asked for");
        reads.recorded(again, [90, 60, 6, 4], vec![255; 96], 0);
        reads.submitted(0);
        reads.slot_free(0, finish);
        let done = reads.take();
        assert_eq!((done.len(), done[0].ticket, done[0].rect, &done[0].pixels), (1, b, [90, 60, 6, 4], &vec![0xFFFF_FFFF; 24]));
        assert_eq!(reads.drain().count(), 0);
    }
}
