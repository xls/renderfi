//! The built-in 3D pipeline: draws a [`Scene3d`] into a render target with
//! 4x MSAA and a depth buffer, in every draw style (`rf_render::scene3d::DrawStyle`):
//! shaded triangles, lines, points, outlines.
//!
//! It gives the same picture as the CPU path (`rf_render::soft3d`), so an app
//! writes its scene once. It works like a custom target renderer: all it
//! gets is a [`TargetPass`].
//!
//! - One multisampled color image and one depth image are shared by all
//!   targets. They are as large as the largest target and are resolved into
//!   the target's texture at the end of the pass.
//! - A scene with `samples: 1` (exact colors, for picking) is drawn straight
//!   into the target's texture, with a pipeline and a depth image of its
//!   own for one sample. Both are made when such a scene is first drawn.
//! - A mesh is uploaded once and found again by its `Arc` pointer. It is
//!   freed some frames after the app dropped it. Lines and points are
//!   uploaded as quads (`rf_render::mesh3d`), so they are triangles too.
//! - One pipeline draws everything. Culling, the depth test and depth
//!   writes are dynamic states (core in Vulkan 1.3).
//! - Per draw call only push constants change: no per-frame buffers.
//! - A draw with a base color texture (`Draw3d::texture`) uses a second
//!   fragment shader and pipeline, and binds the texture as set 0. A
//!   texture is uploaded once and found again by its `Arc` pointer, like a
//!   mesh. All of this is made when a scene first has a texture: a draw
//!   without one uses the same pipeline as before and binds nothing.
//!
//! The shaders are `shaders/mesh3d.vert` and `shaders/mesh3d.frag` (also
//! compiled with `TEXTURED`).

use crate::gpu::{COLOR_LAYERS, Error, Gpu, HostBuffer, Image, check};
use crate::targets::{TARGET_FORMAT, TargetPass};
use crate::vk::*;
use rf_render::gpu::{FRAMES_IN_FLIGHT, MESH_VERTEX_SIZE, MeshCache, MeshPush, TextureCache, as_bytes, premultiplied_rgba};
use rf_render::scene3d::{Cull, Scene3d, Texture3d};
use std::ffi::c_void;
use std::ptr::null;

static VERTEX_SPIRV: &[u8] = include_spirv!("../../../shaders/mesh3d.vert.spv");
static FRAGMENT_SPIRV: &[u8] = include_spirv!("../../../shaders/mesh3d.frag.spv");
/// For draws with a base color texture.
static TEXTURED_FRAGMENT_SPIRV: &[u8] = include_spirv!("../../../shaders/mesh3d.textured.frag.spv");

/// Samples per pixel of the two kinds of scene: smooth, and exact
/// (`Scene3d::samples` is 1). `Mesh3d::pipelines` and `images` have one
/// entry for each, in this order.
const SAMPLES: [VkFlags; 2] = [VK_SAMPLE_COUNT_4_BIT, VK_SAMPLE_COUNT_1_BIT];

/// Which entry of [`SAMPLES`] a scene uses.
pub fn sample_class(scene: &Scene3d) -> usize {
    (scene.samples == 1) as usize
}

/// The images shared by all targets with one sample count, `size` pixels.
#[derive(Default)]
struct Images {
    /// The multisampled color image. None for one sample: such a scene is
    /// drawn straight into the target.
    color: Option<Image>,
    depth: Option<Image>,
    size: (u32, u32),
    /// The images are new: they have no layout yet.
    fresh: bool,
}

/// A base color texture on the GPU.
struct Texture {
    /// None only while the texture is being made.
    image: Option<Image>,
    /// Binds the texture to the textured fragment shader (set 0). It comes
    /// from a pool of its own, which is freed with the texture.
    pool: VkDescriptorPool,
    set: VkDescriptorSet,
    /// The texels on their way to the image. Freed when the frame that
    /// copied them is done.
    staging: HostBuffer,
    /// The frame (of the texture cache) that copied the texels.
    uploaded: Option<u64>,
}

/// What draws with a texture need. Made with the first such draw.
struct Textured {
    fragment_shader: VkShaderModule,
    /// One combined image sampler for the fragment shader.
    set_layout: VkDescriptorSetLayout,
    /// The push constants and set 0.
    layout: VkPipelineLayout,
    /// Smooth between texels, repeat outside 0..1.
    sampler: VkSampler,
    /// By sample class, made when first needed.
    pipelines: [VkPipeline; 2],
}

