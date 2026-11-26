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
//! - A mesh is uploaded once and found again by its `Arc` pointer. It is
//!   freed some frames after the app dropped it. Lines and points are
//!   uploaded as quads (`rf_render::mesh3d`), so they are triangles too.
//! - One pipeline draws everything. Culling, the depth test and depth
//!   writes are dynamic states (core in Vulkan 1.3).
//! - Per draw call only push constants change: no per-frame buffers.
//!
//! The shaders are `shaders/mesh3d.vert` and `shaders/mesh3d.frag`.

use crate::gpu::{Error, Gpu, HostBuffer, Image, check};
use crate::targets::{TARGET_FORMAT, TargetPass};
use crate::vk::*;
use rf_render::gpu::{FRAMES_IN_FLIGHT, MESH_VERTEX_SIZE, MeshCache, MeshPush, premultiplied_rgba};
use rf_render::scene3d::{Cull, Scene3d};
use std::ffi::c_void;
use std::ptr::null;

static VERTEX_SPIRV: &[u8] = include_spirv!("../../../shaders/mesh3d.vert.spv");
static FRAGMENT_SPIRV: &[u8] = include_spirv!("../../../shaders/mesh3d.frag.spv");

/// Samples per pixel.
const SAMPLES: VkFlags = VK_SAMPLE_COUNT_4_BIT;
pub struct Mesh3d {
    shaders: [VkShaderModule; 2],
    layout: VkPipelineLayout,
    pipeline: VkPipeline,
    depth_format: VkFormat,
    /// The shared multisampled color and depth images, `size` pixels.
    color: Option<Image>,
    depth: Option<Image>,
    size: (u32, u32),
    /// The images are new: they have no layout yet.
    fresh: bool,
    meshes: MeshCache<HostBuffer>,
}

impl Mesh3d {
    pub fn new(gpu: &Gpu) -> Result<Mesh3d, Error> {
        // one of these two is always there
        let depth_format = [VK_FORMAT_D32_SFLOAT, VK_FORMAT_X8_D24_UNORM_PACK32].into_iter().find(|f| gpu.is_depth_format(*f)).unwrap_or(VK_FORMAT_D16_UNORM);
        // Start with null handles: if a step fails, `destroy` frees what exists.
        let mut m = Mesh3d {
            shaders: [VK_NULL_HANDLE; 2],
            layout: VK_NULL_HANDLE,
            pipeline: VK_NULL_HANDLE,
            depth_format,
            color: None,
            depth: None,
            size: (0, 0),
            fresh: false,
            meshes: MeshCache::default(),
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

        let stage = |stage, module| VkPipelineShaderStageCreateInfo { stage, module, pName: c"main".as_ptr(), ..Default::default() };
        let stages = [stage(VK_SHADER_STAGE_VERTEX_BIT, self.shaders[0]), stage(VK_SHADER_STAGE_FRAGMENT_BIT, self.shaders[1])];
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
        let multisample = VkPipelineMultisampleStateCreateInfo { rasterizationSamples: SAMPLES, ..Default::default() };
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
            layout: self.layout,
            ..Default::default()
        };
        check("vkCreateGraphicsPipelines", unsafe {
            (gpu.fns.vkCreateGraphicsPipelines)(gpu.device, VK_NULL_HANDLE, 1, &info, null(), &mut self.pipeline)
        })?;
        Ok(())
    }

