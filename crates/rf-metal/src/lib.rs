//! rf-metal: the Metal backend of renderfi, for macOS and iOS.
//!
//! [`MetalRenderer`] is `rf_render::gpu::GpuRenderer` over [`MetalDevice`]:
//! the frame code (the order of uploads, target fills, effect layers and
//! passes, render targets, reading pixels back) is the one of every GPU
//! backend, in `rf-render::gpu`. This crate only maps its calls to Metal
//! (`rf_render::gpu::Device`).
//!
//! - Headless: `render_to_surface` renders offscreen and reads the pixels
//!   back (tests, golden images).
//! - Windows: [`MetalDevice::create_view_target`] (an `NSView` or `UIView`)
//!   or [`MetalDevice::create_layer_target`] (a `CAMetalLayer` of the
//!   host), then `present` draws and shows a frame. This crate does not
//!   depend on rf-platform: it takes raw pointers.
//! - Render targets: named textures an image node shows, filled by a display
//!   list, by the built-in 3D pipeline or by app code with the Metal
//!   objects (`targets.rs`, `mesh3d.rs`; the API is
//!   `rf_render::gpu::RenderTargets`).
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
//!   tables are written straight into the buffers the GPU reads. Atlas
//!   texels go through a buffer of the frame's slot and a blit in the
//!   frame's command buffer, as on Vulkan: a write straight into the
//!   texture (`replaceRegion`) would happen at once, while a frame in
//!   flight may still read the texels it changes.
//! - A frame in flight is waited for through its command buffer
//!   (`waitUntilCompleted`), which is Metal's fence. No blocks are needed.
//! - Command buffers keep what they use alive, so a texture or buffer can
//!   be dropped while a frame still draws with it.
//! - The profiler gets one GPU zone per frame, not one per pass (`timing.rs`).
//!
//! iOS differs only in small `#[cfg]` spots (how the layer is put into the
//! view, memoryless 3D images, no vsync switch). It is **not tested yet**.
//!
//! The shaders are in `shaders/msl/` (see `shaders.rs`).
// the items the docs above link to exist only on Apple systems
#![cfg_attr(not(target_vendor = "apple"), allow(rustdoc::broken_intra_doc_links))]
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
pub use rf_render::Overlay;
pub use rf_render::gpu::{FrameStats, PresentHook};
pub use targets::{TargetPass, TargetRenderer};

use mtl::{Buffer, FORMAT_BGRA8, FORMAT_R8, Gpu, Region, STATUS_COMPLETED, STORAGE_PRIVATE, TRIANGLE_STRIP, USAGE_RENDER_TARGET, USAGE_SHADER_READ};
use rf_objc::{Id, NIL, Obj, Pool, msg};
use rf_render::gpu::{
    Atlas, BuilderOptions, Clip, CopySource, FRAMES_IN_FLIGHT, GpuRenderer, Instance, PageFormat, PageUpload, PassTarget, PipelineKind, Step, TargetFill,
};
use rf_render::scene3d::Scene3d;
use shaders::{Library, PipelineInfo};
use std::ffi::c_void;

/// The renderer of this backend: the shared frame code over Metal.
pub type MetalRenderer = GpuRenderer<MetalDevice>;

/// Format of the offscreen target and of render targets: the bytes are
/// B G R A like `Surface` pixels.
pub(crate) const TARGET_FORMAT: usize = FORMAT_BGRA8;

const _: () = assert!(size_of::<Instance>() == 48 && size_of::<Clip>() == 128, "the layouts in shaders/msl/ui.metal");

#[derive(Clone, Copy, Debug, Default)]
pub struct MetalOptions {
    /// Atlas page size and budget.
    pub builder: BuilderOptions,
    /// LCD text (a blend per color channel; every Metal GPU can do it).
    /// `None` and `Some(true)`: on. `Some(false)`: LCD text is drawn gray.
    /// (macOS reports no stripe order, so apps there never ask for LCD text.)
    pub lcd_text: Option<bool>,
}

/// What one frame in flight owns. Reused when the GPU finished that frame.
struct FrameSlot {
    /// The command buffer of the last frame that used the slot.
    last: Option<Obj>,
    /// `last` was submitted while tracing was on and has no GPU zone yet.
    timed: bool,
    /// When `last` was submitted, counted in frames: GPU zones are read
    /// oldest first.
    submitted: u64,
    instances: Buffer,
    clips: Buffer,
    /// The atlas texels this frame uploads (see `upload`).
    staging: Buffer,
}