pub struct Mesh3d {
    shaders: [VkShaderModule; 2],
    layout: VkPipelineLayout,
    /// By sample class. The one for exact scenes is made when first needed.
    pipelines: [VkPipeline; 2],
    depth_format: VkFormat,
    images: [Images; 2],
    meshes: MeshCache<HostBuffer>,
    textured: Option<Textured>,
    textures: TextureCache<Texture>,
}

impl Mesh3d {
    pub fn new(gpu: &Gpu) -> Result<Mesh3d, Error> {
        // one of these two is always there
        let depth_format = [VK_FORMAT_D32_SFLOAT, VK_FORMAT_X8_D24_UNORM_PACK32].into_iter().find(|f| gpu.is_depth_format(*f)).unwrap_or(VK_FORMAT_D16_UNORM);
        // Start with null handles: if a step fails, `destroy` frees what exists.
        let mut m = Mesh3d {
            shaders: [VK_NULL_HANDLE; 2],
            layout: VK_NULL_HANDLE,
            pipelines: [VK_NULL_HANDLE; 2],
            depth_format,
            images: Default::default(),
            meshes: MeshCache::default(),
            textured: None,
            textures: TextureCache::default(),
        };
        match m.init(gpu) {
            Ok(()) => Ok(m),
            Err(e) => {
                m.destroy(gpu);
                Err(e)
            }
        }
    }

    fn init(&mut self, gpu: &Gpu) -> Result<(), Error> {
        let (f, device) = (&gpu.fns, gpu.device);
        unsafe {
            for (module, code) in self.shaders.iter_mut().zip([VERTEX_SPIRV, FRAGMENT_SPIRV]) {
                let info = VkShaderModuleCreateInfo { codeSize: code.len(), pCode: code.as_ptr() as *const u32, ..Default::default() };
                check("vkCreateShaderModule", (f.vkCreateShaderModule)(device, &info, null(), module))?;
            }
            let push = VkPushConstantRange { stageFlags: VK_SHADER_STAGE_VERTEX_BIT, offset: 0, size: size_of::<MeshPush>() as u32 };
            let info = VkPipelineLayoutCreateInfo { pushConstantRangeCount: 1, pPushConstantRanges: &push, ..Default::default() };
            check("vkCreatePipelineLayout", (f.vkCreatePipelineLayout)(device, &info, null(), &mut self.layout))?;
        }
        self.pipelines[0] = self.create_pipeline(gpu, SAMPLES[0], self.shaders[1], self.layout)?;
        Ok(())
    }

