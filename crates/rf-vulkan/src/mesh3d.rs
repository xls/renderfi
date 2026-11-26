//! The built-in 3D pipeline: draws a [`Scene3d`] into a render target with
//! 4x MSAA, a depth buffer, one directional light and flat (unlit) colors.
//!
//! It gives the same picture as the CPU path (`rf_render::soft3d`), so an app
//! writes its scene once. It works like a custom target renderer: all it
//! gets is a [`TargetPass`].
//!
//! - One multisampled color image and one depth image are shared by all
//!   targets. They are as large as the largest target and are resolved into
//!   the target's texture at the end of the pass.
//! - A mesh is uploaded once and found again by its `Arc` pointer. It is
//!   freed some frames after the app dropped it.
//! - Per draw call only push constants change: no per-frame buffers.
//!
//! The shaders are `shaders/mesh3d.vert` and `shaders/mesh3d.frag`.

use crate::gpu::{Error, Gpu, HostBuffer, Image, check};
use crate::targets::{TARGET_FORMAT, TargetPass};
use crate::vk::*;
use crate::FRAMES_IN_FLIGHT;
use rf_render::gpu::as_bytes;
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{Mesh, local_light, mat_mul};
use std::ffi::c_void;
use std::ptr::null;
use std::sync::Arc;

static VERTEX_SPIRV: &[u8] = include_spirv!("../../../shaders/mesh3d.vert.spv");
static FRAGMENT_SPIRV: &[u8] = include_spirv!("../../../shaders/mesh3d.frag.spv");

/// Samples per pixel.
const SAMPLES: VkFlags = VK_SAMPLE_COUNT_4_BIT;
/// Bytes of one vertex: position and normal, three floats each.
const VERTEX_SIZE: usize = 24;

/// The push constants of shaders/mesh3d.vert.
#[repr(C)]
#[derive(Clone, Copy)]
struct Push {
    mvp: [f32; 16],
    color: [f32; 4],
    light: [f32; 4],
}