/// Where a frame is drawn.
#[derive(Clone, Copy)]
pub(crate) enum Destination {
    /// An `MTLTexture`.
    Texture(Id),
    /// A `CAMetalLayer`: its next drawable, taken as late as possible.
    Layer(Id),
}

/// Where a frame is drawn.
pub struct Attachment {
    pub(crate) to: Destination,
    /// `MTLPixelFormat`
    pub(crate) format: usize,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// A pipeline state (nil: none yet).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pipeline(Id);

impl Default for Pipeline {
    fn default() -> Pipeline {
        Pipeline(NIL)
    }
}

/// The Metal calls of [`MetalRenderer`] (see [`rf_render::gpu::Device`]).
pub struct MetalDevice {
    gpu: Gpu,
    /// LCD text is drawn as such on opaque targets.
    lcd: bool,
    /// One pipeline per target format and kind of batch.
    pipelines: Vec<(usize, PipelineKind, Obj)>,
    slots: Vec<FrameSlot>,
    /// Counts submitted frames.
    frames: u64,
    /// The command buffer of the frame being recorded.
    frame: Option<Obj>,
    /// The render encoder of the open pass.
    encoder: Id,
    /// The layer's drawable the frame draws into; nil for a texture, and
    /// when the layer had none (then only render targets were filled).
    drawable: Id,
    /// Bound for batches that use no page of a format: R8 then BGRA8.
    dummies: Vec<Obj>,
    /// The offscreen texture and its size.
    offscreen: Option<(Obj, u32, u32)>,
    /// Made with the first scene.
    mesh3d: Option<mesh3d::Mesh3d>,
    /// GPU times for the profiler (nothing happens unless tracing is on).
    timing: timing::Timing,
}

impl MetalDevice {
    fn with_gpu(gpu: Gpu, options: &MetalOptions) -> Result<MetalDevice, Error> {
        let mut dummies = Vec::new();
        for format in [FORMAT_R8, FORMAT_BGRA8] {
            // never read, but a bound texture needs defined contents
            let texture = gpu.texture(format, 1, 1, USAGE_SHADER_READ, 1, None)?;
            unsafe { Gpu::replace_region(texture.id(), Region::new(0, 0, 1, 1), [0u8; 4].as_ptr(), 4) };
            dummies.push(texture);
        }
        let slots = (0..FRAMES_IN_FLIGHT).map(|_| FrameSlot { last: None, timed: false, submitted: 0, instances: Buffer::EMPTY, clips: Buffer::EMPTY, staging: Buffer::EMPTY }).collect();
        let mut device = MetalDevice {
            gpu,
            lcd: options.lcd_text.unwrap_or(true),
            pipelines: Vec::new(),
            slots,
            frames: 0,
            frame: None,
            encoder: NIL,
            drawable: NIL,
            dummies,
            offscreen: None,
            mesh3d: None,
            timing: timing::Timing::default(),
        };
        // compile the shaders now, so a broken shader is an error here and
        // the first frame does not wait for the compiler
        device.create_pipeline(TARGET_FORMAT, PipelineKind::Plain)?;
        Ok(device)
    }

    /// The `id<MTLDevice>`, for app code that draws with Metal itself.
    pub fn mtl_device(&self) -> *mut c_void {
        self.gpu.device.id()
    }

