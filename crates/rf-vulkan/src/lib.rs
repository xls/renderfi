//! rf-vulkan: the Vulkan backend of renderfi.
//!
//! It draws the frames made by [`rf_render::gpu::Builder`]: it uploads the
//! instance and clip buffers and the changed atlas regions, then draws each
//! batch with one instanced draw call. All the API-neutral work (batching,
//! atlas, clips) is in `rf-render::gpu`; this crate only talks to Vulkan.
//!
//! Requirements: **Vulkan 1.3** (for dynamic rendering). The library is loaded
//! at run time (`libvulkan.so.1`, `vulkan-1.dll`, MoltenVK), so a program still
//! starts without it and [`VulkanRenderer::new`] returns an error.
//!
//! - Headless: [`VulkanRenderer::render_to_surface`] renders offscreen and
//!   reads the pixels back (tests, golden images).
//! - Windows: [`VulkanRenderer::create_wayland_target`] /
//!   [`VulkanRenderer::create_xlib_target`] take raw handles from the host
//!   (this crate does not depend on rf-platform), then
//!   [`VulkanRenderer::present`] draws and shows a frame.
//!
//! - Render targets: named textures an image node shows, filled by a display
//!   list, by the built-in 3D pipeline or by app code with raw Vulkan
//!   handles (`targets.rs`, `mesh3d.rs`; the API is
//!   [`rf_render::gpu::RenderTargets`]).
//!
//! Set `RF_VULKAN_VALIDATION=1` to turn on `VK_LAYER_KHRONOS_validation` (when
//! it is installed) and print its messages to stderr.
//!
//! The shaders are `shaders/ui.vert` and `shaders/ui.frag`, compiled to SPIR-V
//! by `scripts/compile_shaders.sh`. The `.spv` files are checked in.

mod drivers;
mod gpu;
mod layers;
mod loader;
mod swapchain;
mod timing;
#[rustfmt::skip] // mechanical bindings, laid out like the Vulkan headers
mod vk;

pub use gpu::Error;
pub use rf_render::gpu::FrameStats;
pub use swapchain::{PresentHook, SwapchainTarget};
pub use targets::{TargetPass, TargetRenderer};

use gpu::{COLOR_LAYERS, Gpu, HostBuffer, Image, check};
use rf_render::gpu::{
    BuildStats, Builder, BuilderOptions, Clip, FRAMES_IN_FLIGHT, FrameRing, Instance, MAX_LAYER_TEXTURES, MAX_PAGE_TEXTURES, MAX_TARGETS, PageFormat,
    PageRef, PageUpload, PipelineKind, Step, as_bytes, clear_color, draws, pipelines_needed, plan_uploads, read_back,
};
pub use rf_render::Overlay;
use rf_render::{DisplayList, Surface};
use rf_text::FontCollection;
use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::null;
use std::sync::Arc;
use std::time::Instant;
use vk::*;

/// Format of the offscreen target: the bytes are B G R A like `Surface` pixels.
const OFFSCREEN_FORMAT: VkFormat = VK_FORMAT_B8G8R8A8_UNORM;

/// Include SPIR-V as 32 bit words (the bytes in a `static` have no alignment).
macro_rules! include_spirv {
    ($path:literal) => {{
        #[repr(C, align(4))]
        struct Aligned<T: ?Sized>(T);
        static WORDS: &Aligned<[u8]> = &Aligned(*include_bytes!($path));
        &WORDS.0
    }};
}
// after the macro, which they use
mod mesh3d;
mod targets;

static VERTEX_SPIRV: &[u8] = include_spirv!("../../../shaders/ui.vert.spv");
static FRAGMENT_SPIRV: &[u8] = include_spirv!("../../../shaders/ui.frag.spv");
/// The fragment shader for batches with a transform (`Batch::transformed`).
static TRANSFORM_FRAGMENT_SPIRV: &[u8] = include_spirv!("../../../shaders/ui.transform.frag.spv");
/// The fragment shader for effect instances (`Batch::effect`).
static EFFECTS_FRAGMENT_SPIRV: &[u8] = include_spirv!("../../../shaders/ui.effects.frag.spv");

#[derive(Clone, Copy, Debug, Default)]
pub struct VulkanOptions {
    /// Turn the validation layer on or off. `None`: on when the environment
    /// variable `RF_VULKAN_VALIDATION` is `1`.
    pub validation: Option<bool>,
    /// Atlas page size and budget.
    pub builder: BuilderOptions,
    /// LCD text (a blend per color channel). `None`: on when the GPU has
    /// dual-source blending. `Some(false)`: LCD text is drawn gray.
    pub lcd_text: Option<bool>,
    /// Map GPU times to the CPU clock with `VK_EXT_calibrated_timestamps`
    /// (for the profiler). `None`: when the GPU has it. `Some(false)`: never;
    /// GPU times are then placed by the submit times, as on GPUs without
    /// the extension (tests use this to check that path).
    pub calibrated_timestamps: Option<bool>,
}

/// The texture of one atlas page.
struct PageTexture {
    image: Image,
    format: PageFormat,
    /// Binds the texture to the fragment shader.
    set: VkDescriptorSet,
    /// False until the first upload: the image has no layout yet.
    ready: bool,
}

/// What one frame in flight owns. Reused when the GPU finished that frame.
struct FrameSlot {
    cmd: VkCommandBuffer,
    /// Signaled when the GPU finished the frame.
    fence: VkFence,
    instances: HostBuffer,
    clips: HostBuffer,
    /// Atlas texels on their way to the textures.
    staging: HostBuffer,
    /// Binds `clips` to the vertex shader.
    clip_set: VkDescriptorSet,
}