    /// The pipeline of draws with a texture for scenes of sample class
    /// `class`. The first call makes what all such draws share.
    fn textured_pipeline(&mut self, gpu: &Gpu, class: usize) -> Result<VkPipeline, Error> {
        let (f, device) = (&gpu.fns, gpu.device);
        if self.textured.is_none() {
            // Null handles first: if a step fails, `destroy` frees what exists.
            let t = self.textured.insert(Textured {
                fragment_shader: VK_NULL_HANDLE,
                set_layout: VK_NULL_HANDLE,
                layout: VK_NULL_HANDLE,
                sampler: VK_NULL_HANDLE,
                pipelines: [VK_NULL_HANDLE; 2],
            });
            unsafe {
                let code = TEXTURED_FRAGMENT_SPIRV;
                let info = VkShaderModuleCreateInfo { codeSize: code.len(), pCode: code.as_ptr() as *const u32, ..Default::default() };
                check("vkCreateShaderModule", (f.vkCreateShaderModule)(device, &info, null(), &mut t.fragment_shader))?;
                let binding = VkDescriptorSetLayoutBinding {
                    binding: 0,
                    descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
                    descriptorCount: 1,
                    stageFlags: VK_SHADER_STAGE_FRAGMENT_BIT,
                    ..Default::default()
                };
                let info = VkDescriptorSetLayoutCreateInfo { bindingCount: 1, pBindings: &binding, ..Default::default() };
                check("vkCreateDescriptorSetLayout", (f.vkCreateDescriptorSetLayout)(device, &info, null(), &mut t.set_layout))?;
                let push = VkPushConstantRange { stageFlags: VK_SHADER_STAGE_VERTEX_BIT, offset: 0, size: size_of::<MeshPush>() as u32 };
                let info = VkPipelineLayoutCreateInfo {
                    setLayoutCount: 1,
                    pSetLayouts: &t.set_layout,
                    pushConstantRangeCount: 1,
                    pPushConstantRanges: &push,
                    ..Default::default()
                };
                check("vkCreatePipelineLayout", (f.vkCreatePipelineLayout)(device, &info, null(), &mut t.layout))?;
                // no mipmaps: the first level, smoothed
                let info = VkSamplerCreateInfo {
                    magFilter: VK_FILTER_LINEAR,
                    minFilter: VK_FILTER_LINEAR,
                    mipmapMode: VK_SAMPLER_MIPMAP_MODE_NEAREST,
                    addressModeU: VK_SAMPLER_ADDRESS_MODE_REPEAT,
                    addressModeV: VK_SAMPLER_ADDRESS_MODE_REPEAT,
                    addressModeW: VK_SAMPLER_ADDRESS_MODE_REPEAT,
                    ..Default::default()
                };
                check("vkCreateSampler", (f.vkCreateSampler)(device, &info, null(), &mut t.sampler))?;
            }
        }
        let t = self.textured.as_ref().expect("made above");
        if t.pipelines[class] != VK_NULL_HANDLE {
            return Ok(t.pipelines[class]);
        }
        let pipeline = self.create_pipeline(gpu, SAMPLES[class], t.fragment_shader, t.layout)?;
        self.textured.as_mut().expect("made above").pipelines[class] = pipeline;
        Ok(pipeline)
    }

