//! rf-metal: the Metal backend of renderfi, for macOS and iOS.
//!
//! It draws the frames made by [`rf_render::gpu::Builder`], like rf-vulkan:
//! the instance and clip tables go into buffers, the changed atlas regions
//! into textures, and each batch is one instanced draw call. All the
//! API-neutral work (batching, atlas, clips, the rules of render targets)
//! is in `rf-render::gpu`; this crate only talks to Metal.
//!
//! - Headless: [`MetalRenderer::render_to_surface`] renders offscreen and
//!   reads the pixels back (tests, golden images).
//! - Windows: [`MetalRenderer::create_view_target`] (an `NSView` or
//!   `UIView`) or [`MetalRenderer::create_layer_target`] (a `CAMetalLayer`
//!   of the host), then [`MetalRenderer::present`] draws and shows a frame.
//!   This crate does not depend on rf-platform: it takes raw pointers.
//! - Render targets: named textures an image node shows, filled by a display
//!   list, by the built-in 3D pipeline or by app code with the Metal
//!   objects (`targets.rs`, `mesh3d.rs`; the API is
//!   [`rf_render::gpu::RenderTargets`]).
//!
//! # How Metal is called
//!
//! Through the Objective-C runtime (the shared `rf-objc` crate), with no crates. Only
//! **public API** is used: the frameworks Metal, QuartzCore (`CAMetalLayer`,
//! `CACurrentMediaTime`), Foundation, and CoreGraphics on macOS (linked so
//! a command line program gets a default device). No private selectors, no
//! private frameworks: an app that uses this crate can go to the App Store.
//!
//! Run a program with `MTL_DEBUG_LAYER=1` to turn on Metal's API validation.
//!
//! # What differs from rf-vulkan
//!
//! - Memory is shared with the CPU on Apple GPUs: the instance and clip
//!   tables are written straight into the buffers the GPU reads, atlas
//!   texels go from the CPU page into the texture with one call
//!   (`replaceRegion`, no staging buffer), and reading a picture back is
//!   one copy from the texture into the `Surface`.
//! - A frame in flight is waited for through its command buffer
//!   (`waitUntilCompleted`), which is Metal's fence. No blocks are needed.
//! - Command buffers keep what they use alive, so a texture or buffer can
//!   be dropped while a frame still draws with it.
//! - The profiler gets one GPU zone per frame, not one per pass (`timing.rs`).
//!
//! What is the same as in rf-vulkan and rf-d3d12 is the shared code of
//! `rf_render::gpu`: which slot a frame takes (`FrameRing`), the draw calls
//! of a frame (`draws`), which atlas regions changed (`plan_uploads`),
//! which render targets a frame fills and which need mipmaps
//! (`TargetTable::fill_shown`), and the numbers of a frame
//! (`FrameStats::recorded`).
//!
//! iOS differs only in small `#[cfg]` spots (how the layer is put into the
//! view, memoryless 3D images, no vsync switch). It is **not tested yet**.
//!
//! The shaders are in `shaders/msl/` (see `shaders.rs`).
#![cfg(target_vendor = "apple")]

mod layer;
mod layers;
mod mesh3d;
mod mtl;
mod shaders;
mod targets;
mod timing;

pub use layer::LayerTarget;
pub use mtl::Error;
pub use rf_render::gpu::FrameStats;
pub use targets::{TargetPass, TargetRenderer};

use mtl::{Buffer, FORMAT_BGRA8, FORMAT_R8, Gpu, Region, STATUS_COMPLETED, STORAGE_MANAGED, TRIANGLE_STRIP, USAGE_RENDER_TARGET, USAGE_SHADER_READ};
use rf_objc::{Id, NIL, Obj, Pool, msg};
use rf_render::gpu::{
    BuildStats, Builder, BuilderOptions, Clip, FRAMES_IN_FLIGHT, FrameRing, Instance, PageFormat, PageRef, PageUpload, PipelineKind, Step, as_bytes, clear_color, draws,
    pipelines_needed, plan_uploads,
};
use rf_render::{DisplayList, Surface};
use rf_text::FontCollection;
use shaders::{Library, PipelineInfo};
use std::ffi::c_void;
use std::time::Instant;

