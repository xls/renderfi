//! rf-vulkan: the Vulkan backend of renderfi.
//!
//! [`VulkanRenderer`] is [`rf_render::gpu::GpuRenderer`] over
//! [`VulkanDevice`]: the frame code (the order of uploads, target fills,
//! effect layers and passes, render targets, reading pixels back) is the
//! one of every GPU backend, in `rf-render::gpu`. This crate only maps its
//! calls to Vulkan ([`rf_render::gpu::Device`]).
//!
//! Requirements: **Vulkan 1.3** (for dynamic rendering). The library is loaded
//! at run time (`libvulkan.so.1`, `vulkan-1.dll`, MoltenVK), so a program still
//! starts without it and `VulkanRenderer::new` returns an error.
//!
//! - Headless: `render_to_surface` renders offscreen and reads the pixels
//!   back (tests, golden images).
//! - Windows: [`VulkanDevice::create_wayland_target`] /
//!   [`VulkanDevice::create_xlib_target`] take raw handles from the host
//!   (this crate does not depend on rf-platform), then `present` draws and
//!   shows a frame.
//! - Render targets: named textures an image node shows, filled by a display
//!   list, by the built-in 3D pipeline or by app code with raw Vulkan
//!   handles (`targets.rs`, `mesh3d.rs`; the API is
//!   [`rf_render::gpu::RenderTargets`]).
//!
//! Set `RF_VULKAN_VALIDATION=1` to turn on `VK_LAYER_KHRONOS_validation` (when
//! it is installed) and print its messages to stderr.
//!
//! The shaders are `shaders/ui.vert` and `shaders/ui.frag`, compiled to SPIR-V
//! by `scripts/compile_shaders.sh`. The `.spv` files are checked in; `build.rs`
//! packs them for the program (`spirv.rs`).

mod drivers;
mod gpu;
mod layers;
mod loader;
mod swapchain;
mod timing;
#[rustfmt::skip] // mechanical bindings, laid out like the Vulkan headers
mod vk;

pub use gpu::Error;
pub use rf_render::Overlay;
pub use rf_render::gpu::{FrameStats, PresentHook};
pub use swapchain::SwapchainTarget;
pub use targets::{TargetPass, TargetRenderer};

use gpu::{COLOR_LAYERS, Gpu, HostBuffer, Image, check};
use rf_render::gpu::{
    Atlas, BuilderOptions, Clip, CopySource, FRAMES_IN_FLIGHT, GpuRenderer, Instance, MAX_LAYER_TEXTURES, MAX_PAGE_TEXTURES, MAX_TARGETS, PageFormat,
    PageUpload, PassTarget, PipelineKind, Step, TargetFill,
};
use rf_render::scene3d::Scene3d;
use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::null;
use std::sync::Arc;
use vk::*;

/// The renderer of this backend: the shared frame code over Vulkan.
pub type VulkanRenderer = GpuRenderer<VulkanDevice>;

/// Format of the offscreen target, of pool textures and of render targets:
/// the bytes are B G R A like `Surface` pixels.
const OFFSCREEN_FORMAT: VkFormat = VK_FORMAT_B8G8R8A8_UNORM;

mod spirv;
// after spirv, whose macro they use
mod mesh3d;
mod targets;
use spirv::packed_spirv;

static VERTEX_SPIRV: &[u8] = packed_spirv!("ui.vert");
static FRAGMENT_SPIRV: &[u8] = packed_spirv!("ui.frag");
/// The fragment shader for batches with a transform (`Batch::transformed`).
static TRANSFORM_FRAGMENT_SPIRV: &[u8] = packed_spirv!("ui.transform.frag");
/// The fragment shader for effect instances (`Batch::effect`).
static EFFECTS_FRAGMENT_SPIRV: &[u8] = packed_spirv!("ui.effects.frag");
/// The fragment shader for the steps of SVG filter graphs
/// (`PipelineKind::Filter`). Its module is made when a frame first has one.
/// (Not in the program without the feature `svg-filters` of rf-render.)
static FILTERS_FRAGMENT_SPIRV: &[u8] = if rf_render::SVG_FILTERS { packed_spirv!("ui.filters.frag") } else { &[] };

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

/// An atlas page or a pool texture of effect layers.
pub struct Texture {
    image: Image,
    /// Binds the texture to the fragment shader.
    set: VkDescriptorSet,
    /// False until the first upload or pass: the image has no layout yet.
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
    /// See `Attachment::surface`.
    surface: u64,
}