    /// The command buffer of the frame being recorded.
    fn frame(&self) -> Id {
        self.frame.as_ref().map_or(NIL, Obj::id)
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    fn create_pipeline(&mut self, format: usize, kind: PipelineKind) -> Result<Pipeline, Error> {
        let which = match kind {
            PipelineKind::Plain => Library::Ui,
            PipelineKind::Transforms => Library::UiTransforms,
            PipelineKind::Lcd => Library::UiLcd,
            PipelineKind::Effects | PipelineKind::Replace => Library::UiEffects,
            PipelineKind::Filter => Library::UiFilters,
        };
        let library = shaders::library(&self.gpu, which)?;
        let info = PipelineInfo {
            library: &library,
            fragment_library: None,
            vertex: "ui_vertex",
            fragment: "ui_fragment",
            format,
            lcd: kind == PipelineKind::Lcd,
            blend: !matches!(kind, PipelineKind::Replace | PipelineKind::Filter),
            samples: 1,
            depth_format: None,
        };
        let pipeline = shaders::pipeline(&self.gpu, &info)?;
        let id = pipeline.id();
        self.pipelines.push((format, kind, pipeline));
        Ok(Pipeline(id))
    }

    /// The frame being recorded is given to the GPU: it is the slot's last.
    fn committed(&mut self, slot: usize, command_buffer: Obj) {
        self.frames += 1;
        let s = &mut self.slots[slot];
        (s.last, s.timed, s.submitted) = (Some(command_buffer), rf_trace::enabled(), self.frames);
    }
}

impl Drop for MetalDevice {
    fn drop(&mut self) {
        // The objects free themselves. Waiting first means app code of a
        // custom target renderer is not left with a frame in flight.
        rf_render::gpu::Device::wait_idle(self);
    }
}

// SAFETY: Metal objects may be used from any thread; the device is used
// through `&mut` of the renderer, by one thread at a time.
unsafe impl rf_render::gpu::Device for MetalDevice {
    type Error = Error;
    type Options = MetalOptions;
    type Texture = Obj;
    type TargetTexture = Obj;
    type Binding = Id;
    type Pipeline = Pipeline;
    type Format = usize;
    type Attachment = Attachment;
    type ReadBuffer = Buffer;
    type Window = LayerTarget;
    type TargetPass = TargetPass;
    type Scope = Pool;

    const KEEPS_ALIVE: bool = true;
    /// A blit from a buffer starts each region at a multiple of the
    /// texel size (4 bytes for BGRA8).
    const UPLOAD_ALIGN: (usize, usize) = (1, 16);

    fn new(options: &MetalOptions) -> Result<MetalDevice, Error> {
        let _pool = Pool::new();
        Self::with_gpu(Gpu::new()?, options)
    }

    /// Shares the device, its command queue and the compiled shaders.
    fn share(&self, options: &MetalOptions) -> Result<MetalDevice, Error> {
        Self::with_gpu(self.gpu.clone(), options)
    }

    fn builder_options(options: &MetalOptions) -> BuilderOptions {
        options.builder
    }

    fn error(message: String) -> Error {
        Error::Unsupported(message)
    }

    fn name(&self) -> &str {
        &self.gpu.name
    }

    fn memory(&self) -> Option<u64> {
        self.gpu.memory_size()
    }

    fn lcd(&self) -> bool {
        self.lcd
    }

    /// True when the program was started with Metal's API validation
    /// (`MTL_DEBUG_LAYER=1`, or from Xcode with validation on). It makes
    /// every call slower, so timings do not count then.
    fn validation(&self) -> bool {
        let on = |name: &str| std::env::var(name).is_ok_and(|v| v != "0" && !v.is_empty());
        on("MTL_DEBUG_LAYER") || on("METAL_DEVICE_WRAPPER_TYPE")
    }

    fn texture_format(&self) -> usize {
        TARGET_FORMAT
    }

    fn attachment_format(attachment: &Attachment) -> usize {
        attachment.format
    }

    fn attachment_size(attachment: &Attachment) -> (u32, u32) {
        (attachment.width, attachment.height)
    }

    fn report_memory(&self) {
        self.gpu.report_memory();
    }

    /// An autorelease pool around the work of the call.
    fn scope(&self) -> Pool {
        Pool::new()
    }

    // ---- frames ----

    fn wait_slot(&mut self, slot: usize) -> Result<(), Error> {
        if let Some(command_buffer) = &self.slots[slot].last {
            unsafe { msg![(): command_buffer.id(), "waitUntilCompleted"] };
        }
        Ok(())
    }

    fn slot_done(&self, slot: usize) -> bool {
        self.slots[slot].last.as_ref().is_none_or(|c| unsafe { msg![usize: c.id(), "status"] } >= STATUS_COMPLETED)
    }

    fn wait_idle(&mut self) {
        for slot in 0..self.slots.len() {
            let _ = self.wait_slot(slot);
        }
    }

    fn begin_commands(&mut self, _slot: usize) -> Result<(), Error> {
        self.frame = Some(self.gpu.command_buffer()?);
        self.drawable = NIL;
        Ok(())
    }

    fn submit(&mut self, slot: usize) -> Result<(), Error> {
        let command_buffer = self.frame.take().expect("begun by begin_commands");
        unsafe { msg![(): command_buffer.id(), "commit"] };
        self.committed(slot, command_buffer);
        Ok(())
    }

