//! The built-in 3D pipeline: draws a [`Scene3d`] into a render target with
//! 4x MSAA and a depth buffer, in every draw style (`rf_render::scene3d::DrawStyle`):
//! shaded triangles, lines, points, outlines, base color textures and
//! materials lit per pixel.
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
//!   freed some frames after the app dropped it. Lines and points are
//!   uploaded as quads (`rf_render::mesh3d`), so they are triangles too.
//! - Culling, the depth test and depth writes are part of a pipeline state
//!   in Direct3D 12. There is one pipeline state for each kind of draw
//!   (plain, with a texture, with a material) and each combination a scene
//!   has used (`MeshState`, 12 at most), made when it is first drawn.
//! - Per draw call the root constants change, and for a draw with a
//!   texture or a material the tables that bind its maps.
//! - A texture (a base color texture or a map of a material) is uploaded
//!   once and found again by its `Arc` pointer, like a mesh: all targets,
//!   so all 3D views, share it. Its view is in a heap of this pipeline
//!   (`views`); its sampler is one of the 18 ways to read a texture
//!   (`rf_render::gpu::sampler_kind`), in a heap of samplers. A material
//!   has a small constant buffer (`MaterialUniforms`).
//! - One root signature for all draws: b0 the constants of a draw (both
//!   stages), b1 the material, t0 to t4 the maps and s0 to s4 their
//!   samplers, one table each. A draw with a base color texture uses t0
//!   and s0.
//! - When a texture or a material cannot be made (too large, out of
//!   memory, no room in the heap), a warning goes to stderr once and the
//!   draw is drawn without it: in its plain color.
//!
//! The vertex format, the data of a draw call and the caches are shared
//! code (`rf_render::mesh3d`, `rf_render::gpu`). The shaders are
//! `shaders/hlsl/mesh3d.vs.hlsl` (also with MATERIAL),
//! `shaders/hlsl/mesh3d.ps.hlsl` (also with TEXTURED) and
//! `shaders/hlsl/mesh3d.material.ps.hlsl` (made by rf-shadergen).

use crate::device::{DescriptorHeap, Error, Gpu, HostBuffer, blend_state, full_area, rasterizer_state, root_constants};
use crate::renderer::{TARGET_FORMAT, bytecode, whole_texture};
use crate::shaders::{self, Shader};
use crate::sys::*;
use crate::targets::TargetPass;
use rf_render::gpu::{
    FRAMES_IN_FLIGHT, MESH_VERTEX_SIZE, MaterialCache, MaterialUniforms, MeshCache, MeshPush, MeshState, SAMPLER_KINDS, TextureCache, as_bytes, premultiplied_rgba, sampler_kind,
    sampler_of_kind, white_texture,
};
use rf_render::scene3d::{Cull, Draw3d, MATERIAL_MAPS, Material3d, Scene3d, Texture3d, Wrap};
use std::ffi::c_void;
use std::ptr::null;
use std::sync::Arc;

/// Samples per pixel.
const SAMPLES: u32 = 4;
const DEPTH_FORMAT: i32 = DXGI_FORMAT_D32_FLOAT;
/// Depth 1 = far.
const DEPTH_CLEAR: D3D12_CLEAR_VALUE = D3D12_CLEAR_VALUE { Format: DEPTH_FORMAT, Color: [1.0, 0.0, 0.0, 0.0] };
/// The format of the textures of draws: B G R A bytes with premultiplied
/// alpha, like every color texture of the UI.
const TEXTURE_FORMAT: i32 = DXGI_FORMAT_B8G8R8A8_UNORM;
/// Most textures at one time (views in `Mesh3d::views`).
const MOST_TEXTURES: u32 = 4096;

// The root parameters.
const ROOT_CONSTANTS: u32 = 0;
const ROOT_MATERIAL: u32 = 1;
/// The table of map i is `ROOT_MAPS + i`, its sampler `ROOT_SAMPLERS + i`.
const ROOT_MAPS: u32 = 2;
const ROOT_SAMPLERS: u32 = ROOT_MAPS + MATERIAL_MAPS as u32;

/// The three kinds of draw: each has its shaders and pipeline states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The color comes shaded from the vertex shader.
    Plain = 0,
    /// Times a base color texture (`Draw3d::texture`).
    Textured = 1,
    /// A material lit per pixel (`Draw3d::material`).
    Material = 2,
}

impl Kind {
    const COUNT: usize = 3;