/// A mesh on the GPU: the vertices, then the indices, in one buffer.
struct MeshBuffer {
    mesh: Arc<Mesh>,
    buffer: HostBuffer,
    index_offset: usize,
    /// The value of `Mesh3d::frame` when it was last drawn.
    last_used: u64,
}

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
    meshes: Vec<MeshBuffer>,
    /// Counts the frames that draw scenes.
    frame: u64,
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
            meshes: Vec::new(),
            frame: 0,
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
            let push = VkPushConstantRange { stageFlags: VK_SHADER_STAGE_VERTEX_BIT, offset: 0, size: size_of::<Push>() as u32 };
            let info = VkPipelineLayoutCreateInfo { pushConstantRangeCount: 1, pPushConstantRanges: &push, ..Default::default() };
            check("vkCreatePipelineLayout", (f.vkCreatePipelineLayout)(device, &info, null(), &mut self.layout))?;
        }

        let stage = |stage, module| VkPipelineShaderStageCreateInfo { stage, module, pName: c"main".as_ptr(), ..Default::default() };
        let stages = [stage(VK_SHADER_STAGE_VERTEX_BIT, self.shaders[0]), stage(VK_SHADER_STAGE_FRAGMENT_BIT, self.shaders[1])];
        let binding = VkVertexInputBindingDescription { binding: 0, stride: VERTEX_SIZE as u32, inputRate: VK_VERTEX_INPUT_RATE_VERTEX };
        let attribute = |location, offset| VkVertexInputAttributeDescription { location, binding: 0, format: VK_FORMAT_R32G32B32_SFLOAT, offset };
        let attributes = [attribute(0, 0), attribute(1, 12)]; // position, normal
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
        // lit meshes cull their back faces, unlit ones show both sides
        let dynamic_states = [VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR, VK_DYNAMIC_STATE_CULL_MODE];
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
        self.frame += 1;
        // A mesh only this cache holds, not drawn for longer than a frame can
        // be in flight: the GPU is done with it.
        let frame = self.frame;
        self.meshes.retain_mut(|m| {
            let keep = Arc::strong_count(&m.mesh) > 1 || frame - m.last_used <= FRAMES_IN_FLIGHT as u64 + 1;
            if !keep {
                gpu.destroy_host_buffer(&mut m.buffer);
            }
            keep
        });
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

    /// Index of the GPU copy of `mesh` (uploaded now if it is new).
    fn mesh(&mut self, gpu: &Gpu, mesh: &Arc<Mesh>) -> Result<usize, Error> {
        if let Some(i) = self.meshes.iter().position(|m| Arc::ptr_eq(&m.mesh, mesh)) {
            self.meshes[i].last_used = self.frame;
            return Ok(i);
        }
        let mut vertices = Vec::with_capacity(mesh.positions.len() * 6);
        for (i, p) in mesh.positions.iter().enumerate() {
            vertices.extend_from_slice(p);
            vertices.extend_from_slice(mesh.normals.get(i).unwrap_or(&[0.0; 3]));
        }
        let (vertices, indices) = (as_bytes(&vertices), as_bytes(&mesh.indices));
        let usage = VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT;
        let mut buffer = gpu.create_host_buffer((vertices.len() + indices.len()).max(4), usage, false)?;
        buffer.write(0, vertices);
        buffer.write(vertices.len(), indices);
        self.meshes.push(MeshBuffer { mesh: mesh.clone(), buffer, index_offset: vertices.len(), last_used: self.frame });
        Ok(self.meshes.len() - 1)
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

        let channel = |shift: u32, c: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
        let rgba = |c: u32| [channel(16, c), channel(8, c), channel(0, c), channel(24, c)];
        let [r, g, b, a] = rgba(scene.clear);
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
            clearValue: VkClearValue { color: [r * a, g * a, b * a, a] }, // premultiplied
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
        let view_projection = mat_mul(&scene.projection, &scene.view);
        unsafe {
            (f.vkCmdBeginRendering)(cmd, &rendering);
            (f.vkCmdBindPipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, self.pipeline);
            (f.vkCmdSetViewport)(cmd, 0, 1, &viewport);
            (f.vkCmdSetScissor)(cmd, 0, 1, &area);
        }
        // what is bound now: the mesh and whether back faces are culled
        let (mut bound, mut culled) = (usize::MAX, None);
        for d in scene.draws.iter().filter(|d| !d.mesh.indices.is_empty()) {
            let index = match self.mesh(gpu, &d.mesh) {
                Ok(i) => i,
                Err(e) => {
                    unsafe { (f.vkCmdEndRendering)(cmd) };
                    return Err(e);
                }
            };
            let m = &self.meshes[index];
            let [x, y, z] = local_light(&d.model, scene.light);
            let push = Push { mvp: mat_mul(&view_projection, &d.model), color: rgba(d.color), light: [x, y, z, if d.lit { 1.0 } else { 0.0 }] };
            unsafe {
                if culled != Some(d.lit) {
                    (f.vkCmdSetCullMode)(cmd, if d.lit { VK_CULL_MODE_BACK_BIT } else { VK_CULL_MODE_NONE });
                    culled = Some(d.lit);
                }
                if bound != index {
                    (f.vkCmdBindVertexBuffers)(cmd, 0, 1, &m.buffer.buffer, &0);
                    (f.vkCmdBindIndexBuffer)(cmd, m.buffer.buffer, m.index_offset as u64, VK_INDEX_TYPE_UINT32);
                    bound = index;
                }
                (f.vkCmdPushConstants)(cmd, self.layout, VK_SHADER_STAGE_VERTEX_BIT, 0, size_of::<Push>() as u32, &push as *const Push as *const c_void);
                (f.vkCmdDrawIndexed)(cmd, d.mesh.indices.len() as u32, 1, 0, 0, 0);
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
        for m in &mut self.meshes {
            gpu.destroy_host_buffer(&mut m.buffer);
        }
        self.meshes.clear();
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