    /// Call once per frame that draws scenes, before its command buffer is
    /// begun: makes the shared images at least `width x height` and frees
    /// meshes the app dropped.
    pub fn prepare(&mut self, gpu: &Gpu, width: u32, height: u32) -> Result<(), Error> {
        self.meshes.begin_frame(FRAMES_IN_FLIGHT, |buffer| gpu.destroy_host_buffer(buffer));
        if width <= self.size.0 && height <= self.size.1 {
            return Ok(());
        }
        let size = (width.max(self.size.0), height.max(self.size.1));
        gpu.wait_idle(); // no frame may still use the old images
        self.destroy_images(gpu);
        let color_usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT;
        let depth_usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT;
        self.color = Some(gpu.create_attachment(size.0, size.1, TARGET_FORMAT, color_usage, SAMPLES, VK_IMAGE_ASPECT_COLOR_BIT)?);
        self.depth = Some(gpu.create_attachment(size.0, size.1, self.depth_format, depth_usage, SAMPLES, VK_IMAGE_ASPECT_DEPTH_BIT)?);
        (self.size, self.fresh) = (size, true);
        Ok(())
    }

    /// Record the pass that draws `scene` into the target of `pass`.
    /// `prepare` must have been called for this frame with the target's size.
    pub fn draw(&mut self, gpu: &Gpu, pass: &TargetPass, scene: &Scene3d) -> Result<(), Error> {
        let f = &gpu.fns;
        let cmd = pass.command_buffer;
        let (Some(color), Some(depth)) = (self.color, self.depth) else { return Ok(()) };
        assert!(pass.width <= self.size.0 && pass.height <= self.size.1, "Mesh3d::prepare was not called for this size");
        if self.fresh {
            // The images keep these layouts: every pass clears them.
            gpu.transition(cmd, color.image, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
            gpu.transition_aspect(cmd, depth.image, VK_IMAGE_ASPECT_DEPTH_BIT, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_OPTIMAL);
            self.fresh = false;
        }

        let area = VkRect2D { offset: VkOffset2D::default(), extent: VkExtent2D { width: pass.width, height: pass.height } };
        // The samples are averaged into the target's texture at the end of
        // the pass; the multisampled images themselves are not kept.
        let color_attachment = VkRenderingAttachmentInfo {
            imageView: color.view,
            imageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
            resolveMode: VK_RESOLVE_MODE_AVERAGE_BIT,
            resolveImageView: pass.view,
            resolveImageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
            loadOp: VK_ATTACHMENT_LOAD_OP_CLEAR,
            storeOp: VK_ATTACHMENT_STORE_OP_DONT_CARE,
            clearValue: VkClearValue { color: premultiplied_rgba(scene.clear) },
            ..Default::default()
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
            (f.vkCmdBindPipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, self.pipeline);
            (f.vkCmdSetViewport)(cmd, 0, 1, &viewport);
            (f.vkCmdSetScissor)(cmd, 0, 1, &area);
        }
        // what is bound now: the mesh and the states
        let (mut bound, mut state) = (usize::MAX, None);
        for d in scene.draws.iter().filter(|d| d.index_count() > 0) {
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
                (f.vkCmdPushConstants)(cmd, self.layout, VK_SHADER_STAGE_VERTEX_BIT, 0, size_of::<MeshPush>() as u32, &push as *const MeshPush as *const c_void);
                (f.vkCmdDrawIndexed)(cmd, m.index_count, 1, 0, 0, 0);
            }
        }
        unsafe { (f.vkCmdEndRendering)(cmd) };
        Ok(())
    }

    fn destroy_images(&mut self, gpu: &Gpu) {
        for image in [self.color.take(), self.depth.take()].into_iter().flatten() {
            gpu.destroy_image(&image);
        }
        self.size = (0, 0);
    }

    /// Free everything. The GPU must be idle.
    pub fn destroy(&mut self, gpu: &Gpu) {
        self.destroy_images(gpu);
        for mut buffer in self.meshes.drain() {
            gpu.destroy_host_buffer(&mut buffer);
        }
        // destroying a null handle is allowed
        unsafe {
            (gpu.fns.vkDestroyPipeline)(gpu.device, self.pipeline, null());
            (gpu.fns.vkDestroyPipelineLayout)(gpu.device, self.layout, null());
            for module in self.shaders {
                (gpu.fns.vkDestroyShaderModule)(gpu.device, module, null());
            }
        }
    }
}