/// A number no other surface of this process has (see `Attachment::surface`).
pub(crate) fn new_surface() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Where a frame is drawn.
pub struct Attachment {
    image: VkImage,
    view: VkImageView,
    format: VkFormat,
    width: u32,
    height: u32,
    /// The layout the image is left in after drawing.
    final_layout: VkImageLayout,
    /// The index of a swapchain image (0 for other images).
    image_index: u32,
    /// Names the images this one belongs to (a swapchain, the offscreen
    /// image) when they keep their picture from frame to frame: a frame
    /// may then draw only what changed. 0: the picture is not kept (the
    /// texture of a render target is drawn in full).
    surface: u64,
}

/// The Vulkan calls of [`VulkanRenderer`] (see [`rf_render::gpu::Device`]).
pub struct VulkanDevice {
    gpu: Arc<Gpu>,
    pool: VkCommandPool,
    /// Nearest filtering: atlas pages (read texel by texel).
    sampler: VkSampler,
    /// Bilinear filtering, one level: pool textures. The effect passes read
    /// them texel by texel, and with the sampler where it gives the same
    /// sum with fewer reads (a blur).
    pool_sampler: VkSampler,
    /// Linear filtering between mip levels: render targets. Made with the
    /// first target.
    target_sampler: VkSampler,
    clip_layout: VkDescriptorSetLayout,
    page_layout: VkDescriptorSetLayout,
    pipeline_layout: VkPipelineLayout,
    descriptor_pool: VkDescriptorPool,
    /// Descriptor sets of freed textures, to use again.
    free_sets: Vec<VkDescriptorSet>,
    /// Vertex, fragment, fragment with transforms, fragment with effects.
    shaders: [VkShaderModule; 5],
    /// One pipeline per target format (dynamic rendering fixes the format)
    /// and kind of batch.
    pipelines: Vec<(VkFormat, PipelineKind, VkPipeline)>,
    slots: Vec<FrameSlot>,
    /// Bound for batches that use no page of a format: R8 then BGRA8.
    dummies: Vec<Texture>,
    offscreen: Option<Offscreen>,
    /// Made with the first scene.
    mesh3d: Option<mesh3d::Mesh3d>,
    /// The image the open pass draws into, and its layout after the pass.
    pass: (VkImage, VkImageLayout),
    /// GPU timestamps for the profiler (off unless tracing is on).
    timing: timing::Timing,
    /// A frame was recorded and not submitted (`abandon`): the layout
    /// changes of its uploads never ran, so the next upload starts every
    /// page from nothing (the renderer sends all of each page again).
    uploads_lost: bool,
}

/// The number of validation messages so far (see `gpu::validation_message_count`).
pub fn validation_message_count() -> u64 {
    gpu::validation_message_count()
}

impl VulkanDevice {
    fn with_gpu(gpu: Arc<Gpu>, options: &VulkanOptions) -> Result<VulkanDevice, Error> {
        let _start = rf_trace::startup::span("vulkan: shaders, layouts, pools");
        // Start with null handles: if a step fails, `Drop` frees what exists.
        let mut d = VulkanDevice {
            gpu,
            pool: VK_NULL_HANDLE,
            sampler: VK_NULL_HANDLE,
            pool_sampler: VK_NULL_HANDLE,
            target_sampler: VK_NULL_HANDLE,
            clip_layout: VK_NULL_HANDLE,
            page_layout: VK_NULL_HANDLE,
            pipeline_layout: VK_NULL_HANDLE,
            descriptor_pool: VK_NULL_HANDLE,
            free_sets: Vec::new(),
            shaders: [VK_NULL_HANDLE; 5],
            pipelines: Vec::new(),
            slots: Vec::new(),
            dummies: Vec::new(),
            offscreen: None,
            mesh3d: None,
            pass: (VK_NULL_HANDLE, VK_IMAGE_LAYOUT_UNDEFINED),
            timing: timing::Timing::NONE,
            uploads_lost: false,
        };
        d.init(options.calibrated_timestamps != Some(false))?;
        Ok(d)
    }