    // ---- windows (layer.rs) ----

    fn acquire(&mut self, window: &mut LayerTarget, _slot: usize, size: (u32, u32), scale: f32, clear: u32) -> Result<Option<Attachment>, Error> {
        window.resize(size.0, size.1, scale, clear >> 24 == 0xFF);
        Ok(Some(Attachment { to: Destination::Layer(window.layer()), format: TARGET_FORMAT, width: size.0, height: size.1 }))
    }

    /// A frame without a drawable (the window is hidden) left the UI pass
    /// out, but render targets were filled: it is still submitted.
    fn present(&mut self, slot: usize, _window: &mut LayerTarget, attachment: &Attachment, hook: &mut PresentHook) -> Result<(), Error> {
        let command_buffer = self.frame.take().expect("begun by begin_commands");
        let drawable = std::mem::replace(&mut self.drawable, NIL);
        unsafe {
            if hook.wait {
                // the frame is drawn before the window system hears of it
                msg![(): command_buffer.id(), "commit"];
                msg![(): command_buffer.id(), "waitUntilCompleted"];
                hook.run_before(attachment.width, attachment.height);
                if !drawable.is_null() {
                    msg![(): drawable, "present"];
                }
            } else {
                hook.run_before(attachment.width, attachment.height);
                // a frame for a layer is shown when it is drawn
                if !drawable.is_null() {
                    msg![(): command_buffer.id(), "presentDrawable:", drawable => Id];
                }
                msg![(): command_buffer.id(), "commit"];
            }
        }
        self.committed(slot, command_buffer);
        Ok(())
    }

    fn offscreen(&mut self, width: u32, height: u32) -> Result<Attachment, Error> {
        if self.offscreen.as_ref().is_none_or(|o| (o.1, o.2) != (width, height)) {
            // read back by a copy into a buffer, so it can live on the GPU only
            let texture = self.gpu.texture(TARGET_FORMAT, width.max(1), height.max(1), USAGE_RENDER_TARGET | USAGE_SHADER_READ, 1, Some(STORAGE_PRIVATE))?;
            self.offscreen = Some((texture, width, height));
        }
        let texture = self.offscreen.as_ref().expect("made above").0.id();
        Ok(Attachment { to: Destination::Texture(texture), format: TARGET_FORMAT, width, height })
    }

    // ---- textures ----

    fn create_page(&mut self, format: PageFormat, size: u32) -> Result<Obj, Error> {
        let metal_format = match format {
            PageFormat::A8 => FORMAT_R8,
            PageFormat::Bgra8 => FORMAT_BGRA8,
        };
        self.gpu.texture(metal_format, size, size, USAGE_SHADER_READ, 1, None)
    }

    fn create_layer(&mut self, width: u32, height: u32) -> Result<Obj, Error> {
        self.gpu.texture(TARGET_FORMAT, width, height, USAGE_RENDER_TARGET | USAGE_SHADER_READ, 1, Some(STORAGE_PRIVATE))
    }

    fn destroy_texture(&mut self, _texture: Obj) {
        // a frame that still uses it keeps it alive
    }

    /// Copy the changed atlas regions into the page textures: into the
    /// slot's staging buffer, then a blit in the frame's command buffer.
    /// The queue runs the blit after the frames before it, so a frame in
    /// flight never sees texels change under it (an atlas reset, a page of
    /// pictures cleared for new ones, the pages reused every frame).
    fn upload(&mut self, slot: usize, atlas: &Atlas, uploads: &[PageUpload], pages: &mut [Obj], total: usize, _reset: bool) -> Result<(), Error> {
        let command_buffer = self.frame();
        let staging = &mut self.slots[slot].staging;
        self.gpu.grow(staging, total)?;
        for upload in uploads {
            upload.write(&atlas.pages()[upload.page], staging.bytes_mut());
        }
        // SAFETY: the frame's command buffer has no encoder open (uploads
        // come first); the regions are inside the buffer and the textures.
        unsafe { layers::copy_from_buffer(command_buffer, staging.id(), uploads.iter().map(|u| (u.offset, u.row_pitch, u.rect, pages[u.page].id()))) };
        Ok(())
    }

    fn create_target(&mut self, width: u32, height: u32) -> Result<Obj, Error> {
        self.gpu.texture_with(TARGET_FORMAT, width, height, USAGE_RENDER_TARGET | USAGE_SHADER_READ, 1, Some(STORAGE_PRIVATE), true)
    }

