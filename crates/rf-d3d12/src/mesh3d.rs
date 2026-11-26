//! The built-in 3D pipeline: draws a [`Scene3d`] into a render target with
//! 4x MSAA, a depth buffer, one directional light and flat (unlit) colors.
//!
//! It gives the same picture as the CPU path (`rf_render::soft3d`), so an app
//! writes its scene once. It works like a custom target renderer: all it
//! gets is a [`TargetPass`].
//!
//! - One multisampled color image and one depth image are shared by all
//!   targets. They are as large as the largest target. At the end of the
//!   pass the part that was drawn is resolved (its samples averaged) into
//!   the target's texture.
//! - A mesh is uploaded once and found again by its `Arc` pointer. It is
//!   freed some frames after the app dropped it.
//! - Per draw call only root constants change: no per-frame buffers.
//!
//! The data of a draw call and the mesh cache are shared code
//! (`rf_render::gpu::mesh3d`). The shaders are `shaders/hlsl/mesh3d.vs.hlsl`
//! and `shaders/hlsl/mesh3d.ps.hlsl`.

use crate::device::{DescriptorHeap, Error, Gpu, HostBuffer, blend_state, full_area, rasterizer_state, root_constants};
use crate::renderer::{TARGET_FORMAT, bytecode};
use crate::shaders;
use crate::sys::*;
use crate::targets::TargetPass;
use rf_render::gpu::backend::clear_color;
use rf_render::gpu::mesh3d::{MESH_SAMPLES, MESH_VERTEX_SIZE, MeshCache, MeshConstants, grown_size, mesh_draws, view_projection};
use rf_render::scene3d::Scene3d;
use std::ffi::c_void;
use std::ptr::null;

const DEPTH_FORMAT: i32 = DXGI_FORMAT_D32_FLOAT;
/// Depth 1 = far.
const DEPTH_CLEAR: D3D12_CLEAR_VALUE = D3D12_CLEAR_VALUE { Format: DEPTH_FORMAT, Color: [1.0, 0.0, 0.0, 0.0] };

/// A mesh on the GPU: the vertices, then the indices, in one buffer.
struct MeshBuffer {
    buffer: HostBuffer,
    index_offset: usize,
    index_bytes: usize,
}

pub struct Mesh3d {
    root_signature: Com<ID3D12RootSignature>,
    /// Lit meshes cull their back faces, unlit ones show both sides:
    /// `pipelines[lit as usize]`.
    pipelines: [Com<ID3D12PipelineState>; 2],
    /// The shared multisampled color and depth images, `size` pixels.
    color: Option<Com<ID3D12Resource>>,
    depth: Option<Com<ID3D12Resource>>,
    size: (u32, u32),
    /// One view each: of `color` to draw into, and of `depth`.
    color_view: DescriptorHeap,
    depth_view: DescriptorHeap,
    meshes: MeshCache<MeshBuffer>,
}