/// Format of the offscreen target and of render targets: the bytes are
/// B G R A like `Surface` pixels.
pub(crate) const TARGET_FORMAT: usize = FORMAT_BGRA8;

const _: () = assert!(size_of::<Instance>() == 48 && size_of::<Clip>() == 112, "the layouts in shaders/msl/ui.metal");

#[derive(Clone, Copy, Debug, Default)]
pub struct MetalOptions {
    /// Atlas page size and budget.
    pub builder: BuilderOptions,
    /// LCD text (a blend per color channel; every Metal GPU can do it).
    /// `None` and `Some(true)`: on. `Some(false)`: LCD text is drawn gray.
    /// (macOS reports no stripe order, so apps there never ask for LCD text.)
    pub lcd_text: Option<bool>,
}

/// The texture of one atlas page.
struct PageTexture {
    texture: Obj,
    format: PageFormat,
}

/// What one frame in flight owns. Reused when the GPU finished that frame.
struct FrameSlot {
    /// The command buffer of the last frame that used the slot.
    last: Option<Obj>,
    /// `last` was submitted while tracing was on and has no GPU zone yet.
    timed: bool,
    instances: Buffer,
    clips: Buffer,
}

struct Offscreen {
    texture: Obj,
    width: u32,
    height: u32,
    /// The texture has a CPU copy that must be brought up to date before
    /// it is read (Intel Macs; never on Apple GPUs).
    managed: bool,
}

/// Where a frame is drawn.
#[derive(Clone, Copy)]
pub(crate) enum Destination {
    /// An `MTLTexture`.
    Texture(Id),
    /// A `CAMetalLayer`: its next drawable, taken as late as possible.
    Layer(Id),
}

pub(crate) struct Attachment {
    pub to: Destination,
    /// `MTLPixelFormat`
    pub format: usize,
    pub width: u32,
    pub height: u32,
}

/// A recorded frame, ready for `submit`.
pub(crate) struct Recorded {
    pub command_buffer: Obj,
    /// The layer's drawable the frame was drawn into; nil for a texture,
    /// and when the layer had none (then only render targets were filled).
    pub drawable: Id,
}

pub struct MetalRenderer {
    gpu: Gpu,
    builder: Builder,
    /// LCD text is drawn as such on opaque targets.
    lcd: bool,
    /// One pipeline per target format and kind of batch.
    pipelines: Vec<(usize, PipelineKind, Obj)>,
    slots: Vec<FrameSlot>,
    /// Picks the slot of each new frame.
    ring: FrameRing,
    /// Scratch list: the changed atlas regions.
    uploads: Vec<PageUpload>,
    /// By atlas page index.
    pages: Vec<PageTexture>,
    /// Bound for batches that use no page of a format: R8 then BGRA8.
    dummies: Vec<Obj>,
    offscreen: Option<Offscreen>,
    targets: targets::Targets,
    /// The pool textures of effect layers.
    layers: layers::Layers,
    /// GPU times for the profiler (nothing happens unless tracing is on).
    timing: timing::Timing,
    /// `BuildStats::atlas_resets` when the atlas was last uploaded.
    atlas_resets: usize,
    stats: FrameStats,
}

// SAFETY: the renderer owns its Metal objects and they are not tied to a
// thread. All use goes through `&mut self`.
unsafe impl Send for MetalRenderer {}

impl MetalRenderer {
    /// Take the system's default Metal device. Needs no window.
    pub fn new(options: &MetalOptions) -> Result<MetalRenderer, Error> {
        let _pool = Pool::new();
        Self::with_gpu(Gpu::new()?, options)
    }