    fn init(&mut self, calibrate: bool) -> Result<(), Error> {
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
            let info = VkSamplerCreateInfo { magFilter: VK_FILTER_LINEAR, minFilter: VK_FILTER_LINEAR, ..info };
            check("vkCreateSampler", (f.vkCreateSampler)(device, &info, null(), &mut self.pool_sampler))?;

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

            // pages, the two dummies, render targets, pool textures of effect
            // layers, and a few more: a new texture is made before the one it
            // replaces is freed
            let page_sets = MAX_PAGE_TEXTURES + 2 + MAX_TARGETS + MAX_LAYER_TEXTURES + 4;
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
                spirv::module(&gpu, code, module)?;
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
        self.timing = timing::Timing::new(&gpu, FRAMES_IN_FLIGHT, calibrate);
        for format in [PageFormat::A8, PageFormat::Bgra8] {
            let dummy = self.page_texture(format, 1)?;
            self.dummies.push(dummy);
        }
        Ok(())
    }

    /// See `gpu::validation_message_count`.
    pub fn validation_message_count() -> u64 {
        gpu::validation_message_count()
    }

    fn allocate_set(&self, layout: VkDescriptorSetLayout) -> Result<VkDescriptorSet, Error> {
        let info =
            VkDescriptorSetAllocateInfo { descriptorPool: self.descriptor_pool, descriptorSetCount: 1, pSetLayouts: &layout, ..Default::default() };
        let mut set = VK_NULL_HANDLE;
        check("vkAllocateDescriptorSets", unsafe { (self.gpu.fns.vkAllocateDescriptorSets)(self.gpu.device, &info, &mut set) })?;
        Ok(set)
    }