    fn shaders(self) -> (&'static Shader, &'static Shader) {
        match self {
            Kind::Plain => (&shaders::MESH_VERTEX, &shaders::MESH_PIXEL),
            Kind::Textured => (&shaders::MESH_VERTEX, &shaders::MESH_PIXEL_TEXTURED),
            Kind::Material => (&shaders::MESH_VERTEX_MATERIAL, &shaders::MESH_PIXEL_MATERIAL),
        }
    }
}

/// A texture on the GPU.
struct Texture {
    texture: Com<ID3D12Resource>,
    /// Its slot in `Mesh3d::views`.
    view: u32,
    /// Its slot in `Mesh3d::samplers`.
    sampler: u32,
    /// The texels on their way to the texture. Freed when the frame that
    /// copied them is done.
    staging: Option<HostBuffer>,
    /// The frame (of the texture cache) that copied the texels.
    uploaded: Option<u64>,
}

/// A material on the GPU.
struct Material {
    /// `MaterialUniforms`, written once (b1).
    uniforms: HostBuffer,
    /// The views and samplers of its five maps (white where it has none).
    maps: [(u32, u32); MATERIAL_MAPS],
}

pub struct Mesh3d {
    root_signature: Com<ID3D12RootSignature>,
    /// The bytecode of the vertex and the pixel shader, by `Kind`. Compiled
    /// when a draw of that kind is first drawn.
    shaders: [Option<(Vec<u8>, Vec<u8>)>; Kind::COUNT],
    /// By `Kind`, then by `MeshState::index`, made when first drawn.
    pipelines: [[Option<Com<ID3D12PipelineState>>; MeshState::COUNT]; Kind::COUNT],
    /// The shared multisampled color and depth images, `size` pixels.
    color: Option<Com<ID3D12Resource>>,
    depth: Option<Com<ID3D12Resource>>,
    size: (u32, u32),
    /// One view each: of `color` to draw into, and of `depth`.
    color_view: DescriptorHeap,
    depth_view: DescriptorHeap,
    meshes: MeshCache<HostBuffer>,
    /// The views of the textures (shader visible). Made with the first texture.
    views: Option<DescriptorHeap>,
    /// One sampler per `sampler_kind`, slot = kind (shader visible).
    samplers: Option<DescriptorHeap>,
    textures: TextureCache<Texture>,
    materials: MaterialCache<Material>,
    /// The map of a material that has none.
    white: Arc<Texture3d>,
    /// A material or texture could not be made: the warning was given.
    warned: bool,
}