    /// Another renderer on the same device, for another window: it has its
    /// own glyph atlas, frames and render targets, and shares the device,
    /// its command queue and the compiled shaders. Use it from the same thread.
    pub fn share_device(&self, options: &MetalOptions) -> Result<MetalRenderer, Error> {
        let _pool = Pool::new();
        Self::with_gpu(self.gpu.clone(), options)
    }

    fn with_gpu(gpu: Gpu, options: &MetalOptions) -> Result<MetalRenderer, Error> {
        let mut dummies = Vec::new();
        for format in [FORMAT_R8, FORMAT_BGRA8] {
            // never read, but a bound texture needs defined contents
            let texture = gpu.texture(format, 1, 1, USAGE_SHADER_READ, 1, None)?;
            unsafe { Gpu::replace_region(texture.id(), Region::new(0, 0, 1, 1), [0u8; 4].as_ptr(), 4) };
            dummies.push(texture);
        }
        let slots = (0..FRAMES_IN_FLIGHT).map(|_| FrameSlot { last: None, timed: false, instances: Buffer::EMPTY, clips: Buffer::EMPTY }).collect();
        let mut renderer = MetalRenderer {
            gpu,
            builder: Builder::new(options.builder),
            lcd: options.lcd_text.unwrap_or(true),
            pipelines: Vec::new(),
            slots,
            ring: FrameRing::default(),
            uploads: Vec::new(),
            pages: Vec::new(),
            dummies,
            offscreen: None,
            targets: targets::Targets::default(),
            layers: layers::Layers::default(),
            timing: timing::Timing::default(),
            atlas_resets: 0,
            stats: FrameStats::default(),
        };
        // compile the shaders now, so a broken shader is an error here and
        // the first frame does not wait for the compiler
        renderer.pipeline(TARGET_FORMAT, PipelineKind::Plain)?;
        Ok(renderer)
    }

    /// Name of the GPU in use.
    pub fn device_name(&self) -> &str {
        &self.gpu.name
    }

    /// The `id<MTLDevice>`, for app code that draws with Metal itself.
    pub fn device(&self) -> *mut c_void {
        self.gpu.device.id()
    }

    /// True when LCD text is drawn as such (on opaque targets). Otherwise
    /// it is drawn with gray smoothing.
    pub fn lcd_text(&self) -> bool {
        self.lcd
    }

    /// True when the program was started with Metal's API validation
    /// (`MTL_DEBUG_LAYER=1`, or from Xcode with validation on). It makes
    /// every call slower, so timings do not count then.
    pub fn validation_enabled(&self) -> bool {
        let on = |name: &str| std::env::var(name).is_ok_and(|v| v != "0" && !v.is_empty());
        on("MTL_DEBUG_LAYER") || on("METAL_DEVICE_WRAPPER_TYPE")
    }

    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// How GPU work is timed for the profiler (rf-trace) while tracing is
    /// on: always `Some(true)`, the GPU's times are on the CPU's clock.
    /// (`None` and `Some(false)` exist for backends where that can differ.)
    pub fn gpu_timing(&self) -> Option<bool> {
        Some(true)
    }

    /// Make all GPU work of this renderer a tool's: it draws a tool's own
    /// window (the profiler's). Its GPU time then goes to the lane "GPU
    /// tools" and never counts as the app's.
    pub fn set_tool_timing(&mut self, on: bool) {
        self.timing.set_tool(on);
    }

    /// Read the GPU times of finished frames now (it never waits). Each new
    /// frame does this itself; call it when no frame follows.
    pub fn collect_gpu_timing(&mut self) {
        // oldest first: zones of a lane must come in time order
        for slot in self.ring.oldest_first() {
            let slot = &mut self.slots[slot];
            let Some(command_buffer) = slot.last.as_ref().filter(|_| slot.timed) else { continue };
            let status = unsafe { msg![usize: command_buffer.id(), "status"] };
            if status < STATUS_COMPLETED {
                continue; // still drawing: try again later
            }
            slot.timed = false;
            if status == STATUS_COMPLETED {
                unsafe { self.timing.emit(command_buffer.id()) };
            }
        }
    }