    /// A descriptor set that shows `view` with `sampler`: one that a freed
    /// texture had, or a new one.
    fn texture_set(&mut self, view: VkImageView, sampler: VkSampler) -> Result<VkDescriptorSet, Error> {
        let set = match self.free_sets.pop() {
            Some(set) => set,
            None => self.allocate_set(self.page_layout)?,
        };
        let info = VkDescriptorImageInfo { sampler, imageView: view, imageLayout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let write = VkWriteDescriptorSet {
            dstSet: set,
            descriptorCount: 1,
            descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            pImageInfo: &info,
            ..Default::default()
        };
        unsafe { (self.gpu.fns.vkUpdateDescriptorSets)(self.gpu.device, 1, &write, 0, null()) };
        Ok(set)
    }

    /// A texture the fragment shader reads with `sampler`, with its set.
    fn texture(&mut self, image: Image, sampler: VkSampler) -> Result<Texture, Error> {
        match self.texture_set(image.view, sampler) {
            Ok(set) => Ok(Texture { image, set, ready: false }),
            Err(e) => {
                self.gpu.destroy_image(&image);
                Err(e)
            }
        }
    }

    /// A `size x size` texture for an atlas page.
    fn page_texture(&mut self, format: PageFormat, size: u32) -> Result<Texture, Error> {
        let vk_format = match format {
            PageFormat::A8 => VK_FORMAT_R8_UNORM,
            PageFormat::Bgra8 => VK_FORMAT_B8G8R8A8_UNORM,
        };
        let image = self.gpu.create_image(size, size, vk_format, VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT)?;
        self.texture(image, self.sampler)
    }

    fn cmd(&self, slot: usize) -> VkCommandBuffer {
        self.slots[slot].cmd
    }

    /// End the slot's command buffer and give it to the GPU.
    fn submit_with(&mut self, slot: usize, wait: &[VkSemaphore], signal: &[VkSemaphore]) -> Result<(), Error> {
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
        self.timing.submitted(slot, submit_ns);
        Ok(())
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    fn create_pipeline(&mut self, format: VkFormat, kind: PipelineKind) -> Result<VkPipeline, Error> {
        // which fragment shader: see `shaders`
        let fragment = match kind {
            PipelineKind::Plain | PipelineKind::Lcd => 1,
            PipelineKind::Transforms => 2,
            PipelineKind::Effects | PipelineKind::Replace => 3,
            PipelineKind::Filter => 4,
        };
        if self.shaders[fragment] == VK_NULL_HANDLE {
            // (only the shader of the filter steps: the others are made with the device)
            spirv::module(&self.gpu, FILTERS_FRAGMENT_SPIRV, &mut self.shaders[fragment])?;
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
        blend_attachment.blendEnable = !matches!(kind, PipelineKind::Replace | PipelineKind::Filter) as u32;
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

const _: () = assert!(size_of::<Clip>() == 128, "the clip table layout in shaders/ui.vert");

impl Drop for VulkanDevice {
    fn drop(&mut self) {
        let gpu = self.gpu.clone();
        let (f, device) = (&gpu.fns, gpu.device);
        gpu.wait_idle();
        // destroying a null handle is allowed, so a half-made device is fine
        unsafe {
            for (_, _, pipeline) in &self.pipelines {
                (f.vkDestroyPipeline)(device, *pipeline, null());
            }
            for texture in &self.dummies {
                gpu.destroy_image(&texture.image);
            }
            if let Some(o) = &self.offscreen {
                gpu.destroy_image(&o.image);
            }
            if let Some(mut mesh3d) = self.mesh3d.take() {
                mesh3d.destroy(&gpu);
            }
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
            (f.vkDestroySampler)(device, self.pool_sampler, null());
            (f.vkDestroySampler)(device, self.target_sampler, null());
            (f.vkDestroyCommandPool)(device, self.pool, null());
        }
    }
}

// SAFETY: the device owns its Vulkan objects and they are not tied to a
// thread; all use goes through `&mut` of the renderer.
unsafe impl rf_render::gpu::Device for VulkanDevice {
    type Error = Error;
    type Options = VulkanOptions;
    type Texture = Texture;
    type TargetTexture = targets::TargetTexture;
    type Binding = VkDescriptorSet;
    type Pipeline = VkPipeline;
    type Format = VkFormat;
    type Attachment = Attachment;
    type ReadBuffer = HostBuffer;
    type Window = SwapchainTarget;
    type TargetPass = TargetPass;
    type Scope = ();

    /// Copies into a buffer start at multiples of 4 (the texel size of BGRA8).
    const UPLOAD_ALIGN: (usize, usize) = (1, 4);

    fn new(options: &VulkanOptions) -> Result<VulkanDevice, Error> {
        let validation = options.validation.unwrap_or_else(|| rf_util::env::on("RF_VULKAN_VALIDATION"));
        let gpu = {
            let _start = rf_trace::startup::span("vulkan: load, instance, device");
            Arc::new(Gpu::new(validation, options.lcd_text.unwrap_or(true))?)
        };
        Self::with_gpu(gpu, options)
    }

    /// Shares the device, its queue and the loaded driver.
    fn share(&self, options: &VulkanOptions) -> Result<VulkanDevice, Error> {
        Self::with_gpu(self.gpu.clone(), options)
    }

    fn builder_options(options: &VulkanOptions) -> BuilderOptions {
        options.builder
    }

    fn error(message: String) -> Error {
        Error::Unsupported(message)
    }

    fn name(&self) -> &str {
        &self.gpu.device_name
    }

    fn memory(&self) -> Option<u64> {
        self.gpu.memory_size()
    }

    fn lcd(&self) -> bool {
        self.gpu.dual_source
    }

    fn validation(&self) -> bool {
        self.gpu.validation
    }

    fn texture_format(&self) -> VkFormat {
        OFFSCREEN_FORMAT
    }

    const KEEPS_PICTURES: bool = true;
    const READS_WINDOWS: bool = true;

    fn attachment_format(attachment: &Attachment) -> VkFormat {
        attachment.format
    }

    fn attachment_size(attachment: &Attachment) -> (u32, u32) {
        (attachment.width, attachment.height)
    }

    fn scope(&self) {}

    // ---- frames ----

    fn wait_slot(&mut self, slot: usize) -> Result<(), Error> {
        let (f, device, fence) = (&self.gpu.fns, self.gpu.device, self.slots[slot].fence);
        // a timed frame: the end of the wait tells when it ended at the
        // latest, and just before if it was still running (for GPU times
        // without calibrated timestamps)
        let timed = self.timing.pending(slot);
        let blocks = timed && unsafe { (f.vkWaitForFences)(device, 1, &fence, 1, 0) } == VK_TIMEOUT;
        check("vkWaitForFences", unsafe { (f.vkWaitForFences)(device, 1, &fence, 1, u64::MAX) })?;
        if timed {
            self.timing.seen_done(slot, rf_trace::now_ns(), blocks);
        }
        Ok(())
    }

    fn slot_done(&self, slot: usize) -> bool {
        unsafe { (self.gpu.fns.vkWaitForFences)(self.gpu.device, 1, &self.slots[slot].fence, 1, 0) == VK_SUCCESS }
    }

    fn wait_idle(&mut self) {
        self.gpu.wait_idle();
    }

    fn begin_commands(&mut self, slot: usize) -> Result<(), Error> {
        let (gpu, cmd) = (self.gpu.clone(), self.cmd(slot));
        let begin = VkCommandBufferBeginInfo { flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT, ..Default::default() };
        check("vkBeginCommandBuffer", unsafe { (gpu.fns.vkBeginCommandBuffer)(cmd, &begin) })?;
        self.timing.begin_frame(&gpu, slot, cmd, rf_trace::site!("gpu.frame"));
        // The dummies are never read, but a bound texture needs defined
        // contents and the right layout: clear them once.
        for dummy in self.dummies.iter_mut().filter(|d| !d.ready) {
            gpu.transition(cmd, dummy.image.image, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
            let zero = VkClearValue::default();
            unsafe { (gpu.fns.vkCmdClearColorImage)(cmd, dummy.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &zero, 1, &gpu::COLOR_RANGE) };
            gpu.transition(cmd, dummy.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
            dummy.ready = true;
        }
        Ok(())
    }

    fn submit(&mut self, slot: usize) -> Result<(), Error> {
        self.submit_with(slot, &[], &[])
    }

    fn abandon(&mut self, _slot: usize) {
        self.uploads_lost = true;
        // (their clear was in that frame too)
        self.dummies.iter_mut().for_each(|d| d.ready = false);
    }

    // ---- windows (swapchain.rs) ----

    fn acquire(&mut self, window: &mut SwapchainTarget, slot: usize, size: (u32, u32), _scale: f32, _clear: u32) -> Result<Option<Attachment>, Error> {
        window.acquire(slot, size)
    }

    fn present(&mut self, slot: usize, window: &mut SwapchainTarget, attachment: &Attachment, hook: &mut PresentHook) -> Result<(), Error> {
        let image = attachment.image_index as usize;
        self.submit_with(slot, &[window.acquired(slot)], &[window.drawn(image)])?;
        if hook.wait {
            // the frame is drawn before the window system hears of it
            rf_trace::zone!("vk.wait_before_present");
            self.gpu.wait_idle();
        }
        hook.run_before(attachment.width, attachment.height);
        window.show(attachment.image_index)
    }

    fn offscreen(&mut self, width: u32, height: u32) -> Result<Attachment, Error> {
        if self.offscreen.as_ref().is_none_or(|o| (o.width, o.height) != (width, height)) {
            self.gpu.wait_idle();
            let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
            let image = self.gpu.create_image(width, height, OFFSCREEN_FORMAT, usage)?;
            if let Some(old) = self.offscreen.replace(Offscreen { image, width, height, surface: new_surface() }) {
                self.gpu.destroy_image(&old.image);
            }
        }
        let offscreen = self.offscreen.as_ref().expect("made above");
        let image = offscreen.image;
        Ok(Attachment {
            image: image.image,
            view: image.view,
            format: OFFSCREEN_FORMAT,
            width,
            height,
            final_layout: VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
            image_index: 0,
            surface: offscreen.surface,
        })
    }

    fn retained(&self, attachment: &Attachment) -> Option<(u64, u32)> {
        // Swapchain images and the offscreen image keep what was drawn
        // into them. (Vulkan does not promise it for a swapchain image
        // that was shown, but the window systems here do keep it, and
        // other toolkits rely on it too. `RF_GPU_RETAIN=0` draws every
        // frame in full.)
        (attachment.surface != 0).then_some((attachment.surface, attachment.image_index))
    }

    fn present_damage(&mut self, window: &mut SwapchainTarget, rects: &[[u32; 4]]) {
        window.set_damage(rects);
    }

    // ---- textures ----

    fn create_page(&mut self, format: PageFormat, size: u32) -> Result<Texture, Error> {
        self.page_texture(format, size)
    }

    fn create_layer(&mut self, width: u32, height: u32) -> Result<Texture, Error> {
        let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
        let image = self.gpu.create_image(width, height, OFFSCREEN_FORMAT, usage)?;
        self.texture(image, self.pool_sampler)
    }

    fn destroy_texture(&mut self, texture: Texture) {
        self.gpu.destroy_image(&texture.image);
        self.free_sets.push(texture.set);
    }

    fn upload(&mut self, slot: usize, atlas: &Atlas, uploads: &[PageUpload], pages: &mut [Texture], total: usize, _reset: bool) -> Result<(), Error> {
        let lost = std::mem::take(&mut self.uploads_lost);
        let gpu = &self.gpu;
        let s = &mut self.slots[slot];
        gpu.grow_host_buffer(&mut s.staging, total, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, false)?;
        for upload in uploads {
            let texture = &mut pages[upload.page];
            upload.write(&atlas.pages()[upload.page], s.staging.bytes_mut());
            let copy = VkBufferImageCopy {
                bufferOffset: upload.offset as u64,
                imageSubresource: COLOR_LAYERS,
                imageOffset: VkOffset3D { x: upload.rect[0] as i32, y: upload.rect[1] as i32, z: 0 },
                imageExtent: VkExtent3D { width: upload.width(), height: upload.height(), depth: 1 },
                ..Default::default()
            };
            let old = if texture.ready && !lost { VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL } else { VK_IMAGE_LAYOUT_UNDEFINED };
            gpu.transition(s.cmd, texture.image.image, old, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
            unsafe { (gpu.fns.vkCmdCopyBufferToImage)(s.cmd, s.staging.buffer, texture.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy) };
            gpu.transition(s.cmd, texture.image.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
            texture.ready = true;
        }
        Ok(())
    }

    fn create_target(&mut self, width: u32, height: u32) -> Result<targets::TargetTexture, Error> {
        targets::TargetTexture::new(self, width, height)
    }

    fn destroy_target(&mut self, texture: targets::TargetTexture) {
        texture.destroy(&self.gpu);
        self.free_sets.push(texture.set);
    }

    fn target_attachment(&self, texture: &targets::TargetTexture, width: u32, height: u32) -> Attachment {
        texture.attachment(width, height)
    }

    fn draws_into(texture: &targets::TargetTexture, attachment: &Attachment) -> bool {
        texture.image.image == attachment.image
    }

    fn binding(texture: &Texture, _index: usize) -> VkDescriptorSet {
        texture.set
    }

    fn target_binding(texture: &targets::TargetTexture) -> VkDescriptorSet {
        texture.set
    }

    fn empty_binding(&self, index: usize) -> VkDescriptorSet {
        self.dummies[index].set
    }

    // ---- render targets (targets.rs) ----

    fn prepare_scenes(&mut self, scenes: &mut dyn Iterator<Item = (&Scene3d, u32, u32)>) -> Result<(), Error> {
        // the largest scene of this frame, for each sample class
        let mut sizes = [None::<(u32, u32)>; 2];
        for (scene, width, height) in scenes {
            let size = &mut sizes[mesh3d::sample_class(scene)];
            let (w, h) = size.unwrap_or((0, 0));
            *size = Some((w.max(width), h.max(height)));
        }
        if sizes.iter().all(Option::is_none) {
            return Ok(());
        }
        let gpu = self.gpu.clone();
        if self.mesh3d.is_none() {
            self.mesh3d = Some(mesh3d::Mesh3d::new(&gpu)?);
        }
        self.mesh3d.as_mut().expect("made above").prepare(&gpu, sizes)
    }

    fn fill_target(&mut self, slot: usize, texture: &targets::TargetTexture, width: u32, height: u32, ready: bool, fill: &mut TargetFill<TargetPass>) -> Result<(), Error> {
        targets::fill(self, slot, texture, width, height, ready, fill)
    }

    fn make_mipmaps(&mut self, slot: usize, texture: &targets::TargetTexture, _width: u32, _height: u32) -> Result<(), Error> {
        texture.make_mipmaps(&self.gpu, self.slots[slot].cmd);
        Ok(())
    }

    // ---- reading pixels back ----

    fn create_read_buffer(&mut self, bytes: usize) -> Result<HostBuffer, Error> {
        self.gpu.create_host_buffer(bytes, VK_BUFFER_USAGE_TRANSFER_DST_BIT, true)
    }

    fn read_buffer_size(buffer: &HostBuffer) -> usize {
        buffer.size
    }

    fn destroy_read_buffer(&mut self, mut buffer: HostBuffer) {
        self.gpu.destroy_host_buffer(&mut buffer);
    }

    fn copy_to_buffer(&mut self, slot: usize, from: CopySource<Self>, rect: [u32; 4], buffer: &mut HostBuffer, _pitch: usize) {
        let (gpu, cmd) = (&self.gpu, self.slots[slot].cmd);
        let copy_layout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        // the image and the layout it is in
        let (image, layout) = match from {
            CopySource::Frame(attachment) => (attachment.image, attachment.final_layout),
            CopySource::Target(texture) => (texture.image.image, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL),
            // (a pool texture rests in the layout for reading)
            CopySource::Layer(texture) => (texture.image.image, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL),
        };
        let copy = VkBufferImageCopy {
            imageSubresource: COLOR_LAYERS,
            imageOffset: VkOffset3D { x: rect[0] as i32, y: rect[1] as i32, z: 0 },
            imageExtent: VkExtent3D { width: rect[2], height: rect[3], depth: 1 },
            ..Default::default()
        };
        // the first mip level is what was drawn
        let level = gpu::level_range(0, 1);
        if layout != copy_layout {
            gpu.transition_range(cmd, image, level, layout, copy_layout);
        }
        unsafe { (gpu.fns.vkCmdCopyImageToBuffer)(cmd, image, copy_layout, buffer.buffer, 1, &copy) };
        if layout != copy_layout {
            gpu.transition_range(cmd, image, level, copy_layout, layout);
        }
    }

    fn read_buffer<'a>(&'a mut self, buffer: &'a mut HostBuffer, len: usize) -> &'a [u8] {
        &buffer.bytes()[..len]
    }

    // ---- passes ----

    fn pipeline(&mut self, format: VkFormat, kind: PipelineKind) -> Result<VkPipeline, Error> {
        match self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            Some((_, _, p)) => Ok(*p),
            None => self.create_pipeline(format, kind),
        }
    }

    fn write_frame(&mut self, slot: usize, instances: &[u8], clips: &[u8], steps: &[Step]) -> Result<(), Error> {
        self.write_frame_part(slot, instances, clips, [(0, instances.len()), (0, clips.len())], steps).map(drop)
    }

    fn write_frame_part(&mut self, slot: usize, instances: &[u8], clips: &[u8], changed: [(usize, usize); 2], _steps: &[Step]) -> Result<usize, Error> {
        let gpu = &self.gpu;
        let s = &mut self.slots[slot];
        // (a buffer that had to grow is new: all of it is written)
        let new_instances = gpu.grow_host_buffer(&mut s.instances, instances.len().max(1), VK_BUFFER_USAGE_VERTEX_BUFFER_BIT, false)?;
        let new_clips = gpu.grow_host_buffer(&mut s.clips, clips.len(), VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, false)?;
        if new_clips {
            let info = VkDescriptorBufferInfo { buffer: s.clips.buffer, offset: 0, range: s.clips.size as u64 };
            let write = VkWriteDescriptorSet {
                dstSet: s.clip_set,
                descriptorCount: 1,
                descriptorType: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                pBufferInfo: &info,
                ..Default::default()
            };
            unsafe { (gpu.fns.vkUpdateDescriptorSets)(gpu.device, 1, &write, 0, null()) };
        }
        let mut written = 0;
        for (buffer, bytes, new, (from, to)) in [(&mut s.instances, instances, new_instances, changed[0]), (&mut s.clips, clips, new_clips, changed[1])] {
            let (from, to) = if new { (0, bytes.len()) } else { (from.min(bytes.len()), to.min(bytes.len())) };
            if from < to {
                buffer.write(from, &bytes[from..to]);
                written += to - from;
            }
        }
        Ok(written)
    }

    fn begin_part(&mut self, slot: usize, rect: [u32; 4], clear: [f32; 4]) {
        let area = VkRect2D {
            offset: VkOffset2D { x: rect[0] as i32, y: rect[1] as i32 },
            extent: VkExtent2D { width: rect[2].saturating_sub(rect[0]), height: rect[3].saturating_sub(rect[1]) },
        };
        let attachment = VkClearAttachment { aspectMask: VK_IMAGE_ASPECT_COLOR_BIT, colorAttachment: 0, clearValue: VkClearValue { color: clear } };
        let rects = VkClearRect { rect: area, baseArrayLayer: 0, layerCount: 1 };
        let (f, cmd) = (&self.gpu.fns, self.cmd(slot));
        unsafe {
            (f.vkCmdSetScissor)(cmd, 0, 1, &area);
            if area.extent.width > 0 && area.extent.height > 0 {
                (f.vkCmdClearAttachments)(cmd, 1, &attachment, 1, &rects);
            }
        }
    }

    fn begin_pass(&mut self, slot: usize, _step: usize, to: PassTarget<Self>, clear: Option<[f32; 4]>, size: [u32; 2]) -> Result<bool, Error> {
        // the image, its view, the layouts before and after
        let (image, view, before, after) = match to {
            // (a frame that keeps the picture finds the image as the last frame left it)
            PassTarget::Frame(target) => (target.image, target.view, if clear.is_none() { target.final_layout } else { VK_IMAGE_LAYOUT_UNDEFINED }, target.final_layout),
            PassTarget::Pool(texture) => {
                let before = if texture.ready { VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL } else { VK_IMAGE_LAYOUT_UNDEFINED };
                texture.ready = true;
                (texture.image.image, texture.image.view, before, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL)
            }
        };
        self.pass = (image, after);
        let (gpu, s) = (&self.gpu, &self.slots[slot]);
        let f = &gpu.fns;
        let area = VkRect2D { offset: VkOffset2D::default(), extent: VkExtent2D { width: size[0], height: size[1] } };
        let attachment = VkRenderingAttachmentInfo {
            imageView: view,
            imageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
            loadOp: if clear.is_none() { VK_ATTACHMENT_LOAD_OP_LOAD } else { VK_ATTACHMENT_LOAD_OP_CLEAR },
            storeOp: VK_ATTACHMENT_STORE_OP_STORE,
            clearValue: VkClearValue { color: clear.unwrap_or_default() },
            ..Default::default()
        };
        let rendering = VkRenderingInfo { renderArea: area, layerCount: 1, colorAttachmentCount: 1, pColorAttachments: &attachment, ..Default::default() };
        let viewport = VkViewport { x: 0.0, y: 0.0, width: size[0] as f32, height: size[1] as f32, minDepth: 0.0, maxDepth: 1.0 };
        let size = [size[0] as f32, size[1] as f32];
        unsafe {
            gpu.transition(s.cmd, image, before, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
            (f.vkCmdBeginRendering)(s.cmd, &rendering);
            (f.vkCmdSetViewport)(s.cmd, 0, 1, &viewport);
            (f.vkCmdSetScissor)(s.cmd, 0, 1, &area);
            (f.vkCmdPushConstants)(s.cmd, self.pipeline_layout, VK_SHADER_STAGE_VERTEX_BIT, 0, 8, size.as_ptr() as *const c_void);
            (f.vkCmdBindVertexBuffers)(s.cmd, 0, 1, &s.instances.buffer, &0);
            // set 0: clips (sets 1 and 2, the pages, are bound by `bind`)
            (f.vkCmdBindDescriptorSets)(s.cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, self.pipeline_layout, 0, 1, &s.clip_set, 0, null());
        }
        Ok(true)
    }

    fn set_pipeline(&mut self, slot: usize, pipeline: VkPipeline) {
        unsafe { (self.gpu.fns.vkCmdBindPipeline)(self.cmd(slot), VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline) };
    }

    fn bind(&mut self, slot: usize, index: usize, set: VkDescriptorSet) {
        // set 1: mask page, set 2: color page
        unsafe { (self.gpu.fns.vkCmdBindDescriptorSets)(self.cmd(slot), VK_PIPELINE_BIND_POINT_GRAPHICS, self.pipeline_layout, 1 + index as u32, 1, &set, 0, null()) };
    }

    fn draw(&mut self, slot: usize, first: u32, count: u32) {
        unsafe { (self.gpu.fns.vkCmdDraw)(self.cmd(slot), 4, count, 0, first) };
    }

    fn end_pass(&mut self, slot: usize) {
        let cmd = self.cmd(slot);
        unsafe { (self.gpu.fns.vkCmdEndRendering)(cmd) };
        self.gpu.transition(cmd, self.pass.0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, self.pass.1);
    }

    fn copy(&mut self, slot: usize, from: &Texture, to: &mut Texture, rect: [u32; 4], at: [u32; 2]) {
        layers::copy(&self.gpu, self.slots[slot].cmd, from, to, rect, at);
    }

    // ---- the profiler ----

    fn zone_begin(&mut self, slot: usize, site: &'static rf_trace::Site) {
        self.timing.begin(&self.gpu, slot, self.slots[slot].cmd, site);
    }

    fn zone_begin_tool(&mut self, slot: usize, site: &'static rf_trace::Site) {
        self.timing.begin_tool(&self.gpu, slot, self.slots[slot].cmd, site);
    }

    fn zone_end(&mut self, slot: usize) {
        self.timing.end(&self.gpu, slot, self.slots[slot].cmd);
    }

    fn collect_timing(&mut self) {
        self.timing.collect(&self.gpu);
    }

    fn gpu_timing(&self) -> Option<bool> {
        self.timing.calibrated()
    }

    fn set_tool_timing(&mut self, on: bool) {
        self.timing.set_tool(on);
    }
}