    fn destroy_target(&mut self, _texture: Obj) {
        // a frame that still shows it keeps it alive
    }

    fn target_attachment(&self, texture: &Obj, width: u32, height: u32) -> Attachment {
        Attachment { to: Destination::Texture(texture.id()), format: TARGET_FORMAT, width, height }
    }

    fn draws_into(texture: &Obj, attachment: &Attachment) -> bool {
        matches!(attachment.to, Destination::Texture(id) if id == texture.id())
    }

    fn binding(texture: &Obj, _index: usize) -> Id {
        texture.id()
    }

    fn target_binding(texture: &Obj) -> Id {
        texture.id()
    }

    fn empty_binding(&self, index: usize) -> Id {
        self.dummies[index].id()
    }

    // ---- render targets (targets.rs) ----

    fn prepare_scenes(&mut self, scenes: &mut dyn Iterator<Item = (&Scene3d, u32, u32)>) -> Result<(), Error> {
        if scenes.next().is_none() {
            return Ok(());
        }
        if self.mesh3d.is_none() {
            self.mesh3d = Some(mesh3d::Mesh3d::new(&self.gpu)?);
        }
        self.mesh3d.as_mut().expect("made above").begin_frame();
        Ok(())
    }

    fn fill_target(&mut self, slot: usize, texture: &Obj, width: u32, height: u32, _ready: bool, fill: &mut TargetFill<TargetPass>) -> Result<(), Error> {
        let pass = TargetPass {
            device: self.gpu.device.id(),
            command_buffer: self.frame(),
            texture: texture.id(),
            pixel_format: TARGET_FORMAT,
            width,
            height,
            frame_index: slot as u32,
            frames_in_flight: FRAMES_IN_FLIGHT as u32,
        };
        match fill {
            TargetFill::Scene(scene) => self.mesh3d.as_mut().expect("made by prepare_scenes").draw(&self.gpu, &pass, scene),
            TargetFill::Custom(renderer) => {
                renderer(&pass);
                Ok(())
            }
            TargetFill::None => Ok(()),
        }
    }

    fn make_mipmaps(&mut self, _slot: usize, texture: &Obj, width: u32, height: u32) -> Result<(), Error> {
        // a texture of one pixel has no smaller level to make
        if width.max(height) > 1 {
            unsafe {
                let blit = msg![Id: self.frame(), "blitCommandEncoder"];
                msg![(): blit, "generateMipmapsForTexture:", texture.id() => Id];
                msg![(): blit, "endEncoding"];
            }
        }
        Ok(())
    }

    // ---- reading pixels back ----

    fn create_read_buffer(&mut self, bytes: usize) -> Result<Buffer, Error> {
        self.gpu.read_buffer(bytes)
    }

    fn read_buffer_size(buffer: &Buffer) -> usize {
        buffer.size
    }

    fn destroy_read_buffer(&mut self, _buffer: Buffer) {
        // freed when it is dropped
    }

    fn copy_to_buffer(&mut self, _slot: usize, from: CopySource<Self>, rect: [u32; 4], buffer: &mut Buffer, pitch: usize) {
        let texture = match from {
            CopySource::Frame(Attachment { to: Destination::Texture(texture), .. }) => *texture,
            CopySource::Target(texture) | CopySource::Layer(texture) => texture.id(),
            // a layer's drawable cannot be read
            CopySource::Frame(_) => return,
        };
        unsafe { layers::copy_to_buffer(self.frame(), texture, rect, buffer.id(), pitch) };
    }

    fn read_buffer<'a>(&'a mut self, buffer: &'a mut Buffer, len: usize) -> &'a [u8] {
        &buffer.bytes()[..len]
    }

    // ---- passes ----

    fn pipeline(&mut self, format: usize, kind: PipelineKind) -> Result<Pipeline, Error> {
        match self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            Some((_, _, p)) => Ok(Pipeline(p.id())),
            None => self.create_pipeline(format, kind),
        }
    }

    fn write_frame(&mut self, slot: usize, instances: &[u8], clips: &[u8], _steps: &[Step]) -> Result<(), Error> {
        let s = &mut self.slots[slot];
        self.gpu.grow(&mut s.instances, instances.len())?;
        self.gpu.grow(&mut s.clips, clips.len())?;
        // the one copy of the frame's data: into the memory the GPU reads
        s.instances.write(0, instances);
        s.clips.write(0, clips);
        Ok(())
    }