    /// Drop sprites made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.builder.clear_fonts();
    }

    /// Render `list` offscreen into a new `width x height` surface (device
    /// pixels). `scale` = device pixels per logical pixel; `clear` is straight
    /// alpha 0xAARRGGBB. Waits for the GPU, so use it for tests and images.
    pub fn render_to_surface(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<Surface, Error> {
        let mut surface = Surface::new(width, height); // also checks the size
        self.draw_offscreen(list, fonts, width, height, scale, clear, true)?;
        let t0 = Instant::now();
        let texture = self.offscreen.as_ref().expect("made by draw_offscreen").texture.id();
        let (pixels, stride) = surface.pixels_mut();
        assert!(pixels.len() >= stride as usize * (height as usize - 1) + width as usize);
        // The texture's bytes are B G R A: a little-endian 0xAARRGGBB,
        // premultiplied. That is a `Surface` pixel, so the rows are copied
        // straight into it.
        unsafe {
            msg![(): texture, "getBytes:bytesPerRow:fromRegion:mipmapLevel:",
                pixels.as_mut_ptr().cast() => *mut c_void, stride as usize * 4 => usize, Region::new(0, 0, width, height) => Region, 0 => usize];
        }
        self.stats.readback_micros = t0.elapsed().as_micros();
        Ok(surface)
    }

    /// Render `list` into the offscreen texture and wait until the GPU is
    /// done. With `read_back` the texture is also made ready to be read by
    /// the CPU. Without it this is what a window frame costs: use it to measure.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_offscreen(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
        read_back: bool,
    ) -> Result<(), Error> {
        let _pool = Pool::new();
        let slot = self.begin_frame();
        if self.offscreen.as_ref().is_none_or(|o| (o.width, o.height) != (width, height)) {
            // the system's default storage: the CPU can read the texture
            let texture = self.gpu.texture(TARGET_FORMAT, width.max(1), height.max(1), USAGE_RENDER_TARGET | USAGE_SHADER_READ, 1, None)?;
            let managed = unsafe { msg![usize: texture.id(), "storageMode"] } == STORAGE_MANAGED;
            self.offscreen = Some(Offscreen { texture, width, height, managed });
        }
        let offscreen = self.offscreen.as_ref().expect("made above");
        let (texture, managed) = (offscreen.texture.id(), offscreen.managed);
        let target = Attachment { to: Destination::Texture(texture), format: TARGET_FORMAT, width, height };
        let recorded = self.record(slot, &target, list, fonts, scale, clear)?;
        if read_back && managed {
            #[cfg(target_os = "macos")]
            unsafe {
                let blit = msg![Id: recorded.command_buffer.id(), "blitCommandEncoder"];
                msg![(): blit, "synchronizeResource:", texture => Id];
                msg![(): blit, "endEncoding"];
            }
        }
        let t0 = Instant::now();
        self.submit(slot, recorded);
        self.wait(slot);
        self.stats.gpu_micros = t0.elapsed().as_micros();
        Ok(())
    }

    // ---- frame steps, shared by offscreen, window and target rendering ----------

    /// Wait until the GPU finished the frame that used `slot`.
    fn wait(&self, slot: usize) {
        if let Some(command_buffer) = &self.slots[slot].last {
            rf_trace::zone!("mtl.wait_gpu");
            unsafe { msg![(): command_buffer.id(), "waitUntilCompleted"] };
        }
    }

    /// Wait until the GPU finished every frame.
    fn wait_idle(&self) {
        for slot in 0..self.slots.len() {
            self.wait(slot);
        }
    }

    /// Pick the slot for a new frame. Its buffers are free to reuse after this.
    fn begin_frame(&mut self) -> usize {
        // The oldest frame is done after the wait: read the GPU times of
        // the finished frames (oldest first) before the ring moves on.
        self.wait(self.ring.oldest());
        self.collect_gpu_timing();
        self.ring.advance()
    }

    /// Build the frame and record all of it into a new command buffer: the
    /// atlas uploads, the fills of dirty render targets, then the draw calls
    /// into `target`. The caller can add its own commands before `submit`.
    /// An autorelease pool must be open.
    fn record(&mut self, slot: usize, target: &Attachment, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<Recorded, Error> {
        rf_trace::zone!("mtl.record");
        // LCD text needs a blend per channel and an opaque target
        self.builder.set_lcd(self.lcd && clear >> 24 == 0xFF);
        self.builder.set_clear(clear);
        self.builder.build(list, fonts, target.width, target.height, scale);
        let build = self.builder.stats();
        // The plain pipeline, and the ones for batches with a transform,
        // with LCD text or of effect instances. Those are only made when a
        // frame first needs them. `[0]`: for the frame's target, `[1]`: for
        // the pool textures of effect layers.
        let needed = pipelines_needed(&self.builder.frame());
        let mut pipelines = [[NIL; PipelineKind::COUNT]; 2];
        for kind in PipelineKind::ALL {
            if needed[0][kind as usize] {
                pipelines[0][kind as usize] = self.pipeline(target.format, kind)?;
            }
            if needed[1][kind as usize] {
                pipelines[1][kind as usize] = self.pipeline(TARGET_FORMAT, kind)?;
            }
        }
        if self.builder.frame().steps.len() > 1 || !self.layers.textures.is_empty() {
            self.prepare_layers()?;
        }
        let t0 = Instant::now();
        let shows_targets = !self.builder.targets().is_empty();
        if shows_targets {
            self.prepare_targets()?;
        }
        let command_buffer = self.gpu.command_buffer()?;
        let atlas_bytes = self.upload_atlas()?;
        let attachment = if let Destination::Texture(texture) = target.to { texture } else { NIL };
        let target_fills = if shows_targets { self.fill_targets(slot, command_buffer.id(), attachment)? } else { 0 };

        // The frame borrows the builder; it was built above, so this is only a view.
        let frame = self.builder.frame();
        let s = &mut self.slots[slot];
        let (instances, clips) = (as_bytes(frame.instances), as_bytes(frame.clips));
        self.gpu.grow(&mut s.instances, instances.len())?;
        self.gpu.grow(&mut s.clips, clips.len())?;
        // the one copy of the frame's data: into the memory the GPU reads
        s.instances.write(0, instances);
        s.clips.write(0, clips);

        let page = |page: PageRef, dummy: usize| match page {
            PageRef::None => self.dummies[dummy].id(),
            PageRef::Target(index) => self.targets.frame_textures[index],
            PageRef::Page(index) => self.pages[index].texture.id(),
            PageRef::Layer(index) => self.layers.textures.get(index).map_or(self.dummies[dummy].id(), Obj::id),
        };
        // The steps of the frame, in order. Without effect layers there is
        // one: all batches into the target.
        let mut drawable = NIL;
        for step in frame.steps {
            let (to, first, count, clear_to, size) = match *step {
                Step::Copy { from, to, rect, at } => {
                    // SAFETY: every encoder of this command buffer was ended
                    unsafe { layers::copy(command_buffer.id(), &self.layers.textures, from, to, rect, at) };
                    continue;
                }
                Step::Draw { target, first, count, clear, size } => (target, first, count, clear, size),
            };
            // where the step draws, and its pipelines
            let (texture, pipelines) = match (to, target.to) {
                (Some(pool_slot), _) => match self.layers.textures.get(pool_slot as usize) {
                    Some(texture) => (texture.id(), &pipelines[1]),
                    None => continue,
                },
                (None, Destination::Texture(texture)) => (texture, &pipelines[0]),
                (None, Destination::Layer(layer)) => unsafe {
                    // as late as possible: the system has few drawables
                    rf_trace::zone!("mtl.acquire");
                    drawable = msg![Id: layer, "nextDrawable"];
                    (msg![Id: drawable, "texture"], &pipelines[0]) // nil gives nil
                },
            };
            if texture.is_null() {
                continue;
            }
            let viewport = mtl::Viewport::new(size[0], size[1]);
            let size = [size[0] as f32, size[1] as f32];
            unsafe {
                let pass = mtl::color_pass(texture, clear_color(clear_to, clear).map(Into::into), None);
                let encoder = msg![Id: command_buffer.id(), "renderCommandEncoderWithDescriptor:", pass => Id];
                if encoder.is_null() {
                    return Err(Error::Metal { call: "renderCommandEncoderWithDescriptor", message: String::new() });
                }
                msg![(): encoder, "setViewport:", viewport => mtl::Viewport];
                // buffer 0: instances, 1: clips, 2: the viewport size (see shaders/msl/ui.metal)
                msg![(): encoder, "setVertexBuffer:offset:atIndex:", s.instances.id() => Id, 0 => usize, 0 => usize];
                msg![(): encoder, "setVertexBuffer:offset:atIndex:", s.clips.id() => Id, 0 => usize, 1 => usize];
                msg![(): encoder, "setFragmentBuffer:offset:atIndex:", s.clips.id() => Id, 0 => usize, 1 => usize];
                msg![(): encoder, "setVertexBytes:length:atIndex:", size.as_ptr().cast() => *const c_void, 8 => usize, 2 => usize];
                let mut bound_pages = [NIL; 2];
                for draw in draws(&frame.batches[first as usize..(first + count) as usize]) {
                    if draw.bind_pipeline {
                        msg![(): encoder, "setRenderPipelineState:", pipelines[draw.pipeline as usize] => Id];
                    }
                    // texture 0: mask page, texture 1: color page
                    for (index, texture) in [page(draw.mask, 0), page(draw.color, 1)].into_iter().enumerate() {
                        if bound_pages[index] != texture {
                            msg![(): encoder, "setFragmentTexture:atIndex:", texture => Id, index => usize];
                            bound_pages[index] = texture;
                        }
                    }
                    // the shader counts instances from the batch's first one
                    msg![(): encoder, "setVertexBufferOffset:atIndex:", draw.first as usize * size_of::<Instance>() => usize, 0 => usize];
                    msg![(): encoder, "drawPrimitives:vertexStart:vertexCount:instanceCount:",
                        TRIANGLE_STRIP => usize, 0 => usize, 4 => usize, draw.count as usize => usize];
                }
                msg![(): encoder, "endEncoding"];
            }
        }
        self.stats = FrameStats::recorded(build, &frame, atlas_bytes, target_fills, t0);
        if rf_util::mem::watched() {
            self.gpu.report_memory();
        }
        Ok(Recorded { command_buffer, drawable })
    }

    /// Give the frame to the GPU. A frame for a layer is shown when it is drawn.
    fn submit(&mut self, slot: usize, frame: Recorded) {
        let t0 = Instant::now();
        rf_trace::zone!("mtl.submit");
        unsafe {
            if !frame.drawable.is_null() {
                msg![(): frame.command_buffer.id(), "presentDrawable:", frame.drawable => Id];
            }
            msg![(): frame.command_buffer.id(), "commit"];
        }
        let s = &mut self.slots[slot];
        (s.last, s.timed) = (Some(frame.command_buffer), rf_trace::enabled());
        self.stats.submit_micros = t0.elapsed().as_micros();
    }

    /// Copy the changed atlas regions into the page textures, straight from
    /// the CPU pages. Returns the number of bytes uploaded.
    fn upload_atlas(&mut self) -> Result<usize, Error> {
        // No staging buffer: rows and regions need no alignment, and the
        // size of the plan is the number of texel bytes.
        let total = plan_uploads(self.builder.atlas(), 1, 1, &mut self.uploads);
        if total == 0 {
            return Ok(0);
        }
        // `replaceRegion` writes at once, not in the order of the command
        // queue. New sprites go where no frame in flight reads. After an
        // atlas reset places are used again, so those frames must be done.
        let resets = self.builder.stats().atlas_resets;
        if resets != self.atlas_resets {
            self.wait_idle();
            self.atlas_resets = resets;
        }
        for upload in &self.uploads {
            let (index, [x0, y0, x1, y1]) = (upload.page, upload.rect);
            let page = &self.builder.atlas().pages()[index];
            let (format, size) = (page.format(), page.size());
            if self.pages.get(index).is_none_or(|t| t.format != format) {
                let metal_format = match format {
                    PageFormat::A8 => FORMAT_R8,
                    PageFormat::Bgra8 => FORMAT_BGRA8,
                };
                let texture = PageTexture { texture: self.gpu.texture(metal_format, size, size, USAGE_SHADER_READ, 1, None)?, format };
                match self.pages.get_mut(index) {
                    // the page changed its format after an atlas reset
                    Some(old) => *old = texture,
                    None => self.pages.push(texture),
                }
            }
            let bytes_per_pixel = format.bytes_per_pixel();
            let (pixels, row) = (page.pixels(), size as usize * bytes_per_pixel);
            let start = y0 as usize * row + x0 as usize * bytes_per_pixel;
            let last = (y1 - y0 - 1) as usize * row + (x1 - x0) as usize * bytes_per_pixel;
            assert!(start + last <= pixels.len(), "the dirty region is outside its atlas page");
            // SAFETY: the rows read are inside `pixels`, checked above.
            unsafe { Gpu::replace_region(self.pages[index].texture.id(), Region::new(x0, y0, upload.width(), upload.height()), pixels.as_ptr().add(start), row) };
        }
        self.builder.uploads_done();
        Ok(total)
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    fn pipeline(&mut self, format: usize, kind: PipelineKind) -> Result<Id, Error> {
        if let Some((_, _, p)) = self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            return Ok(p.id());
        }
        let which = match kind {
            PipelineKind::Plain => Library::Ui,
            PipelineKind::Transforms => Library::UiTransforms,
            PipelineKind::Lcd => Library::UiLcd,
            PipelineKind::Effects | PipelineKind::Replace => Library::UiEffects,
        };
        let library = shaders::library(&self.gpu, which)?;
        let info = PipelineInfo {
            library: &library,
            vertex: "ui_vertex",
            fragment: "ui_fragment",
            format,
            lcd: kind == PipelineKind::Lcd,
            blend: kind != PipelineKind::Replace,
            samples: 1,
            depth_format: None,
        };
        let pipeline = shaders::pipeline(&self.gpu, &info)?;
        let id = pipeline.id();
        self.pipelines.push((format, kind, pipeline));
        Ok(id)
    }
}

impl Drop for MetalRenderer {
    fn drop(&mut self) {
        // The objects free themselves. Waiting first means app code of a
        // custom target renderer is not left with a frame in flight.
        self.wait_idle();
    }
}

impl rf_render::gpu::Renderer for MetalRenderer {
    type Error = Error;
    type Target = LayerTarget;

    fn render_to_surface(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<Surface, Error> {
        MetalRenderer::render_to_surface(self, list, fonts, width, height, scale, clear)
    }
    fn present(
        &mut self,
        target: &mut LayerTarget,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<(), Error> {
        MetalRenderer::present(self, target, list, fonts, width, height, scale, clear)
    }
    fn build_stats(&self) -> BuildStats {
        self.stats.build
    }
}