    /// Make the image of `texture` and the set that binds it. The texels
    /// wait in a staging buffer for the frame's commands to copy them.
    fn create_texture(gpu: &Gpu, textured: &Textured, texture: &Texture3d) -> Result<Texture, Error> {
        let (f, device) = (&gpu.fns, gpu.device);
        // B G R A bytes with premultiplied alpha, like every color texture of the UI
        let texels = texture.premultiplied();
        let mut staging = gpu.create_host_buffer(texels.len() * 4, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, false)?;
        staging.write(0, as_bytes(&texels));
        let mut made = Texture { image: None, pool: VK_NULL_HANDLE, set: VK_NULL_HANDLE, staging, uploaded: None };
        let result = (|| {
            let image = gpu.create_image(texture.width, texture.height, TARGET_FORMAT, VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT)?;
            made.image = Some(image);
            let size = VkDescriptorPoolSize { r#type: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, descriptorCount: 1 };
            let info = VkDescriptorPoolCreateInfo { maxSets: 1, poolSizeCount: 1, pPoolSizes: &size, ..Default::default() };
            check("vkCreateDescriptorPool", unsafe { (f.vkCreateDescriptorPool)(device, &info, null(), &mut made.pool) })?;
            let info = VkDescriptorSetAllocateInfo { descriptorPool: made.pool, descriptorSetCount: 1, pSetLayouts: &textured.set_layout, ..Default::default() };
            check("vkAllocateDescriptorSets", unsafe { (f.vkAllocateDescriptorSets)(device, &info, &mut made.set) })?;
            let info = VkDescriptorImageInfo { sampler: textured.sampler, imageView: image.view, imageLayout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
            let write = VkWriteDescriptorSet {
                dstSet: made.set,
                descriptorCount: 1,
                descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
                pImageInfo: &info,
                ..Default::default()
            };
            unsafe { (f.vkUpdateDescriptorSets)(device, 1, &write, 0, null()) };
            Ok(())
        })();
        match result {
            Ok(()) => Ok(made),
            Err(e) => {
                Self::destroy_texture(gpu, &mut made);
                Err(e)
            }
        }
    }

    /// Free a texture. No frame may still use it.
    fn destroy_texture(gpu: &Gpu, texture: &mut Texture) {
        gpu.destroy_host_buffer(&mut texture.staging);
        // destroying a null handle is allowed; the set goes with its pool
        unsafe { (gpu.fns.vkDestroyDescriptorPool)(gpu.device, texture.pool, null()) };
        if let Some(image) = texture.image.take() {
            gpu.destroy_image(&image);
        }
    }

    /// Before the pass of a scene begins: make the pipeline and the
    /// textures of its draws with a texture, and record the copies of new
    /// texels into their images. (A copy cannot be recorded inside a pass.)
    fn prepare_textures(&mut self, gpu: &Gpu, cmd: VkCommandBuffer, scene: &Scene3d) -> Result<(), Error> {
        for texture in scene.draws.iter().filter(|d| d.index_count() > 0).filter_map(|d| d.base_texture()) {
            self.textured_pipeline(gpu, sample_class(scene))?;
            let textured = self.textured.as_ref().expect("made with the pipeline");
            let index = self.textures.get(texture, (), || Self::create_texture(gpu, textured, texture))?;
            let frame = self.textures.frame();
            let Some(t) = self.textures.values_mut().nth(index).filter(|t| t.uploaded.is_none()) else { continue };
            let Some(image) = t.image.map(|image| image.image) else { continue };
            let copy = VkBufferImageCopy {
                imageSubresource: COLOR_LAYERS,
                imageExtent: VkExtent3D { width: texture.width, height: texture.height, depth: 1 },
                ..Default::default()
            };
            gpu.transition(cmd, image, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
            unsafe { (gpu.fns.vkCmdCopyBufferToImage)(cmd, t.staging.buffer, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy) };
            gpu.transition(cmd, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
            t.uploaded = Some(frame);
        }
        Ok(())
    }

    /// A pipeline for images with `samples` samples per pixel.
    fn create_pipeline(&self, gpu: &Gpu, samples: VkFlags, fragment_shader: VkShaderModule, layout: VkPipelineLayout) -> Result<VkPipeline, Error> {
        let stage = |stage, module| VkPipelineShaderStageCreateInfo { stage, module, pName: c"main".as_ptr(), ..Default::default() };
        let stages = [stage(VK_SHADER_STAGE_VERTEX_BIT, self.shaders[0]), stage(VK_SHADER_STAGE_FRAGMENT_BIT, fragment_shader)];
        let binding = VkVertexInputBindingDescription { binding: 0, stride: MESH_VERTEX_SIZE as u32, inputRate: VK_VERTEX_INPUT_RATE_VERTEX };
        let attribute = |location, format, offset| VkVertexInputAttributeDescription { location, binding: 0, format, offset };
        // rf_render::mesh3d::MeshVertex: position, normal, uv, color
        let attributes = [
            attribute(0, VK_FORMAT_R32G32B32_SFLOAT, 0),
            attribute(1, VK_FORMAT_R32G32B32_SFLOAT, 12),
            attribute(2, VK_FORMAT_R32G32_SFLOAT, 24),
            attribute(3, VK_FORMAT_R8G8B8A8_UNORM, 32),
        ];
        let vertex_input = VkPipelineVertexInputStateCreateInfo {
            vertexBindingDescriptionCount: 1,
            pVertexBindingDescriptions: &binding,
            vertexAttributeDescriptionCount: attributes.len() as u32,
            pVertexAttributeDescriptions: attributes.as_ptr(),
            ..Default::default()
        };
        let input_assembly = VkPipelineInputAssemblyStateCreateInfo { topology: VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, ..Default::default() };
        let viewport = VkPipelineViewportStateCreateInfo { viewportCount: 1, scissorCount: 1, ..Default::default() };
        // Front faces are counter-clockwise with y up. The vertex shader flips
        // y so the picture is upright; on the screen they stay counter-clockwise.
        let rasterization = VkPipelineRasterizationStateCreateInfo {
            polygonMode: VK_POLYGON_MODE_FILL,
            frontFace: VK_FRONT_FACE_COUNTER_CLOCKWISE,
            lineWidth: 1.0,
            ..Default::default()
        };
        let multisample = VkPipelineMultisampleStateCreateInfo { rasterizationSamples: samples, ..Default::default() };
        // The depth test stays on: a draw without it compares with "always",
        // so it can still write depth. Both are dynamic states.
        let depth_stencil = VkPipelineDepthStencilStateCreateInfo {
            depthTestEnable: 1,
            depthWriteEnable: 1,
            depthCompareOp: VK_COMPARE_OP_LESS_OR_EQUAL,
            ..Default::default()
        };
        // premultiplied source-over, like the UI
        let blend_attachment = VkPipelineColorBlendAttachmentState {
            blendEnable: 1,
            srcColorBlendFactor: VK_BLEND_FACTOR_ONE,
            dstColorBlendFactor: VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
            colorBlendOp: VK_BLEND_OP_ADD,
            srcAlphaBlendFactor: VK_BLEND_FACTOR_ONE,
            dstAlphaBlendFactor: VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
            alphaBlendOp: VK_BLEND_OP_ADD,
            colorWriteMask: VK_COLOR_COMPONENT_RGBA,
        };
        let blend = VkPipelineColorBlendStateCreateInfo { attachmentCount: 1, pAttachments: &blend_attachment, ..Default::default() };
        // what a draw style changes (rf_render::mesh3d::MeshState)
        let dynamic_states =
            [VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR, VK_DYNAMIC_STATE_CULL_MODE, VK_DYNAMIC_STATE_DEPTH_WRITE_ENABLE, VK_DYNAMIC_STATE_DEPTH_COMPARE_OP];
        let dynamic = VkPipelineDynamicStateCreateInfo {
            dynamicStateCount: dynamic_states.len() as u32,
            pDynamicStates: dynamic_states.as_ptr(),
            ..Default::default()
        };
        let rendering = VkPipelineRenderingCreateInfo {
            colorAttachmentCount: 1,
            pColorAttachmentFormats: &TARGET_FORMAT,
            depthAttachmentFormat: self.depth_format,
            ..Default::default()
        };
        let info = VkGraphicsPipelineCreateInfo {
            pNext: &rendering as *const _ as *const c_void,
            stageCount: 2,
            pStages: stages.as_ptr(),
            pVertexInputState: &vertex_input,
            pInputAssemblyState: &input_assembly,
            pViewportState: &viewport,
            pRasterizationState: &rasterization,
            pMultisampleState: &multisample,
            pDepthStencilState: &depth_stencil as *const _ as *const c_void,
            pColorBlendState: &blend,
            pDynamicState: &dynamic,
            layout,
            ..Default::default()
        };
        let mut pipeline = VK_NULL_HANDLE;
        check("vkCreateGraphicsPipelines", unsafe { (gpu.fns.vkCreateGraphicsPipelines)(gpu.device, VK_NULL_HANDLE, 1, &info, null(), &mut pipeline) })?;
        Ok(pipeline)
    }

    /// Call once per frame that draws scenes, before its command buffer is
    /// begun. `sizes` has, for each sample class, the size of the largest
    /// target such a scene is drawn into in this frame: the shared images
    /// become at least that large. Also frees meshes the app dropped.
    pub fn prepare(&mut self, gpu: &Gpu, sizes: [Option<(u32, u32)>; 2]) -> Result<(), Error> {
        self.meshes.begin_frame(FRAMES_IN_FLIGHT, |buffer| gpu.destroy_host_buffer(buffer));
        self.textures.begin_frame(FRAMES_IN_FLIGHT, |texture| Self::destroy_texture(gpu, texture));
        // the frames that copied these texels are done
        let frame = self.textures.frame();
        for texture in self.textures.values_mut().filter(|t| t.uploaded.is_some_and(|at| frame - at > FRAMES_IN_FLIGHT as u64 + 1)) {
            gpu.destroy_host_buffer(&mut texture.staging);
        }
        for (class, size) in sizes.into_iter().enumerate() {
            let Some((width, height)) = size else { continue };
            if self.pipelines[class] == VK_NULL_HANDLE {
                self.pipelines[class] = self.create_pipeline(gpu, SAMPLES[class], self.shaders[1], self.layout)?;
            }
            let old = self.images[class].size;
            if width <= old.0 && height <= old.1 {
                continue;
            }
            let size = (width.max(old.0), height.max(old.1));
            gpu.wait_idle(); // no frame may still use the old images
            Self::destroy_images(gpu, &mut self.images[class]);
            let color_usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT;
            let depth_usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT;
            let images = &mut self.images[class];
            if SAMPLES[class] != VK_SAMPLE_COUNT_1_BIT {
                images.color = Some(gpu.create_attachment(size.0, size.1, TARGET_FORMAT, color_usage, SAMPLES[class], VK_IMAGE_ASPECT_COLOR_BIT)?);
            }
            images.depth = Some(gpu.create_attachment(size.0, size.1, self.depth_format, depth_usage, SAMPLES[class], VK_IMAGE_ASPECT_DEPTH_BIT)?);
            (images.size, images.fresh) = (size, true);
        }
        Ok(())
    }

    /// Record the pass that draws `scene` into the target of `pass`.
    /// `prepare` must have been called for this frame with the target's size.
    pub fn draw(&mut self, gpu: &Gpu, pass: &TargetPass, scene: &Scene3d) -> Result<(), Error> {
        let f = &gpu.fns;
        let cmd = pass.command_buffer;
        let class = sample_class(scene);
        self.prepare_textures(gpu, cmd, scene)?;
        let images = &mut self.images[class];
        let Some(depth) = images.depth else { return Ok(()) };
        assert!(pass.width <= images.size.0 && pass.height <= images.size.1, "Mesh3d::prepare was not called for this size");
        if images.fresh {
            // The images keep these layouts: every pass clears them.
            if let Some(color) = images.color {
                gpu.transition(cmd, color.image, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
            }
            gpu.transition_aspect(cmd, depth.image, VK_IMAGE_ASPECT_DEPTH_BIT, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_OPTIMAL);
            images.fresh = false;
        }

        let area = VkRect2D { offset: VkOffset2D::default(), extent: VkExtent2D { width: pass.width, height: pass.height } };
        let color_attachment = match images.color {
            // The samples are averaged into the target's texture at the end
            // of the pass; the multisampled images themselves are not kept.
            Some(color) => VkRenderingAttachmentInfo {
                imageView: color.view,
                imageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                resolveMode: VK_RESOLVE_MODE_AVERAGE_BIT,
                resolveImageView: pass.view,
                resolveImageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                loadOp: VK_ATTACHMENT_LOAD_OP_CLEAR,
                storeOp: VK_ATTACHMENT_STORE_OP_DONT_CARE,
                clearValue: VkClearValue { color: premultiplied_rgba(scene.clear) },
                ..Default::default()
            },
            // one sample: straight into the target's texture
            None => VkRenderingAttachmentInfo {
                imageView: pass.view,
                imageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                loadOp: VK_ATTACHMENT_LOAD_OP_CLEAR,
                storeOp: VK_ATTACHMENT_STORE_OP_STORE,
                clearValue: VkClearValue { color: premultiplied_rgba(scene.clear) },
                ..Default::default()
            },
        };
        let depth_attachment = VkRenderingAttachmentInfo {
            imageView: depth.view,
            imageLayout: VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_OPTIMAL,
            loadOp: VK_ATTACHMENT_LOAD_OP_CLEAR,
            storeOp: VK_ATTACHMENT_STORE_OP_DONT_CARE,
            clearValue: VkClearValue { color: [1.0, 0.0, 0.0, 0.0] }, // depth 1 = far
            ..Default::default()
        };
        let rendering = VkRenderingInfo {
            renderArea: area,
            layerCount: 1,
            colorAttachmentCount: 1,
            pColorAttachments: &color_attachment,
            pDepthAttachment: &depth_attachment,
            ..Default::default()
        };
        let viewport = VkViewport { x: 0.0, y: 0.0, width: pass.width as f32, height: pass.height as f32, minDepth: 0.0, maxDepth: 1.0 };
        unsafe {
            (f.vkCmdBeginRendering)(cmd, &rendering);
            (f.vkCmdSetViewport)(cmd, 0, 1, &viewport);
            (f.vkCmdSetScissor)(cmd, 0, 1, &area);
        }
        // what is bound now: the mesh, the states, and the texture's set (null: the plain pipeline)
        let (mut bound, mut state, mut bound_set) = (usize::MAX, None, None);
        for d in scene.draws.iter().filter(|d| d.index_count() > 0) {
            // The plain pipeline, or the one with a texture and the
            // texture's set (`prepare_textures` made them).
            let (pipeline, layout, set) = match (d.base_texture(), &self.textured) {
                (Some(texture), Some(textured)) => match self.textures.get(texture, (), || Err(())) {
                    Ok(index) => (textured.pipelines[class], textured.layout, self.textures.value(index).set),
                    Err(()) => (self.pipelines[class], self.layout, VK_NULL_HANDLE),
                },
                _ => (self.pipelines[class], self.layout, VK_NULL_HANDLE),
            };
            if bound_set != Some(set) {
                unsafe {
                    if bound_set.is_none_or(|old| (old == VK_NULL_HANDLE) != (set == VK_NULL_HANDLE)) {
                        (f.vkCmdBindPipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
                    }
                    if set != VK_NULL_HANDLE {
                        (f.vkCmdBindDescriptorSets)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, layout, 0, 1, &set, 0, null());
                    }
                }
                bound_set = Some(set);
            }
            // the vertices, then the indices, in one buffer
            let uploaded = self.meshes.get(&d.mesh, d.style.primitive.kind(), |vertices, indices| {
                let usage = VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT;
                let mut buffer = gpu.create_host_buffer((vertices.len() + indices.len()).max(4), usage, false)?;
                buffer.write(0, vertices);
                buffer.write(vertices.len(), indices);
                Ok(buffer)
            });
            let index = match uploaded {
                Ok(i) => i,
                Err(e) => {
                    unsafe { (f.vkCmdEndRendering)(cmd) };
                    return Err(e);
                }
            };
            let m = self.meshes.mesh(index);
            let push = MeshPush::new(scene, d, (pass.width, pass.height));
            let wanted = d.style.state();
            unsafe {
                if state != Some(wanted) {
                    let cull = match wanted.cull {
                        Cull::None => VK_CULL_MODE_NONE,
                        Cull::Back => VK_CULL_MODE_BACK_BIT,
                        Cull::Front => VK_CULL_MODE_FRONT_BIT,
                    };
                    (f.vkCmdSetCullMode)(cmd, cull);
                    (f.vkCmdSetDepthCompareOp)(cmd, if wanted.depth_test { VK_COMPARE_OP_LESS_OR_EQUAL } else { VK_COMPARE_OP_ALWAYS });
                    (f.vkCmdSetDepthWriteEnable)(cmd, wanted.depth_write as VkBool32);
                    state = Some(wanted);
                }
                if bound != index {
                    (f.vkCmdBindVertexBuffers)(cmd, 0, 1, &m.buffer.buffer, &0);
                    (f.vkCmdBindIndexBuffer)(cmd, m.buffer.buffer, m.index_offset as u64, VK_INDEX_TYPE_UINT32);
                    bound = index;
                }
                (f.vkCmdPushConstants)(cmd, layout, VK_SHADER_STAGE_VERTEX_BIT, 0, size_of::<MeshPush>() as u32, &push as *const MeshPush as *const c_void);
                (f.vkCmdDrawIndexed)(cmd, m.index_count, 1, 0, 0, 0);
            }
        }
        unsafe { (f.vkCmdEndRendering)(cmd) };
        Ok(())
    }

    fn destroy_images(gpu: &Gpu, images: &mut Images) {
        for image in [images.color.take(), images.depth.take()].into_iter().flatten() {
            gpu.destroy_image(&image);
        }
        images.size = (0, 0);
    }

    /// Free everything. The GPU must be idle.
    pub fn destroy(&mut self, gpu: &Gpu) {
        for images in &mut self.images {
            Self::destroy_images(gpu, images);
        }
        for mut buffer in self.meshes.drain() {
            gpu.destroy_host_buffer(&mut buffer);
        }
        let textures: Vec<Texture> = self.textures.drain().collect();
        for mut texture in textures {
            Self::destroy_texture(gpu, &mut texture);
        }
        // destroying a null handle is allowed
        unsafe {
            if let Some(t) = self.textured.take() {
                for pipeline in t.pipelines {
                    (gpu.fns.vkDestroyPipeline)(gpu.device, pipeline, null());
                }
                (gpu.fns.vkDestroySampler)(gpu.device, t.sampler, null());
                (gpu.fns.vkDestroyPipelineLayout)(gpu.device, t.layout, null());
                (gpu.fns.vkDestroyDescriptorSetLayout)(gpu.device, t.set_layout, null());
                (gpu.fns.vkDestroyShaderModule)(gpu.device, t.fragment_shader, null());
            }
            for pipeline in self.pipelines {
                (gpu.fns.vkDestroyPipeline)(gpu.device, pipeline, null());
            }
            (gpu.fns.vkDestroyPipelineLayout)(gpu.device, self.layout, null());
            for module in self.shaders {
                (gpu.fns.vkDestroyShaderModule)(gpu.device, module, null());
            }
        }
    }
}