impl Mesh3d {
    pub fn new(gpu: &Gpu) -> Result<Mesh3d, Error> {
        // b0: the constants of a draw call (shaders/hlsl/mesh3d.vs.hlsl)
        let constants = root_constants(size_of::<MeshConstants>() as u32 / 4, D3D12_SHADER_VISIBILITY_VERTEX);
        let root_signature = gpu.create_root_signature(&D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: 1,
            pParameters: &constants,
            NumStaticSamplers: 0,
            pStaticSamplers: null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        })?;
        let (vertex_shader, pixel_shader) = (shaders::MESH_VERTEX.bytecode(gpu.debug)?, shaders::MESH_PIXEL.bytecode(gpu.debug)?);
        let element = |name: &'static std::ffi::CStr, offset| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: name.as_ptr(),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        let elements = [element(c"POSITION", 0), element(c"NORMAL", 12)];
        let pipeline = |cull_back: bool| {
            let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: root_signature.as_ptr(),
                VS: bytecode(&vertex_shader),
                PS: bytecode(&pixel_shader),
                // premultiplied source-over, like the UI
                BlendState: blend_state(false),
                SampleMask: u32::MAX,
                // Front faces are counter-clockwise with y up, in the scene
                // and on the target: Direct3D's clip space has y up too.
                RasterizerState: rasterizer_state(cull_back),
                DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                    DepthEnable: 1,
                    DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                    DepthFunc: D3D12_COMPARISON_FUNC_LESS_EQUAL,
                    ..Default::default()
                },
                InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: elements.as_ptr(), NumElements: elements.len() as u32 },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                DSVFormat: DEPTH_FORMAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: MESH_SAMPLES, Quality: 0 },
                ..Default::default()
            };
            desc.RTVFormats[0] = TARGET_FORMAT;
            gpu.create_pipeline(&desc)
        };
        let pipelines = [pipeline(false)?, pipeline(true)?];
        Ok(Mesh3d {
            root_signature,
            pipelines,
            color: None,
            depth: None,
            size: (0, 0),
            color_view: gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, false)?,
            depth_view: gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, false)?,
            meshes: MeshCache::default(),
        })
    }

    /// Call once per frame that draws scenes, before its commands are
    /// recorded: makes the shared images at least `width x height` and frees
    /// meshes the app dropped.
    pub fn prepare(&mut self, gpu: &Gpu, width: u32, height: u32) -> Result<(), Error> {
        self.meshes.begin_frame(drop);
        let Some(size) = grown_size(self.size, width, height) else { return Ok(()) };
        gpu.wait_idle(); // no frame may still use the old images
        (self.color, self.depth, self.size) = (None, None, (0, 0));
        // The images keep these states between passes: every pass clears them.
        let color = gpu.create_texture(size.0, size.1, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, MESH_SAMPLES, D3D12_RESOURCE_STATE_RENDER_TARGET, None)?;
        let depth =
            gpu.create_texture(size.0, size.1, DEPTH_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, MESH_SAMPLES, D3D12_RESOURCE_STATE_DEPTH_WRITE, Some(&DEPTH_CLEAR))?;
        gpu.write_rtv(&self.color_view, 0, &color);
        // a null description: the format and size of the texture
        unsafe { gpu.device.CreateDepthStencilView(depth.as_ptr(), null(), self.depth_view.cpu(0)) };
        (self.color, self.depth, self.size) = (Some(color), Some(depth), size);
        Ok(())
    }

    /// Record the pass that draws `scene` into the target of `pass`.
    /// `prepare` must have been called for this frame with the target's size.
    pub fn draw(&mut self, gpu: &Gpu, cmd: &Com<ID3D12GraphicsCommandList>, pass: &TargetPass, scene: &Scene3d) -> Result<(), Error> {
        let (Some(color), Some(_)) = (&self.color, &self.depth) else { return Ok(()) };
        assert!(pass.width <= self.size.0 && pass.height <= self.size.1, "Mesh3d::prepare was not called for this size");
        // the part of the shared images this target uses
        let (viewport, area) = full_area(pass.width, pass.height);
        let (color_view, depth_view) = (self.color_view.cpu(0), self.depth_view.cpu(0));
        let view_projection = view_projection(scene);
        unsafe {
            cmd.OMSetRenderTargets(1, &color_view, 0, &depth_view);
            cmd.ClearRenderTargetView(color_view, &clear_color(scene.clear), 1, &area);
            cmd.ClearDepthStencilView(depth_view, D3D12_CLEAR_FLAG_DEPTH, DEPTH_CLEAR.Color[0], 0, 1, &area);
            cmd.RSSetViewports(1, &viewport);
            cmd.RSSetScissorRects(1, &area);
            cmd.SetGraphicsRootSignature(self.root_signature.as_ptr());
            cmd.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        // what is bound now: the mesh and whether back faces are culled
        let (mut bound, mut culled) = (usize::MAX, None);
        for d in mesh_draws(scene) {
            let index = self.meshes.get(&d.mesh, |vertices, indices| {
                let mut buffer = gpu.create_host_buffer((vertices.len() + indices.len()).max(4), false)?;
                buffer.write(0, vertices);
                buffer.write(vertices.len(), indices);
                Ok::<MeshBuffer, Error>(MeshBuffer { buffer, index_offset: vertices.len(), index_bytes: indices.len() })
            })?;
            let m = self.meshes.buffer(index);
            let constants = MeshConstants::new(&view_projection, scene, d);
            unsafe {
                if culled != Some(d.lit) {
                    cmd.SetPipelineState(self.pipelines[d.lit as usize].as_ptr());
                    culled = Some(d.lit);
                }
                if bound != index {
                    let vertices =
                        D3D12_VERTEX_BUFFER_VIEW { BufferLocation: m.buffer.address, SizeInBytes: m.index_offset as u32, StrideInBytes: MESH_VERTEX_SIZE as u32 };
                    let indices =
                        D3D12_INDEX_BUFFER_VIEW { BufferLocation: m.buffer.address + m.index_offset as u64, SizeInBytes: m.index_bytes as u32, Format: DXGI_FORMAT_R32_UINT };
                    cmd.IASetVertexBuffers(0, 1, &vertices);
                    cmd.IASetIndexBuffer(&indices);
                    bound = index;
                }
                cmd.SetGraphicsRoot32BitConstants(0, size_of::<MeshConstants>() as u32 / 4, &constants as *const MeshConstants as *const c_void, 0);
                cmd.DrawIndexedInstanced(d.mesh.indices.len() as u32, 1, 0, 0, 0);
            }
        }
        // Average the samples into the target's texture. Only the part that
        // was drawn: the shared images can be larger than the target. (The
        // multisampled images themselves are not kept.)
        let Some(region_list) = cmd.cast::<ID3D12GraphicsCommandList1>() else {
            return Err(Error::Unsupported("3D render targets need Windows 10 version 1703 or later".into()));
        };
        let target = pass.resource as *const ID3D12Resource;
        gpu.transition(cmd, color.as_ptr(), D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
        gpu.transition(cmd, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_DEST);
        unsafe { region_list.ResolveSubresourceRegion(target, 0, 0, 0, color.as_ptr(), 0, &area, TARGET_FORMAT, D3D12_RESOLVE_MODE_AVERAGE) };
        gpu.transition(cmd, target, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET);
        gpu.transition(cmd, color.as_ptr(), D3D12_RESOURCE_STATE_RESOLVE_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        Ok(())
    }
}