struct Offscreen {
    image: Image,
    width: u32,
    height: u32,
    readback: HostBuffer,
}

/// Where a frame is drawn.
struct Attachment {
    image: VkImage,
    view: VkImageView,
    format: VkFormat,
    width: u32,
    height: u32,
    /// The layout the image is left in after drawing.
    final_layout: VkImageLayout,
}

pub struct VulkanRenderer {
    gpu: Arc<Gpu>,
    builder: Builder,
    pool: VkCommandPool,
    sampler: VkSampler,
    clip_layout: VkDescriptorSetLayout,
    page_layout: VkDescriptorSetLayout,
    pipeline_layout: VkPipelineLayout,
    descriptor_pool: VkDescriptorPool,
    /// Vertex, fragment, fragment with transforms, fragment with effects.
    shaders: [VkShaderModule; 4],
    /// One pipeline per target format (dynamic rendering fixes the format)
    /// and kind of batch.
    pipelines: Vec<(VkFormat, PipelineKind, VkPipeline)>,
    slots: Vec<FrameSlot>,
    /// Picks the slot of each new frame.
    ring: FrameRing,
    /// Scratch list: where the changed atlas regions go in the staging buffer.
    uploads: Vec<PageUpload>,
    /// By atlas page index.
    pages: Vec<PageTexture>,
    /// Bound for batches that use no page of a format: R8 then BGRA8.
    dummies: Vec<PageTexture>,
    offscreen: Option<Offscreen>,
    targets: targets::Targets,
    /// Scratch list: the sizes of the pool textures a frame needs.
    layer_sizes: Vec<rf_render::gpu::LayerTexture>,
    /// The pool textures of effect layers.
    layers: layers::Layers,
    /// GPU timestamps for the profiler (off unless tracing is on).
    timing: timing::Timing,
    /// `VulkanOptions::calibrated_timestamps` is not `Some(false)`.
    calibrate: bool,
    stats: FrameStats,
}

// SAFETY: the renderer owns its Vulkan objects and they are not tied to a
// thread. All use goes through `&mut self`.
unsafe impl Send for VulkanRenderer {}

impl VulkanRenderer {
    /// Load Vulkan and make a device. Needs no window.
    pub fn new(options: &VulkanOptions) -> Result<VulkanRenderer, Error> {
        let validation = options.validation.unwrap_or_else(|| std::env::var("RF_VULKAN_VALIDATION").is_ok_and(|v| v == "1"));
        let gpu = {
            let _start = rf_trace::startup::span("vulkan: load, instance, device");
            Arc::new(Gpu::new(validation, options.lcd_text.unwrap_or(true))?)
        };
        let _start = rf_trace::startup::span("vulkan: shaders, layouts, pools");
        Self::with_gpu(gpu, options)
    }

    /// Another renderer on the same device, for another window: it has its
    /// own glyph atlas, frames and render targets, and shares the device,
    /// its queue and the loaded driver. Use it from the same thread.
    pub fn share_device(&self, options: &VulkanOptions) -> Result<VulkanRenderer, Error> {
        Self::with_gpu(self.gpu.clone(), options)
    }

    fn with_gpu(gpu: Arc<Gpu>, options: &VulkanOptions) -> Result<VulkanRenderer, Error> {
        // Start with null handles: if a step fails, `Drop` frees what exists.
        let mut r = VulkanRenderer {
            gpu,
            builder: Builder::new(options.builder),
            pool: VK_NULL_HANDLE,
            sampler: VK_NULL_HANDLE,
            clip_layout: VK_NULL_HANDLE,
            page_layout: VK_NULL_HANDLE,
            pipeline_layout: VK_NULL_HANDLE,
            descriptor_pool: VK_NULL_HANDLE,
            shaders: [VK_NULL_HANDLE; 4],
            pipelines: Vec::new(),
            slots: Vec::new(),
            ring: FrameRing::default(),
            uploads: Vec::new(),
            pages: Vec::new(),
            dummies: Vec::new(),
            offscreen: None,
            targets: targets::Targets::default(),
            layer_sizes: Vec::new(),
            layers: layers::Layers::default(),
            timing: timing::Timing::NONE,
            calibrate: options.calibrated_timestamps != Some(false),
            stats: FrameStats::default(),
        };
        r.init()?;
        Ok(r)
    }