impl Mesh3d {
    pub fn new(gpu: &Gpu) -> Result<Mesh3d, Error> {
        let mut mesh3d = Mesh3d {
            root_signature: Self::create_root_signature(gpu)?,
            shaders: [const { None }; Kind::COUNT],
            pipelines: std::array::from_fn(|_| std::array::from_fn(|_| None)),
            color: None,
            depth: None,
            size: (0, 0),
            color_view: gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, false)?,
            depth_view: gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, false)?,
            meshes: MeshCache::default(),
            views: None,
            samplers: None,
            textures: TextureCache::default(),
            materials: MaterialCache::default(),
            white: white_texture(),
            warned: false,
        };
        // the state of a plain lit mesh now: a shader that does not compile fails here
        mesh3d.pipeline(gpu, Kind::Plain, MeshState { cull: Cull::Back, depth_test: true, depth_write: true })?;
        Ok(mesh3d)
    }

    /// The root signature of every draw (see the `ROOT_*` constants).
    fn create_root_signature(gpu: &Gpu) -> Result<Com<ID3D12RootSignature>, Error> {
        let range = |kind, register| D3D12_DESCRIPTOR_RANGE { RangeType: kind, NumDescriptors: 1, BaseShaderRegister: register, ..Default::default() };
        let maps: [D3D12_DESCRIPTOR_RANGE; MATERIAL_MAPS] = std::array::from_fn(|i| range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, i as u32));
        let samplers: [D3D12_DESCRIPTOR_RANGE; MATERIAL_MAPS] = std::array::from_fn(|i| range(D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER, i as u32));
        let table = |range: &D3D12_DESCRIPTOR_RANGE| D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            u: D3D12_ROOT_PARAMETER_u { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: range } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
        };
        // in the order of the ROOT_* constants
        let mut parameters = vec![
            // b0: the constants of a draw call (the pixel shader of materials reads them too)
            root_constants(size_of::<MeshPush>() as u32 / 4, D3D12_SHADER_VISIBILITY_ALL),
            // b1: the material
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
                u: D3D12_ROOT_PARAMETER_u { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 1, RegisterSpace: 0 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        parameters.extend(maps.iter().map(table));
        parameters.extend(samplers.iter().map(table));
        gpu.create_root_signature(&D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: parameters.len() as u32,
            pParameters: parameters.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        })
    }

    /// The pipeline state for draws of `kind` in `state`. It is made the first time.
    fn pipeline(&mut self, gpu: &Gpu, kind: Kind, state: MeshState) -> Result<*const ID3D12PipelineState, Error> {
        if let Some(pipeline) = &self.pipelines[kind as usize][state.index()] {
            return Ok(pipeline.as_ptr());
        }
        if self.shaders[kind as usize].is_none() {
            let (vertex, pixel) = kind.shaders();
            self.shaders[kind as usize] = Some((vertex.bytecode(gpu.debug)?, pixel.bytecode(gpu.debug)?));
        }
        let (vertex_shader, pixel_shader) = self.shaders[kind as usize].as_ref().expect("made above");
        let element = |name: &'static std::ffi::CStr, format, offset| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: name.as_ptr(),
            SemanticIndex: 0,
            Format: format,
            InputSlot: 0,
            AlignedByteOffset: offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        // rf_render::mesh3d::MeshVertex
        let elements = [
            element(c"POSITION", DXGI_FORMAT_R32G32B32_FLOAT, 0),
            element(c"NORMAL", DXGI_FORMAT_R32G32B32_FLOAT, 12),
            element(c"TEXCOORD", DXGI_FORMAT_R32G32_FLOAT, 24),
            element(c"COLOR", DXGI_FORMAT_R8G8B8A8_UNORM, 32),
        ];
        let cull = match state.cull {
            Cull::None => D3D12_CULL_MODE_NONE,
            Cull::Back => D3D12_CULL_MODE_BACK,
            Cull::Front => D3D12_CULL_MODE_FRONT,
        };
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: self.root_signature.as_ptr(),
            VS: bytecode(vertex_shader),
            PS: bytecode(pixel_shader),
            // premultiplied source-over, like the UI
            BlendState: blend_state(false),
            SampleMask: u32::MAX,
            // Front faces are counter-clockwise with y up, in the scene
            // and on the target: Direct3D's clip space has y up too.
            RasterizerState: D3D12_RASTERIZER_DESC { CullMode: cull, ..rasterizer_state(false) },
            // The depth test stays on: a draw without it compares with
            // "always", so it can still write depth.
            DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: 1,
                DepthWriteMask: if state.depth_write { D3D12_DEPTH_WRITE_MASK_ALL } else { D3D12_DEPTH_WRITE_MASK_ZERO },
                DepthFunc: if state.depth_test { D3D12_COMPARISON_FUNC_LESS_EQUAL } else { D3D12_COMPARISON_FUNC_ALWAYS },
                ..Default::default()
            },
            InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: elements.as_ptr(), NumElements: elements.len() as u32 },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            DSVFormat: DEPTH_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: SAMPLES, Quality: 0 },
            ..Default::default()
        };
        desc.RTVFormats[0] = TARGET_FORMAT;
        let pipeline = self.pipelines[kind as usize][state.index()].insert(gpu.create_pipeline(&desc)?);
        Ok(pipeline.as_ptr())
    }

    /// Call once per frame that draws scenes, before its commands are
    /// recorded: makes the shared images at least `width x height` and frees
    /// meshes, textures and materials the app dropped.
    pub fn prepare(&mut self, gpu: &Gpu, width: u32, height: u32) -> Result<(), Error> {
        // a buffer or texture is released when the cache drops it
        self.meshes.begin_frame(FRAMES_IN_FLIGHT, |_| {});
        // materials first: they hold their maps
        self.materials.begin_frame(FRAMES_IN_FLIGHT, |_| {});
        let views = &mut self.views;
        self.textures.begin_frame(FRAMES_IN_FLIGHT, |t| {
            if let Some(views) = views.as_mut() {
                views.release(t.view);
            }
        });
        // the frames that copied these texels are done
        let frame = self.textures.frame();
        for texture in self.textures.values_mut().filter(|t| t.uploaded.is_some_and(|at| frame - at > FRAMES_IN_FLIGHT as u64 + 1)) {
            texture.staging = None;
        }
        if width <= self.size.0 && height <= self.size.1 {
            return Ok(());
        }
        let size = (width.max(self.size.0), height.max(self.size.1));
        gpu.wait_idle(); // no frame may still use the old images
        (self.color, self.depth, self.size) = (None, None, (0, 0));
        // The images keep these states between passes: every pass clears them.
        let color = gpu.create_texture(size.0, size.1, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, SAMPLES, D3D12_RESOURCE_STATE_RENDER_TARGET, None)?;
        let depth =
            gpu.create_texture(size.0, size.1, DEPTH_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, SAMPLES, D3D12_RESOURCE_STATE_DEPTH_WRITE, Some(&DEPTH_CLEAR))?;
        gpu.write_rtv(&self.color_view, 0, &color);
        // a null description: the format and size of the texture
        unsafe { gpu.device.CreateDepthStencilView(depth.as_ptr(), null(), self.depth_view.cpu(0)) };
        (self.color, self.depth, self.size) = (Some(color), Some(depth), size);
        Ok(())
    }

    /// The heaps of texture views and samplers, made with the first texture.
    fn heaps(&mut self, gpu: &Gpu) -> Result<(), Error> {
        if self.views.is_none() {
            self.views = Some(gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, MOST_TEXTURES, true)?);
        }
        if self.samplers.is_none() {
            let mut heap = gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, SAMPLER_KINDS as u32, true)?;
            for kind in 0..SAMPLER_KINDS {
                let slot = heap.allocate()?;
                let (wrap, nearest) = sampler_of_kind(kind);
                let address = |w: Wrap| match w {
                    Wrap::Repeat => D3D12_TEXTURE_ADDRESS_MODE_WRAP,
                    Wrap::Clamp => D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                    Wrap::Mirror => D3D12_TEXTURE_ADDRESS_MODE_MIRROR,
                };
                // no mipmaps: the first level
                let desc = D3D12_SAMPLER_DESC {
                    Filter: if nearest { D3D12_FILTER_MIN_MAG_MIP_POINT } else { D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT },
                    AddressU: address(wrap[0]),
                    AddressV: address(wrap[1]),
                    AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
                    MaxLOD: D3D12_FLOAT32_MAX,
                    ..Default::default()
                };
                unsafe { gpu.device.CreateSampler(&desc, heap.cpu(slot)) };
            }
            self.samplers = Some(heap);
        }
        Ok(())
    }

    /// The index of `texture` in the texture cache. A new texture is made,
    /// and the copy of its texels into it is recorded into `cmd`.
    fn upload_texture(&mut self, gpu: &Gpu, cmd: &Com<ID3D12GraphicsCommandList>, texture: &Arc<Texture3d>) -> Result<usize, Error> {
        self.heaps(gpu)?;
        let views = self.views.as_mut().expect("made by heaps");
        let index = self.textures.get(texture, (), || Self::create_texture(gpu, views, texture))?;
        let frame = self.textures.frame();
        let Some(t) = self.textures.values_mut().nth(index).filter(|t| t.uploaded.is_none()) else { return Ok(index) };
        let Some(staging) = &t.staging else { return Ok(index) };
        let row_pitch = texture_row_pitch(texture.width);
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: TEXTURE_FORMAT, Width: texture.width, Height: texture.height, Depth: 1, RowPitch: row_pitch as u32 };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: staging.raw(),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint },
        };
        let resource = t.texture.as_ptr();
        unsafe { cmd.CopyTextureRegion(&whole_texture(resource), 0, 0, 0, &from, null()) };
        gpu.transition(cmd, resource, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        t.uploaded = Some(frame);
        Ok(index)
    }

    /// Make the texture of `texture` and its view. The texels wait in a
    /// staging buffer for the frame's commands to copy them.
    fn create_texture(gpu: &Gpu, views: &mut DescriptorHeap, texture: &Texture3d) -> Result<Texture, Error> {
        let row_pitch = texture_row_pitch(texture.width);
        let mut staging = gpu.create_host_buffer(row_pitch * texture.height as usize, false)?;
        let texels = texture.premultiplied();
        let bytes = staging.bytes_mut();
        for (y, row) in texels.chunks_exact(texture.width as usize).enumerate() {
            let row = as_bytes(row);
            bytes[y * row_pitch..y * row_pitch + row.len()].copy_from_slice(row);
        }
        let resource = gpu.create_texture(texture.width, texture.height, TEXTURE_FORMAT, 0, 1, D3D12_RESOURCE_STATE_COPY_DEST, None)?;
        let view = views.allocate()?;
        gpu.write_srv(views, view, Some(&resource), TEXTURE_FORMAT);
        Ok(Texture { texture: resource, view, sampler: sampler_kind(texture) as u32, staging: Some(staging), uploaded: None })
    }

    /// Make the textures of `material` and its constant buffer, if it has
    /// none yet.
    fn prepare_material(&mut self, gpu: &Gpu, cmd: &Com<ID3D12GraphicsCommandList>, material: &Arc<Material3d>) -> Result<(), Error> {
        let mut maps = [(0, 0); MATERIAL_MAPS];
        let white = self.white.clone();
        for (slot, map) in maps.iter_mut().zip(material.maps()) {
            let index = self.upload_texture(gpu, cmd, map.unwrap_or(&white))?;
            let t = self.textures.value(index);
            *slot = (t.view, t.sampler);
        }
        self.materials.get(material, (), || {
            let mut uniforms = gpu.create_host_buffer(256, false)?;
            uniforms.write(0, as_bytes(std::slice::from_ref(&MaterialUniforms::new(material))));
            Ok::<Material, Error>(Material { uniforms, maps })
        })?;
        Ok(())
    }

    /// Before the pass: the textures and materials of the draws. A draw
    /// whose texture or material cannot be made is drawn without it (and a
    /// warning goes to stderr once).
    fn prepare_draws(&mut self, gpu: &Gpu, cmd: &Com<ID3D12GraphicsCommandList>, scene: &Scene3d) {
        for d in scene.draws.iter().filter(|d| d.index_count() > 0) {
            let made = if let Some(material) = d.material() {
                self.prepare_material(gpu, cmd, material).map_err(|e| ("material", e))
            } else if let Some(texture) = d.base_texture() {
                self.upload_texture(gpu, cmd, texture).map(|_| ()).map_err(|e| ("texture", e))
            } else {
                Ok(())
            };
            if let Err((what, e)) = made
                && !self.warned
            {
                self.warned = true;
                eprintln!("[d3d12] a 3D draw's {what} cannot be made ({e}); it is drawn in its plain color");
            }
        }
    }

    /// How draw `d` is drawn: its kind and what its tables bind (views and
    /// samplers), and the address of its material. A texture or material
    /// that could not be made gives `Kind::Plain`.
    fn binding(&mut self, d: &Draw3d) -> (Kind, [(u32, u32); MATERIAL_MAPS], u64) {
        let plain = (Kind::Plain, [(0, 0); MATERIAL_MAPS], 0);
        if let Some(material) = d.material() {
            return match self.materials.get(material, (), || Err(())) {
                Ok(index) => {
                    let m = self.materials.value(index);
                    (Kind::Material, m.maps, m.uniforms.address)
                }
                Err(()) => plain,
            };
        }
        if let Some(texture) = d.base_texture() {
            return match self.textures.get(texture, (), || Err(())) {
                Ok(index) => {
                    let t = self.textures.value(index);
                    (Kind::Textured, [(t.view, t.sampler); MATERIAL_MAPS], 0)
                }
                Err(()) => plain,
            };
        }
        plain
    }

    /// Record the pass that draws `scene` into the target of `pass`.
    /// `prepare` must have been called for this frame with the target's size.
    pub fn draw(&mut self, gpu: &Gpu, cmd: &Com<ID3D12GraphicsCommandList>, pass: &TargetPass, scene: &Scene3d) -> Result<(), Error> {
        if self.color.is_none() || self.depth.is_none() {
            return Ok(());
        }
        assert!(pass.width <= self.size.0 && pass.height <= self.size.1, "Mesh3d::prepare was not called for this size");
        // the copies of new texels come before the pass
        self.prepare_draws(gpu, cmd, scene);
        // the part of the shared images this target uses
        let (viewport, area) = full_area(pass.width, pass.height);
        let (color_view, depth_view) = (self.color_view.cpu(0), self.depth_view.cpu(0));
        unsafe {
            cmd.OMSetRenderTargets(1, &color_view, 0, &depth_view);
            cmd.ClearRenderTargetView(color_view, &premultiplied_rgba(scene.clear), 1, &area);
            cmd.ClearDepthStencilView(depth_view, D3D12_CLEAR_FLAG_DEPTH, DEPTH_CLEAR.Color[0], 0, 1, &area);
            cmd.RSSetViewports(1, &viewport);
            cmd.RSSetScissorRects(1, &area);
            // (the UI pass sets its own heap again afterwards)
            if let (Some(views), Some(samplers)) = (&self.views, &self.samplers) {
                let heaps = [views.raw(), samplers.raw()];
                cmd.SetDescriptorHeaps(2, heaps.as_ptr());
            }
            cmd.SetGraphicsRootSignature(self.root_signature.as_ptr());
            cmd.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        // what is bound now: the mesh, the pipeline, the maps and the material
        let (mut bound, mut bound_pipeline, mut bound_maps, mut bound_material) = (usize::MAX, null(), None, 0);
        for d in scene.draws.iter().filter(|d| d.index_count() > 0) {
            let (kind, maps, material) = self.binding(d);
            let pipeline = self.pipeline(gpu, kind, d.style.state())?;
            // the vertices, then the indices, in one buffer
            let index = self.meshes.get(&d.mesh, d.style.primitive.kind(), |vertices, indices| {
                let mut buffer = gpu.create_host_buffer((vertices.len() + indices.len()).max(4), false)?;
                buffer.write(0, vertices);
                buffer.write(vertices.len(), indices);
                Ok::<HostBuffer, Error>(buffer)
            })?;
            let m = self.meshes.mesh(index);
            let constants = MeshPush::new(scene, d, (pass.width, pass.height));
            unsafe {
                if bound_pipeline != pipeline {
                    cmd.SetPipelineState(pipeline);
                    bound_pipeline = pipeline;
                }
                if kind != Kind::Plain
                    && bound_maps != Some(maps)
                    && let (Some(views), Some(samplers)) = (&self.views, &self.samplers)
                {
                    let count = if kind == Kind::Material { MATERIAL_MAPS } else { 1 };
                    for (i, (view, sampler)) in maps.iter().enumerate().take(count) {
                        cmd.SetGraphicsRootDescriptorTable(ROOT_MAPS + i as u32, views.gpu(*view));
                        cmd.SetGraphicsRootDescriptorTable(ROOT_SAMPLERS + i as u32, samplers.gpu(*sampler));
                    }
                    bound_maps = Some(maps);
                }
                if kind == Kind::Material && bound_material != material {
                    cmd.SetGraphicsRootConstantBufferView(ROOT_MATERIAL, material);
                    bound_material = material;
                }
                if bound != index {
                    let vertices =
                        D3D12_VERTEX_BUFFER_VIEW { BufferLocation: m.buffer.address, SizeInBytes: m.index_offset as u32, StrideInBytes: MESH_VERTEX_SIZE as u32 };
                    let indices =
                        D3D12_INDEX_BUFFER_VIEW { BufferLocation: m.buffer.address + m.index_offset as u64, SizeInBytes: m.index_count * 4, Format: DXGI_FORMAT_R32_UINT };
                    cmd.IASetVertexBuffers(0, 1, &vertices);
                    cmd.IASetIndexBuffer(&indices);
                    bound = index;
                }
                cmd.SetGraphicsRoot32BitConstants(ROOT_CONSTANTS, size_of::<MeshPush>() as u32 / 4, &constants as *const MeshPush as *const c_void, 0);
                cmd.DrawIndexedInstanced(m.index_count, 1, 0, 0, 0);
            }
        }
        // Average the samples into the target's texture. Only the part that
        // was drawn: the shared images can be larger than the target. (The
        // multisampled images themselves are not kept.)
        let Some(region_list) = cmd.cast::<ID3D12GraphicsCommandList1>() else {
            return Err(Error::Unsupported("3D render targets need Windows 10 version 1703 or later".into()));
        };
        let Some(color) = &self.color else { return Ok(()) };
        let target = pass.resource as *const ID3D12Resource;
        gpu.transition(cmd, color.as_ptr(), D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
        gpu.transition(cmd, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_DEST);
        unsafe { region_list.ResolveSubresourceRegion(target, 0, 0, 0, color.as_ptr(), 0, &area, TARGET_FORMAT, D3D12_RESOLVE_MODE_AVERAGE) };
        gpu.transition(cmd, target, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET);
        gpu.transition(cmd, color.as_ptr(), D3D12_RESOURCE_STATE_RESOLVE_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        Ok(())
    }
}

/// Bytes from one row of a texture's texels to the next in a staging
/// buffer: Direct3D wants multiples of 256.
fn texture_row_pitch(width: u32) -> usize {
    (width as usize * 4).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT)
}