    fn begin_pass(&mut self, slot: usize, _step: usize, to: PassTarget<Self>, clear: Option<[f32; 4]>, size: [u32; 2]) -> Result<bool, Error> {
        let texture = match to {
            PassTarget::Pool(texture) => texture.id(),
            PassTarget::Frame(Attachment { to: Destination::Texture(texture), .. }) => *texture,
            PassTarget::Frame(Attachment { to: Destination::Layer(layer), .. }) => unsafe {
                // as late as possible: the system has few drawables
                rf_trace::zone!("mtl.acquire");
                self.drawable = msg![Id: *layer, "nextDrawable"];
                msg![Id: self.drawable, "texture"] // nil gives nil
            },
        };
        if texture.is_null() {
            return Ok(false);
        }
        let s = &self.slots[slot];
        let viewport = mtl::Viewport::new(size[0], size[1]);
        let size = [size[0] as f32, size[1] as f32];
        unsafe {
            let pass = mtl::color_pass(texture, clear.map(Into::into), None);
            let encoder = msg![Id: self.frame(), "renderCommandEncoderWithDescriptor:", pass => Id];
            if encoder.is_null() {
                return Err(Error::Metal { call: "renderCommandEncoderWithDescriptor", message: String::new() });
            }
            msg![(): encoder, "setViewport:", viewport => mtl::Viewport];
            // buffer 0: instances, 1: clips, 2: the viewport size (see shaders/msl/ui.metal)
            msg![(): encoder, "setVertexBuffer:offset:atIndex:", s.instances.id() => Id, 0 => usize, 0 => usize];
            msg![(): encoder, "setVertexBuffer:offset:atIndex:", s.clips.id() => Id, 0 => usize, 1 => usize];
            msg![(): encoder, "setFragmentBuffer:offset:atIndex:", s.clips.id() => Id, 0 => usize, 1 => usize];
            msg![(): encoder, "setVertexBytes:length:atIndex:", size.as_ptr().cast() => *const c_void, 8 => usize, 2 => usize];
            self.encoder = encoder;
        }
        Ok(true)
    }

    fn set_pipeline(&mut self, _slot: usize, pipeline: Pipeline) {
        unsafe { msg![(): self.encoder, "setRenderPipelineState:", pipeline.0 => Id] };
    }

    /// Texture 0: mask page, texture 1: color page. (The texture is only
    /// given to Metal, never read here.)
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    fn bind(&mut self, _slot: usize, index: usize, texture: Id) {
        unsafe { msg![(): self.encoder, "setFragmentTexture:atIndex:", texture => Id, index => usize] };
    }

    fn draw(&mut self, _slot: usize, first: u32, count: u32) {
        unsafe {
            // the shader counts instances from the batch's first one
            msg![(): self.encoder, "setVertexBufferOffset:atIndex:", first as usize * size_of::<Instance>() => usize, 0 => usize];
            msg![(): self.encoder, "drawPrimitives:vertexStart:vertexCount:instanceCount:",
                TRIANGLE_STRIP => usize, 0 => usize, 4 => usize, count as usize => usize];
        }
    }

    fn end_pass(&mut self, _slot: usize) {
        unsafe { msg![(): self.encoder, "endEncoding"] };
        self.encoder = NIL;
    }

    fn copy(&mut self, _slot: usize, from: &Obj, to: &mut Obj, rect: [u32; 4], at: [u32; 2]) {
        // SAFETY: every encoder of this command buffer was ended
        unsafe { layers::copy(self.frame(), from.id(), to.id(), rect, at) };
    }

    // ---- the profiler ----

    /// Read the GPU times of finished frames, oldest first (zones of a
    /// lane must come in time order). It never waits.
    fn collect_timing(&mut self) {
        let mut order: [usize; FRAMES_IN_FLIGHT] = std::array::from_fn(|slot| slot);
        order.sort_by_key(|&slot| self.slots[slot].submitted);
        for slot in order {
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

    /// Always `Some(true)`: the GPU's times are on the CPU's clock.
    fn gpu_timing(&self) -> Option<bool> {
        Some(true)
    }

    fn set_tool_timing(&mut self, on: bool) {
        self.timing.set_tool(on);
    }
}