    fn init(&mut self) -> Result<(), Error> {
        let gpu = self.gpu.clone();
        let (f, device) = (&gpu.fns, gpu.device);
        unsafe {
            let info = VkCommandPoolCreateInfo {
                flags: VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,
                queueFamilyIndex: gpu.queue_family,
                ..Default::default()
            };
            check("vkCreateCommandPool", (f.vkCreateCommandPool)(device, &info, null(), &mut self.pool))?;

            // Sprites are read texel by texel (`texelFetch`), so nearest is enough.
            let info = VkSamplerCreateInfo {
                magFilter: VK_FILTER_NEAREST,
                minFilter: VK_FILTER_NEAREST,
                mipmapMode: VK_SAMPLER_MIPMAP_MODE_NEAREST,
                addressModeU: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                addressModeV: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                addressModeW: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                ..Default::default()
            };
            check("vkCreateSampler", (f.vkCreateSampler)(device, &info, null(), &mut self.sampler))?;

            // set 0: the clip table (vertex shader; the fragment shader reads it for
            // transformed instances). sets 1 and 2: mask and color page (fragment shader).
            let layout = |descriptor_type, stage, out: &mut VkDescriptorSetLayout| {
                let binding = VkDescriptorSetLayoutBinding {
                    binding: 0,
                    descriptorType: descriptor_type,
                    descriptorCount: 1,
                    stageFlags: stage,
                    ..Default::default()
                };
                let info = VkDescriptorSetLayoutCreateInfo { bindingCount: 1, pBindings: &binding, ..Default::default() };
                check("vkCreateDescriptorSetLayout", (f.vkCreateDescriptorSetLayout)(device, &info, null(), out))
            };
            layout(VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, &mut self.clip_layout)?;
            layout(VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, VK_SHADER_STAGE_FRAGMENT_BIT, &mut self.page_layout)?;

            let set_layouts = [self.clip_layout, self.page_layout, self.page_layout];
            let push = VkPushConstantRange { stageFlags: VK_SHADER_STAGE_VERTEX_BIT, offset: 0, size: 8 };
            let info = VkPipelineLayoutCreateInfo {
                setLayoutCount: set_layouts.len() as u32,
                pSetLayouts: set_layouts.as_ptr(),
                pushConstantRangeCount: 1,
                pPushConstantRanges: &push,
                ..Default::default()
            };
            check("vkCreatePipelineLayout", (f.vkCreatePipelineLayout)(device, &info, null(), &mut self.pipeline_layout))?;

            // pages, the two dummies, render targets, pool textures of effect layers
            let page_sets = MAX_PAGE_TEXTURES + 2 + MAX_TARGETS + MAX_LAYER_TEXTURES;
            let sizes = [
                VkDescriptorPoolSize { r#type: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, descriptorCount: FRAMES_IN_FLIGHT as u32 },
                VkDescriptorPoolSize { r#type: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, descriptorCount: page_sets },
            ];
            let info = VkDescriptorPoolCreateInfo {
                maxSets: FRAMES_IN_FLIGHT as u32 + page_sets,
                poolSizeCount: 2,
                pPoolSizes: sizes.as_ptr(),
                ..Default::default()
            };
            check("vkCreateDescriptorPool", (f.vkCreateDescriptorPool)(device, &info, null(), &mut self.descriptor_pool))?;

            for (module, code) in self.shaders.iter_mut().zip([VERTEX_SPIRV, FRAGMENT_SPIRV, TRANSFORM_FRAGMENT_SPIRV, EFFECTS_FRAGMENT_SPIRV]) {
                let info = VkShaderModuleCreateInfo { codeSize: code.len(), pCode: code.as_ptr() as *const u32, ..Default::default() };
                check("vkCreateShaderModule", (f.vkCreateShaderModule)(device, &info, null(), module))?;
            }

            for _ in 0..FRAMES_IN_FLIGHT {
                let mut slot = FrameSlot {
                    cmd: std::ptr::null_mut(),
                    fence: VK_NULL_HANDLE,
                    instances: HostBuffer::EMPTY,
                    clips: HostBuffer::EMPTY,
                    staging: HostBuffer::EMPTY,
                    clip_set: self.allocate_set(self.clip_layout)?,
                };
                let info = VkCommandBufferAllocateInfo {
                    commandPool: self.pool,
                    level: VK_COMMAND_BUFFER_LEVEL_PRIMARY,
                    commandBufferCount: 1,
                    ..Default::default()
                };
                check("vkAllocateCommandBuffers", (f.vkAllocateCommandBuffers)(device, &info, &mut slot.cmd))?;
                let info = VkFenceCreateInfo { flags: VK_FENCE_CREATE_SIGNALED_BIT, ..Default::default() };
                check("vkCreateFence", (f.vkCreateFence)(device, &info, null(), &mut slot.fence))?;
                self.slots.push(slot);
            }
        }
        self.timing = timing::Timing::new(&gpu, FRAMES_IN_FLIGHT, self.calibrate);
        for format in [PageFormat::A8, PageFormat::Bgra8] {
            let dummy = self.create_page_texture(format, 1, None)?;
            self.dummies.push(dummy);
        }
        Ok(())
    }

    /// Name of the GPU in use.
    pub fn device_name(&self) -> &str {
        &self.gpu.device_name
    }

    /// True when LCD text is drawn as such (on opaque targets): the GPU has
    /// dual-source blending. Otherwise it is drawn with gray smoothing.
    pub fn lcd_text(&self) -> bool {
        self.gpu.dual_source
    }

    /// True when the validation layer is on and prints messages.
    pub fn validation_enabled(&self) -> bool {
        self.gpu.validation
    }

    /// See [`gpu::validation_message_count`].
    pub fn validation_message_count() -> u64 {
        gpu::validation_message_count()
    }

    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// How GPU work is timed for the profiler (rf-trace) while tracing is
    /// on: `None` when the GPU has no timestamps, `Some(true)` when GPU
    /// times are mapped to the CPU clock with `VK_EXT_calibrated_timestamps`,
    /// `Some(false)` when each frame is placed at its submit time.
    pub fn gpu_timing(&self) -> Option<bool> {
        self.timing.calibrated()
    }

    /// Make all GPU work of this renderer a tool's: it draws a tool's own
    /// window (the profiler's). Its GPU time then goes to the lane "GPU
    /// tools" and never counts as the app's.
    pub fn set_tool_timing(&mut self, on: bool) {
        self.timing.set_tool(on);
    }

    /// Read the GPU timestamps of finished frames now (it never waits).
    /// Each new frame does this itself; call it when no frame follows.
    pub fn collect_gpu_timing(&mut self) {
        self.timing.collect(&self.gpu);
    }

    /// Wait until the GPU has drawn every frame given to it so far.
    pub fn wait_idle(&self) {
        self.gpu.wait_idle();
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
        self.render_to_surface_with_overlay(list, None, fonts, width, height, scale, clear)
    }

    /// [`VulkanRenderer::render_to_surface`] with a tool's picture on top
    /// (see [`VulkanRenderer::present_with_overlay`]).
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
    ) -> Result<Surface, Error> {
        let mut surface = Surface::new(width, height); // also checks the size
        self.draw_offscreen_with_overlay(list, overlay, fonts, width, height, scale, clear, true)?;
        let t0 = Instant::now();
        let bytes = width as usize * height as usize * 4;
        let source = &self.offscreen.as_ref().expect("made by draw_offscreen").readback.bytes()[..bytes];
        read_back(&mut surface, source, width as usize * 4);
        self.stats.readback_micros = t0.elapsed().as_micros();
        Ok(surface)
    }

    /// Render `list` into the offscreen image and wait until the GPU is done.
    /// With `read_back` the pixels are also copied to a CPU-visible buffer.
    /// Without it this is what a window frame costs: use it to measure.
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
        self.draw_offscreen_with_overlay(list, None, fonts, width, height, scale, clear, read_back)
    }

    /// [`VulkanRenderer::draw_offscreen`] with a tool's picture on top (see
    /// [`VulkanRenderer::present_with_overlay`]).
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
    ) -> Result<(), Error> {
        let slot = self.begin_frame()?;
        let gpu = self.gpu.clone();
        if self.offscreen.as_ref().is_none_or(|o| (o.width, o.height) != (width, height)) {
            gpu.wait_idle();
            let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
            let image = gpu.create_image(width, height, OFFSCREEN_FORMAT, usage)?;
            if let Some(mut old) = self.offscreen.replace(Offscreen { image, width, height, readback: HostBuffer::EMPTY }) {
                gpu.destroy_image(&old.image);
                gpu.destroy_host_buffer(&mut old.readback);
            }
        }
        let offscreen = self.offscreen.as_mut().expect("made above");
        if read_back {
            gpu.grow_host_buffer(&mut offscreen.readback, width as usize * height as usize * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, true)?;
        }
        let (image, readback) = (offscreen.image, offscreen.readback.buffer);

        let target = Attachment {
            image: image.image,
            view: image.view,
            format: OFFSCREEN_FORMAT,
            width,
            height,
            final_layout: VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
        };
        let cmd = self.record(slot, &target, list, overlay, fonts, scale, clear)?;
        if read_back {
            let copy =
                VkBufferImageCopy { imageSubresource: COLOR_LAYERS, imageExtent: VkExtent3D { width, height, depth: 1 }, ..Default::default() };
            unsafe { (gpu.fns.vkCmdCopyImageToBuffer)(cmd, image.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, readback, 1, &copy) };
        }
        let t0 = Instant::now();
        self.submit(slot, &[], &[])?;
        self.wait(slot)?;
        self.stats.gpu_micros = t0.elapsed().as_micros();
        Ok(())
    }

    // ---- frame steps, shared by offscreen and window rendering ------------------

    /// Wait until the GPU finished the frame that used `slot`.
    fn wait(&mut self, slot: usize) -> Result<(), Error> {
        rf_trace::zone!("vk.wait_gpu");
        let (f, device, fence) = (&self.gpu.fns, self.gpu.device, self.slots[slot].fence);
        // a timed frame that is still running: the end of the wait tells
        // when it ended (for GPU times without calibrated timestamps)
        let blocks = self.timing.pending(slot) && unsafe { (f.vkWaitForFences)(device, 1, &fence, 1, 0) } == VK_TIMEOUT;
        check("vkWaitForFences", unsafe { (f.vkWaitForFences)(device, 1, &fence, 1, u64::MAX) })?;
        if blocks {
            self.timing.seen_done(slot, rf_trace::now_ns());
        }
        Ok(())
    }

    /// Pick the slot for a new frame. Its buffers are free to reuse after this.
    fn begin_frame(&mut self) -> Result<usize, Error> {
        let slot = self.ring.advance();
        self.wait(slot)?;
        // the reads of the slot's last frame are done
        self.targets.slot_free(&self.gpu, slot);
        self.timing.collect(&self.gpu);
        Ok(slot)
    }

    /// Build the frame and record all of it into the slot's command buffer:
    /// uploads, then the draw calls into `target`. The command buffer is
    /// left open so the caller can add its own commands before `submit`.
    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        slot: usize,
        target: &Attachment,
        list: &DisplayList,
        mut overlay: Option<Overlay>,
        fonts: &FontCollection,
        scale: f32,
        clear: u32,
    ) -> Result<VkCommandBuffer, Error> {
        rf_trace::zone!("vk.record");
        let gpu = self.gpu.clone();
        let f = &gpu.fns;
        let cmd = self.slots[slot].cmd;

        // LCD text needs a blend per channel and an opaque target
        self.builder.set_lcd(gpu.dual_source && clear >> 24 == 0xFF);
        self.builder.set_clear(clear);
        self.builder.build_with_overlay(list, overlay.as_mut(), fonts, target.width, target.height, scale);
        let build = self.builder.stats();
        // The plain pipeline, and the ones for batches with a transform or
        // with LCD text. Those are only made when a frame first needs them.
        // (A frame with effect layers also draws into pool textures: see below.)
        let mut pipelines = [VK_NULL_HANDLE; PipelineKind::COUNT];
        let effects = self.builder.frame().steps.len() > 1;
        // which kinds the steps into the frame's target need, and the ones into pool textures
        let needed = pipelines_needed(&self.builder.frame());
        let mut pool_pipelines = [VK_NULL_HANDLE; PipelineKind::COUNT];
        for kind in PipelineKind::ALL {
            if needed[0][kind as usize] {
                pipelines[kind as usize] = self.pipeline(target.format, kind)?;
            }
            if needed[1][kind as usize] {
                pool_pipelines[kind as usize] = self.pipeline(OFFSCREEN_FORMAT, kind)?;
            }
        }
        if effects || !self.layers.textures.is_empty() {
            let mut wanted = std::mem::take(&mut self.layer_sizes);
            wanted.clear();
            wanted.extend_from_slice(self.builder.frame().layers);
            let made = self.prepare_layers(&wanted);
            self.layer_sizes = wanted;
            made?;
        }
        let t0 = Instant::now();
        let shows_targets = !self.builder.targets().is_empty();
        // pixels of targets the app asked for: this frame copies them
        let reads_targets = self.targets.reads.has_waiting();
        if shows_targets || reads_targets {
            self.prepare_targets()?;
        }
        let begin = VkCommandBufferBeginInfo { flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT, ..Default::default() };
        check("vkBeginCommandBuffer", unsafe { (f.vkBeginCommandBuffer)(cmd, &begin) })?;
        self.timing.begin_frame(&gpu, slot, cmd, rf_trace::site!("gpu.frame"));
        self.timing.begin(&gpu, slot, cmd, rf_trace::site!("gpu.upload"));
        let atlas_bytes = self.upload_atlas(slot)?;
        self.timing.end(&gpu, slot, cmd);
        let mut target_fills = if shows_targets { self.fill_targets(slot, cmd, target.image)? } else { 0 };
        if reads_targets {
            target_fills += self.read_targets(slot, cmd, target.image)?;
        }

        // The frame borrows the builder; it was built above, so this is only a view.
        let frame = self.builder.frame();
        let s = &mut self.slots[slot];
        let (instances, clips) = (as_bytes(frame.instances), as_bytes(frame.clips));
        gpu.grow_host_buffer(&mut s.instances, instances.len().max(1), VK_BUFFER_USAGE_VERTEX_BUFFER_BIT, false)?;
        if gpu.grow_host_buffer(&mut s.clips, clips.len(), VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, false)? {
            let info = VkDescriptorBufferInfo { buffer: s.clips.buffer, offset: 0, range: s.clips.size as u64 };
            let write = VkWriteDescriptorSet {
                dstSet: s.clip_set,
                descriptorCount: 1,
                descriptorType: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                pBufferInfo: &info,
                ..Default::default()
            };
            unsafe { (f.vkUpdateDescriptorSets)(gpu.device, 1, &write, 0, null()) };
        }
        s.instances.write(0, instances);
        s.clips.write(0, clips);

        let page_set = |page: PageRef, dummy: usize| match page {
            PageRef::None => self.dummies[dummy].set,
            PageRef::Target(index) => self.targets.frame_sets[index],
            PageRef::Page(index) => self.pages[index].set,
            PageRef::Layer(index) => self.layers.sets[index],
        };
        // the overlay's draws come last: a tool's GPU time (timing.rs)
        let overlay_first = frame.overlay.map(|b| frame.batches[b].first);
        // The steps of the frame, in order. Without effect layers there is
        // one: all batches into the target.
        if effects {
            self.timing.begin(&gpu, slot, cmd, rf_trace::site!("gpu.layers"));
        }
        for step in frame.steps {
            let (to, first, count, clear_to, size) = match *step {
                Step::Copy { from, to, rect, at } => {
                    layers::copy(&gpu, &mut self.layers.textures, cmd, from, to, rect, at);
                    continue;
                }
                Step::Draw { target, first, count, clear, size } => (target, first, count, clear, size),
            };
            // where the step draws: the image, its view, the layouts before and after, its pipelines
            let (image, view, before, after, pipelines) = match to {
                None => {
                    if effects {
                        self.timing.end(&gpu, slot, cmd);
                    }
                    self.timing.begin(&gpu, slot, cmd, rf_trace::site!("gpu.ui_pass"));
                    (target.image, target.view, VK_IMAGE_LAYOUT_UNDEFINED, target.final_layout, &pipelines)
                }
                Some(pool_slot) => {
                    let Some(texture) = self.layers.textures.get_mut(pool_slot as usize) else { continue };
                    let before = if texture.ready { VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL } else { VK_IMAGE_LAYOUT_UNDEFINED };
                    texture.ready = true;
                    (texture.image.image, texture.image.view, before, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, &pool_pipelines)
                }
            };
            let clear_color = clear_color(clear_to, clear);
            let area = VkRect2D { offset: VkOffset2D::default(), extent: VkExtent2D { width: size[0], height: size[1] } };
            let attachment = VkRenderingAttachmentInfo {
                imageView: view,
                imageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                loadOp: if clear_color.is_none() { VK_ATTACHMENT_LOAD_OP_LOAD } else { VK_ATTACHMENT_LOAD_OP_CLEAR },
                storeOp: VK_ATTACHMENT_STORE_OP_STORE,
                clearValue: VkClearValue { color: clear_color.unwrap_or_default() },
                ..Default::default()
            };
            let rendering =
                VkRenderingInfo { renderArea: area, layerCount: 1, colorAttachmentCount: 1, pColorAttachments: &attachment, ..Default::default() };
            let viewport = VkViewport { x: 0.0, y: 0.0, width: size[0] as f32, height: size[1] as f32, minDepth: 0.0, maxDepth: 1.0 };
            let size = [size[0] as f32, size[1] as f32];
            unsafe {
                gpu.transition(cmd, image, before, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
                (f.vkCmdBeginRendering)(cmd, &rendering);
                (f.vkCmdSetViewport)(cmd, 0, 1, &viewport);
                (f.vkCmdSetScissor)(cmd, 0, 1, &area);
                (f.vkCmdPushConstants)(cmd, self.pipeline_layout, VK_SHADER_STAGE_VERTEX_BIT, 0, 8, size.as_ptr() as *const c_void);
                (f.vkCmdBindVertexBuffers)(cmd, 0, 1, &s.instances.buffer, &0);
                let mut overlay_open = false;
                for draw in draws(&frame.batches[first as usize..(first + count) as usize]) {
                    if !overlay_open && overlay_first.is_some_and(|first| draw.first >= first) {
                        self.timing.begin_tool(&gpu, slot, cmd, rf_trace::site!("gpu.overlay"));
                        overlay_open = true;
                    }
                    if draw.bind_pipeline {
                        (f.vkCmdBindPipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipelines[draw.pipeline as usize]);
                    }
                    // set 0: clips, set 1: mask page, set 2: color page
                    let sets = [s.clip_set, page_set(draw.mask, 0), page_set(draw.color, 1)];
                    (f.vkCmdBindDescriptorSets)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, self.pipeline_layout, 0, 3, sets.as_ptr(), 0, null());
                    (f.vkCmdDraw)(cmd, 4, draw.count, 0, draw.first);
                }
                if overlay_open {
                    self.timing.end(&gpu, slot, cmd);
                }
                (f.vkCmdEndRendering)(cmd);
                gpu.transition(cmd, image, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, after);
            }
        }
        self.timing.end(&gpu, slot, cmd);
        self.stats = FrameStats::recorded(build, &frame, atlas_bytes, target_fills, t0);
        Ok(cmd)
    }

    /// End the slot's command buffer and give it to the GPU.
    fn submit(&mut self, slot: usize, wait: &[VkSemaphore], signal: &[VkSemaphore]) -> Result<(), Error> {
        let t0 = Instant::now();
        rf_trace::zone!("vk.submit");
        let (cmd, fence) = (self.slots[slot].cmd, self.slots[slot].fence);
        self.timing.end_frame(&self.gpu, slot, cmd);
        let f = &self.gpu.fns;
        let stages = [VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT; 1];
        assert!(wait.len() <= stages.len());
        let info = VkSubmitInfo {
            waitSemaphoreCount: wait.len() as u32,
            pWaitSemaphores: wait.as_ptr(),
            pWaitDstStageMask: stages.as_ptr(),
            commandBufferCount: 1,
            pCommandBuffers: &cmd,
            signalSemaphoreCount: signal.len() as u32,
            pSignalSemaphores: signal.as_ptr(),
            ..Default::default()
        };
        unsafe {
            check("vkEndCommandBuffer", (f.vkEndCommandBuffer)(cmd))?;
            check("vkResetFences", (f.vkResetFences)(self.gpu.device, 1, &fence))?;
        }
        // the GPU cannot start the frame before this
        let submit_ns = self.timing.submit_time();
        unsafe {
            let submitted = check("vkQueueSubmit", (f.vkQueueSubmit)(self.gpu.queue, 1, &info, fence));
            if submitted.is_err() {
                // Nothing will signal the fence now. Make a signaled one so the slot stays usable.
                (f.vkDestroyFence)(self.gpu.device, fence, null());
                let info = VkFenceCreateInfo { flags: VK_FENCE_CREATE_SIGNALED_BIT, ..Default::default() };
                check("vkCreateFence", (f.vkCreateFence)(self.gpu.device, &info, null(), &mut self.slots[slot].fence))?;
            }
            submitted?;
        }
        self.targets.reads.submitted(slot);
        self.timing.submitted(slot, submit_ns);
        self.stats.submit_micros = t0.elapsed().as_micros();
        Ok(())
    }

    /// Copy the changed atlas regions into the page textures.
    /// Returns the number of bytes uploaded.
    fn upload_atlas(&mut self, slot: usize) -> Result<usize, Error> {
        let gpu = self.gpu.clone();
        // offsets of copies must be multiples of 4 (the texel size of BGRA8)
        let total = plan_uploads(self.builder.atlas(), 1, 4, &mut self.uploads);
        let stale_dummies = self.dummies.iter().any(|d| !d.ready);
        if total == 0 && !stale_dummies {
            return Ok(0);
        }
        // make the textures first: this can need the device to be idle
        for index in 0..self.builder.atlas().pages().len() {
            let page = &self.builder.atlas().pages()[index];
            let (format, size) = (page.format(), page.size());
            if page.dirty().is_some() && self.pages.get(index).is_none_or(|t| t.format != format) {
                let old = (index < self.pages.len()).then(|| &self.pages[index]);
                let texture = self.create_page_texture(format, size, old.map(|t| t.set))?;
                match self.pages.get_mut(index) {
                    Some(old) => {
                        // the page changed its format after an atlas reset
                        gpu.wait_idle();
                        gpu.destroy_image(&old.image);
                        *old = texture;
                    }
                    None => self.pages.push(texture),
                }
            }
        }

        let s = &mut self.slots[slot];
        gpu.grow_host_buffer(&mut s.staging, total, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, false)?;
        let cmd = s.cmd;
        for upload in &self.uploads {
            let texture = &mut self.pages[upload.page];
            upload.write(&self.builder.atlas().pages()[upload.page], s.staging.bytes_mut());
            let copy = VkBufferImageCopy {
                bufferOffset: upload.offset as u64,
                imageSubresource: COLOR_LAYERS,
                imageOffset: VkOffset3D { x: upload.rect[0] as i32, y: upload.rect[1] as i32, z: 0 },
                imageExtent: VkExtent3D { width: upload.width(), height: upload.height(), depth: 1 },
                ..Default::default()
            };
            let old = if texture.ready { VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL } else { VK_IMAGE_LAYOUT_UNDEFINED };
            gpu.transition(cmd, texture.image.image, old, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
            unsafe { (gpu.fns.vkCmdCopyBufferToImage)(cmd, s.staging.buffer, texture.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy) };
            gpu.transition(cmd, texture.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
            texture.ready = true;
        }
        // The dummies are never read, but a bound texture needs defined
        // contents and the right layout: clear them once.
        for dummy in self.dummies.iter_mut().filter(|d| !d.ready) {
            gpu.transition(cmd, dummy.image.image, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
            let zero = VkClearValue::default();
            unsafe { (gpu.fns.vkCmdClearColorImage)(cmd, dummy.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &zero, 1, &gpu::COLOR_RANGE) };
            gpu.transition(cmd, dummy.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
            dummy.ready = true;
        }
        self.builder.uploads_done();
        Ok(total)
    }

    fn allocate_set(&self, layout: VkDescriptorSetLayout) -> Result<VkDescriptorSet, Error> {
        let info =
            VkDescriptorSetAllocateInfo { descriptorPool: self.descriptor_pool, descriptorSetCount: 1, pSetLayouts: &layout, ..Default::default() };
        let mut set = VK_NULL_HANDLE;
        check("vkAllocateDescriptorSets", unsafe { (self.gpu.fns.vkAllocateDescriptorSets)(self.gpu.device, &info, &mut set) })?;
        Ok(set)
    }

    /// A `size x size` texture for an atlas page, bound through `set` (a new
    /// set when `None`).
    fn create_page_texture(&self, format: PageFormat, size: u32, set: Option<VkDescriptorSet>) -> Result<PageTexture, Error> {
        if set.is_none() && self.pages.len() as u32 >= MAX_PAGE_TEXTURES {
            return Err(Error::Unsupported(format!("more than {MAX_PAGE_TEXTURES} atlas pages")));
        }
        let vk_format = match format {
            PageFormat::A8 => VK_FORMAT_R8_UNORM,
            PageFormat::Bgra8 => VK_FORMAT_B8G8R8A8_UNORM,
        };
        let set = match set {
            Some(set) => set,
            None => self.allocate_set(self.page_layout)?,
        };
        let image = self.gpu.create_image(size, size, vk_format, VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT)?;
        let info = VkDescriptorImageInfo { sampler: self.sampler, imageView: image.view, imageLayout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let write = VkWriteDescriptorSet {
            dstSet: set,
            descriptorCount: 1,
            descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            pImageInfo: &info,
            ..Default::default()
        };
        unsafe { (self.gpu.fns.vkUpdateDescriptorSets)(self.gpu.device, 1, &write, 0, null()) };
        Ok(PageTexture { image, format, set, ready: false })
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    fn pipeline(&mut self, format: VkFormat, kind: PipelineKind) -> Result<VkPipeline, Error> {
        // which fragment shader: see `shaders`
        let fragment = match kind {
            PipelineKind::Plain | PipelineKind::Lcd => 1,
            PipelineKind::Transforms => 2,
            PipelineKind::Effects | PipelineKind::Replace => 3,
        };
        if let Some((_, _, p)) = self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            return Ok(*p);
        }
        let _start = rf_trace::startup::span("vulkan: pipeline");
        let stage = |stage, module| VkPipelineShaderStageCreateInfo { stage, module, pName: c"main".as_ptr(), ..Default::default() };
        let stages = [stage(VK_SHADER_STAGE_VERTEX_BIT, self.shaders[0]), stage(VK_SHADER_STAGE_FRAGMENT_BIT, self.shaders[fragment])];
        // One instance is one "vertex": the fields of `Instance`, see shaders/ui.vert.
        let binding = VkVertexInputBindingDescription { binding: 0, stride: size_of::<Instance>() as u32, inputRate: VK_VERTEX_INPUT_RATE_INSTANCE };
        let attribute = |location, format, offset: usize| VkVertexInputAttributeDescription { location, binding: 0, format, offset: offset as u32 };
        let attributes = [
            attribute(0, VK_FORMAT_R32G32B32A32_SFLOAT, offset_of!(Instance, rect)),
            attribute(1, VK_FORMAT_R32G32_SFLOAT, offset_of!(Instance, radius)), // radius, border_width
            attribute(2, VK_FORMAT_B8G8R8A8_UNORM, offset_of!(Instance, color0)),
            attribute(3, VK_FORMAT_B8G8R8A8_UNORM, offset_of!(Instance, color1)),
            attribute(4, VK_FORMAT_B8G8R8A8_UNORM, offset_of!(Instance, border_color)),
            attribute(5, VK_FORMAT_R32G32_UINT, offset_of!(Instance, clip)), // clip, kind
            attribute(6, VK_FORMAT_R16G16_UINT, offset_of!(Instance, uv)),
        ];
        let vertex_input = VkPipelineVertexInputStateCreateInfo {
            vertexBindingDescriptionCount: 1,
            pVertexBindingDescriptions: &binding,
            vertexAttributeDescriptionCount: attributes.len() as u32,
            pVertexAttributeDescriptions: attributes.as_ptr(),
            ..Default::default()
        };
        let input_assembly = VkPipelineInputAssemblyStateCreateInfo { topology: VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP, ..Default::default() };
        let viewport = VkPipelineViewportStateCreateInfo { viewportCount: 1, scissorCount: 1, ..Default::default() };
        let rasterization = VkPipelineRasterizationStateCreateInfo {
            polygonMode: VK_POLYGON_MODE_FILL,
            cullMode: VK_CULL_MODE_NONE,
            frontFace: VK_FRONT_FACE_COUNTER_CLOCKWISE,
            lineWidth: 1.0,
            ..Default::default()
        };
        let multisample = VkPipelineMultisampleStateCreateInfo { rasterizationSamples: VK_SAMPLE_COUNT_1_BIT, ..Default::default() };
        let mut blend_attachment = blend_state(kind == PipelineKind::Lcd);
        // the instance writes the final pixel
        blend_attachment.blendEnable = (kind != PipelineKind::Replace) as u32;
        let blend = VkPipelineColorBlendStateCreateInfo { attachmentCount: 1, pAttachments: &blend_attachment, ..Default::default() };
        let dynamic_states = [VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR];
        let dynamic = VkPipelineDynamicStateCreateInfo { dynamicStateCount: 2, pDynamicStates: dynamic_states.as_ptr(), ..Default::default() };
        let rendering = VkPipelineRenderingCreateInfo { colorAttachmentCount: 1, pColorAttachmentFormats: &format, ..Default::default() };
        let info = VkGraphicsPipelineCreateInfo {
            pNext: &rendering as *const _ as *const c_void,
            stageCount: 2,
            pStages: stages.as_ptr(),
            pVertexInputState: &vertex_input,
            pInputAssemblyState: &input_assembly,
            pViewportState: &viewport,
            pRasterizationState: &rasterization,
            pMultisampleState: &multisample,
            pColorBlendState: &blend,
            pDynamicState: &dynamic,
            layout: self.pipeline_layout,
            ..Default::default()
        };
        let mut pipeline = VK_NULL_HANDLE;
        check("vkCreateGraphicsPipelines", unsafe {
            (self.gpu.fns.vkCreateGraphicsPipelines)(self.gpu.device, VK_NULL_HANDLE, 1, &info, null(), &mut pipeline)
        })?;
        self.pipelines.push((format, kind, pipeline));
        Ok(pipeline)
    }
}

/// Premultiplied source-over, for color and alpha. `lcd`: dual-source
/// blending, where the shader's second output says how much of the target
/// each channel loses (LCD text has one coverage per channel). For all else
/// that output is the alpha, so both states blend the same; the plain one
/// is faster on some GPUs.
fn blend_state(lcd: bool) -> VkPipelineColorBlendAttachmentState {
    let (color, alpha) = if lcd {
        (VK_BLEND_FACTOR_ONE_MINUS_SRC1_COLOR, VK_BLEND_FACTOR_ONE_MINUS_SRC1_ALPHA)
    } else {
        (VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA, VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA)
    };
    VkPipelineColorBlendAttachmentState {
        blendEnable: 1,
        srcColorBlendFactor: VK_BLEND_FACTOR_ONE,
        dstColorBlendFactor: color,
        colorBlendOp: VK_BLEND_OP_ADD,
        srcAlphaBlendFactor: VK_BLEND_FACTOR_ONE,
        dstAlphaBlendFactor: alpha,
        alphaBlendOp: VK_BLEND_OP_ADD,
        colorWriteMask: VK_COLOR_COMPONENT_RGBA,
    }
}

const _: () = assert!(size_of::<Clip>() == 112, "the clip table layout in shaders/ui.vert");

impl Drop for VulkanRenderer {
    fn drop(&mut self) {
        let gpu = self.gpu.clone();
        let (f, device) = (&gpu.fns, gpu.device);
        gpu.wait_idle();
        // destroying a null handle is allowed, so a half-made renderer is fine
        unsafe {
            for (_, _, pipeline) in &self.pipelines {
                (f.vkDestroyPipeline)(device, *pipeline, null());
            }
            for texture in self.pages.iter().chain(&self.dummies) {
                gpu.destroy_image(&texture.image);
            }
            if let Some(o) = &mut self.offscreen {
                gpu.destroy_image(&o.image);
                gpu.destroy_host_buffer(&mut o.readback);
            }
            self.targets.destroy(&gpu);
            self.layers.destroy(&gpu);
            self.timing.destroy(&gpu);
            for s in &mut self.slots {
                (f.vkDestroyFence)(device, s.fence, null());
                for buffer in [&mut s.instances, &mut s.clips, &mut s.staging] {
                    gpu.destroy_host_buffer(buffer);
                }
            }
            for module in self.shaders {
                (f.vkDestroyShaderModule)(device, module, null());
            }
            // the pools free their command buffers and descriptor sets
            (f.vkDestroyDescriptorPool)(device, self.descriptor_pool, null());
            (f.vkDestroyPipelineLayout)(device, self.pipeline_layout, null());
            (f.vkDestroyDescriptorSetLayout)(device, self.clip_layout, null());
            (f.vkDestroyDescriptorSetLayout)(device, self.page_layout, null());
            (f.vkDestroySampler)(device, self.sampler, null());
            (f.vkDestroyCommandPool)(device, self.pool, null());
        }
    }
}

impl rf_render::gpu::Renderer for VulkanRenderer {
    type Error = Error;
    type Target = SwapchainTarget;

    fn render_to_surface(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<Surface, Error> {
        VulkanRenderer::render_to_surface(self, list, fonts, width, height, scale, clear)
    }
    fn present(
        &mut self,
        target: &mut SwapchainTarget,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<(), Error> {
        VulkanRenderer::present(self, target, list, fonts, width, height, scale, clear)
    }
    fn build_stats(&self) -> BuildStats {
        self.stats.build
    }
}
