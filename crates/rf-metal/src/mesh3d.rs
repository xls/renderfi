//! The built-in 3D pipeline: draws a [`Scene3d`] into a render target with
//! 4x MSAA and a depth buffer, in every draw style (`rf_render::scene3d::DrawStyle`):
//! shaded triangles, lines, points, outlines.
//!
//! It gives the same picture as the CPU path (`rf_render::soft3d`) and as
//! rf-vulkan, so an app writes its scene once. It works like a custom
//! target renderer: all it gets is a [`TargetPass`].
//!
//! - The multisampled color image and the depth image are kept per target
//!   size (Metal wants them as large as the texture they are resolved
//!   into). A pair that no scene used for a few frames is dropped. On iOS
//!   they are memoryless: they exist only on the GPU's tiles.
//! - A mesh is uploaded once and found again by its `Arc` pointer
//!   (`rf_render::gpu::MeshCache`). Lines and points are uploaded as quads
//!   (`rf_render::mesh3d`), so they are triangles too.
//! - Three pipelines: plain, with a base color texture
//!   (`Draw3d::texture`) and with a material lit per pixel
//!   (`Draw3d::material`). The last two are made when first drawn.
//!   Culling is set per draw; the depth test and depth writes are four
//!   depth states (`MeshState::depth_index`).
//! - Per draw call 128 bytes change (`rf_render::mesh3d::MeshPush`); a draw
//!   with a material also gets its 64 bytes (`MaterialUniforms`), its five
//!   maps (textures 0 to 4, white where it has none) and their samplers.
//! - A texture is made once per `Arc` and found again by its pointer, like
//!   a mesh: all targets, so all 3D views, share it. Its texels are copied
//!   in when it is made (`replaceRegion`). There is one sampler state for
//!   each way to read a texture (`rf_render::gpu::sampler_kind`).
//! - When a texture cannot be made (too large, out of memory), a warning
//!   goes to stderr once and the draw is drawn without it: in its plain
//!   color.
//!
//! The shaders are in `shaders/msl/mesh3d.metal` and
//! `shaders/msl/mesh3d.material.metal` (made by rf-shadergen).

use crate::mtl::{self, Buffer, Error, FORMAT_BGRA8, FORMAT_DEPTH32, Gpu, LOAD_CLEAR, Region, STORE_DONT_CARE, TRIANGLES, USAGE_RENDER_TARGET, USAGE_SHADER_READ, made};
use rf_objc::{Id, NIL, Obj, class, msg};
use crate::shaders::{self, Library, PipelineInfo};
use crate::targets::TargetPass;
use crate::TARGET_FORMAT;
use rf_render::gpu::{FRAMES_IN_FLIGHT, MaterialCache, MaterialUniforms, MeshCache, MeshPush, MeshState, SAMPLER_KINDS, TextureCache, as_bytes, premultiplied_rgba, sampler_kind, sampler_of_kind, white_texture};
use rf_render::scene3d::{Cull, Draw3d, MATERIAL_MAPS, Scene3d, Texture3d, Wrap};
use std::ffi::c_void;
use std::sync::Arc;

/// Samples per pixel.
const SAMPLES: usize = 4;
/// Scene frames a pair of images is kept without being used.
const KEEP_IMAGES: u64 = 8;

/// Where the multisampled images live: only on the GPU. On iOS they need
/// no memory at all, their content is gone when the pass ends.
#[cfg(target_os = "ios")]
const IMAGE_STORAGE: usize = mtl::STORAGE_MEMORYLESS;
#[cfg(not(target_os = "ios"))]
const IMAGE_STORAGE: usize = mtl::STORAGE_PRIVATE;

/// The multisampled color and depth images for targets of one size.
struct Images {
    size: (u32, u32),
    color: Obj,
    depth: Obj,
    /// The value of `Mesh3d::frame` when a scene last used them.
    last_used: u64,
}

/// The three kinds of draw, in the order of `Mesh3d::pipelines`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The color comes shaded from the vertex shader.
    Plain = 0,
    /// Times a base color texture (`Draw3d::texture`).
    Textured = 1,
    /// A material lit per pixel (`Draw3d::material`).
    Material = 2,
}

/// A texture on the GPU and the kind of its sampler.
struct Texture {
    texture: Obj,
    sampler: usize,
}

pub struct Mesh3d {
    /// By `Kind`; the plain one is made at once, the others when first needed.
    pipelines: [Option<Obj>; 3],
    /// By `MeshState::depth_index`: the depth test on or off, depth
    /// written or not.
    depth_states: [Obj; 4],
    images: Vec<Images>,
    meshes: MeshCache<Buffer>,
    /// Counts the frames that draw scenes.
    frame: u64,
    textures: TextureCache<Texture>,
    /// By `sampler_kind`, made when first needed.
    samplers: [Option<Obj>; SAMPLER_KINDS],
    /// The uniforms of each material, made once.
    materials: MaterialCache<MaterialUniforms>,
    /// The map of a material that has none.
    white: Arc<Texture3d>,
    /// A texture could not be made: the warning was given.
    warned: bool,
}

impl Mesh3d {
    pub fn new(gpu: &Gpu) -> Result<Mesh3d, Error> {
        let library = shaders::library(gpu, Library::Mesh3d)?;
        let info = PipelineInfo {
            library: &library,
            fragment_library: None,
            vertex: "mesh3d_vertex",
            fragment: "mesh3d_fragment",
            format: TARGET_FORMAT,
            lcd: false,
            blend: true,
            samples: SAMPLES,
            depth_format: Some(FORMAT_DEPTH32),
        };
        let pipeline = shaders::pipeline(gpu, &info)?;
        // MTLCompareFunction
        const LESS_EQUAL: usize = 3;
        const ALWAYS: usize = 7;
        // A draw without the depth test compares with "always", so it can
        // still write depth.
        let depth_state = |depth_test: bool, depth_write: bool| -> Result<Obj, Error> {
            unsafe {
                let d = made("MTLDepthStencilDescriptor", msg![Id: msg![Id: class!("MTLDepthStencilDescriptor"), "alloc"], "init"], NIL)?;
                msg![(): d.id(), "setDepthCompareFunction:", if depth_test { LESS_EQUAL } else { ALWAYS } => usize];
                msg![(): d.id(), "setDepthWriteEnabled:", depth_write => bool];
                made("newDepthStencilStateWithDescriptor", msg![Id: gpu.device.id(), "newDepthStencilStateWithDescriptor:", d.id() => Id], NIL)
            }
        };
        // in the order of `MeshState::depth_index`
        let depth_states = [depth_state(false, false)?, depth_state(false, true)?, depth_state(true, false)?, depth_state(true, true)?];
        Ok(Mesh3d {
            pipelines: [Some(pipeline), None, None],
            depth_states,
            images: Vec::new(),
            meshes: MeshCache::default(),
            frame: 0,
            textures: TextureCache::default(),
            samplers: [const { None }; SAMPLER_KINDS],
            materials: MaterialCache::default(),
            white: white_texture(),
            warned: false,
        })
    }

    /// The pipeline of draws of `kind`, made the first time.
    fn pipeline(&mut self, gpu: &Gpu, kind: Kind) -> Result<Id, Error> {
        if let Some(p) = &self.pipelines[kind as usize] {
            return Ok(p.id());
        }
        let library = shaders::library(gpu, Library::Mesh3d)?;
        let material = if kind == Kind::Material { Some(shaders::library(gpu, Library::Mesh3dMaterial)?) } else { None };
        let (vertex, fragment) = match kind {
            Kind::Plain => ("mesh3d_vertex", "mesh3d_fragment"),
            Kind::Textured => ("mesh3d_vertex", "mesh3d_fragment_textured"),
            Kind::Material => ("mesh3d_vertex_material", "mesh3d_material_fragment"),
        };
        let info = PipelineInfo {
            library: &library,
            fragment_library: material.as_ref(),
            vertex,
            fragment,
            format: TARGET_FORMAT,
            lcd: false,
            blend: true,
            samples: SAMPLES,
            depth_format: Some(FORMAT_DEPTH32),
        };
        let pipeline = self.pipelines[kind as usize].insert(shaders::pipeline(gpu, &info)?);
        Ok(pipeline.id())
    }

    /// The sampler state that reads a texture in the way `kind` says, made
    /// the first time.
    fn sampler(&mut self, gpu: &Gpu, kind: usize) -> Result<Id, Error> {
        if let Some(s) = &self.samplers[kind] {
            return Ok(s.id());
        }
        // MTLSamplerMinMagFilter, MTLSamplerAddressMode
        const NEAREST: usize = 0;
        const LINEAR: usize = 1;
        const CLAMP_TO_EDGE: usize = 0;
        const REPEAT: usize = 2;
        const MIRROR_REPEAT: usize = 3;
        let (wrap, nearest) = sampler_of_kind(kind);
        let address = |w: Wrap| match w {
            Wrap::Repeat => REPEAT,
            Wrap::Clamp => CLAMP_TO_EDGE,
            Wrap::Mirror => MIRROR_REPEAT,
        };
        let filter = if nearest { NEAREST } else { LINEAR };
        let state = unsafe {
            let d = made("MTLSamplerDescriptor", msg![Id: msg![Id: class!("MTLSamplerDescriptor"), "alloc"], "init"], NIL)?;
            msg![(): d.id(), "setMinFilter:", filter => usize];
            msg![(): d.id(), "setMagFilter:", filter => usize];
            // no mipmaps: the first level (the mip filter is "not mipmapped")
            msg![(): d.id(), "setSAddressMode:", address(wrap[0]) => usize];
            msg![(): d.id(), "setTAddressMode:", address(wrap[1]) => usize];
            made("newSamplerStateWithDescriptor", msg![Id: gpu.device.id(), "newSamplerStateWithDescriptor:", d.id() => Id], NIL)?
        };
        Ok(self.samplers[kind].insert(state).id())
    }

    /// The texture of `texture` and its sampler state. A new texture is
    /// made and gets its texels now.
    fn texture(&mut self, gpu: &Gpu, texture: &Arc<Texture3d>) -> Result<(Id, Id), Error> {
        let index = self.textures.get(texture, (), || {
            let made = gpu.texture(FORMAT_BGRA8, texture.width, texture.height, USAGE_SHADER_READ, 1, None)?;
            // B G R A bytes with premultiplied alpha, like every color texture of the UI
            let texels = texture.premultiplied();
            unsafe { Gpu::replace_region(made.id(), Region::new(0, 0, texture.width, texture.height), as_bytes(&texels).as_ptr(), texture.width as usize * 4) };
            Ok::<Texture, Error>(Texture { texture: made, sampler: sampler_kind(texture) })
        })?;
        let (id, kind) = (self.textures.value(index).texture.id(), self.textures.value(index).sampler);
        Ok((id, self.sampler(gpu, kind)?))
    }

    /// What draw `d` binds to the fragment shader: its kind, its maps
    /// (texture and sampler) and its material. A texture that cannot be
    /// made gives `Kind::Plain` (and a warning, once).
    fn binding(&mut self, gpu: &Gpu, d: &Draw3d) -> (Kind, [(Id, Id); MATERIAL_MAPS], MaterialUniforms) {
        let mut maps = [(NIL, NIL); MATERIAL_MAPS];
        let made = if let Some(material) = d.material() {
            let white = self.white.clone();
            let mut result = Ok(Kind::Material);
            for (slot, map) in maps.iter_mut().zip(material.maps()) {
                match self.texture(gpu, map.unwrap_or(&white)) {
                    Ok(t) => *slot = t,
                    Err(e) => {
                        result = Err(("material", e));
                        break;
                    }
                }
            }
            result
        } else if let Some(texture) = d.base_texture() {
            self.texture(gpu, texture).map(|t| {
                maps[0] = t;
                Kind::Textured
            }).map_err(|e| ("texture", e))
        } else {
            Ok(Kind::Plain)
        };
        match made {
            Ok(Kind::Material) => {
                let material = d.material().expect("a draw with a material");
                let index = self.materials.get(material, (), || Ok::<MaterialUniforms, ()>(MaterialUniforms::new(material))).expect("made without an error");
                (Kind::Material, maps, *self.materials.value(index))
            }
            Ok(kind) => (kind, maps, MaterialUniforms::default()),
            Err((what, e)) => {
                if !self.warned {
                    self.warned = true;
                    eprintln!("[metal] a 3D draw's {what} cannot be made ({e}); it is drawn in its plain color");
                }
                (Kind::Plain, maps, MaterialUniforms::default())
            }
        }
    }

    /// Call once per frame that draws scenes: frees meshes the app dropped
    /// and images no scene used lately.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        // dropping a buffer frees it once no frame in flight uses it
        self.meshes.begin_frame(FRAMES_IN_FLIGHT, |_| {});
        // materials first: they hold their maps
        self.materials.begin_frame(FRAMES_IN_FLIGHT, |_| {});
        self.textures.begin_frame(FRAMES_IN_FLIGHT, |_| {});
        let frame = self.frame;
        self.images.retain(|i| frame - i.last_used <= KEEP_IMAGES);
    }

    /// Index of the multisampled images for a target of this size.
    fn images(&mut self, gpu: &Gpu, width: u32, height: u32) -> Result<usize, Error> {
        let index = match self.images.iter().position(|i| i.size == (width, height)) {
            Some(index) => index,
            None => {
                let color = gpu.texture(TARGET_FORMAT, width, height, USAGE_RENDER_TARGET, SAMPLES, Some(IMAGE_STORAGE))?;
                let depth = gpu.texture(FORMAT_DEPTH32, width, height, USAGE_RENDER_TARGET, SAMPLES, Some(IMAGE_STORAGE))?;
                self.images.push(Images { size: (width, height), color, depth, last_used: 0 });
                self.images.len() - 1
            }
        };
        self.images[index].last_used = self.frame;
        Ok(index)
    }

    /// Record the pass that draws `scene` into the target of `pass`.
    /// `begin_frame` must have been called for this frame.
    pub fn draw(&mut self, gpu: &Gpu, pass: &TargetPass, scene: &Scene3d) -> Result<(), Error> {
        // MTLCullMode, MTLWinding, MTLIndexType
        const CULL_NONE: usize = 0;
        const CULL_FRONT: usize = 1;
        const CULL_BACK: usize = 2;
        const COUNTER_CLOCKWISE: usize = 1;
        const INDEX_UINT32: usize = 1;
        let images = self.images(gpu, pass.width, pass.height)?;
        let (color, depth) = (self.images[images].color.id(), self.images[images].depth.id());
        unsafe {
            // The samples are averaged into the target's texture at the end
            // of the pass; the multisampled images themselves are not kept.
            let descriptor = mtl::color_pass(color, Some(premultiplied_rgba(scene.clear).into()), Some(pass.texture));
            let depth_attachment = msg![Id: descriptor, "depthAttachment"];
            msg![(): depth_attachment, "setTexture:", depth => Id];
            msg![(): depth_attachment, "setLoadAction:", LOAD_CLEAR => usize];
            msg![(): depth_attachment, "setStoreAction:", STORE_DONT_CARE => usize];
            msg![(): depth_attachment, "setClearDepth:", 1.0 => f64]; // far
            let encoder = msg![Id: pass.command_buffer, "renderCommandEncoderWithDescriptor:", descriptor => Id];
            if encoder.is_null() {
                return Err(Error::Metal { call: "renderCommandEncoderWithDescriptor", message: String::new() });
            }
            // Front faces are counter-clockwise with y up, and Metal's clip
            // space has y up too: they are counter-clockwise on the screen.
            msg![(): encoder, "setFrontFacingWinding:", COUNTER_CLOCKWISE => usize];
            // what is bound now: the mesh, the states, the pipeline and the maps
            let (mut bound, mut state): (usize, Option<MeshState>) = (usize::MAX, None);
            let (mut bound_pipeline, mut bound_maps) = (NIL, None);
            for d in scene.draws.iter().filter(|d| d.index_count() > 0) {
                let (kind, maps, material) = self.binding(gpu, d);
                let pipeline = match self.pipeline(gpu, kind) {
                    Ok(p) => p,
                    Err(e) => {
                        msg![(): encoder, "endEncoding"];
                        return Err(e);
                    }
                };
                if bound_pipeline != pipeline {
                    msg![(): encoder, "setRenderPipelineState:", pipeline => Id];
                    bound_pipeline = pipeline;
                }
                if kind != Kind::Plain && bound_maps != Some(maps) {
                    let count = if kind == Kind::Material { MATERIAL_MAPS } else { 1 };
                    for (i, (texture, sampler)) in maps.iter().enumerate().take(count) {
                        msg![(): encoder, "setFragmentTexture:atIndex:", *texture => Id, i => usize];
                        msg![(): encoder, "setFragmentSamplerState:atIndex:", *sampler => Id, i => usize];
                    }
                    bound_maps = Some(maps);
                }
                let uploaded = self.meshes.get(&d.mesh, d.style.primitive.kind(), |vertices, indices| {
                    let mut buffer = gpu.buffer(vertices.len() + indices.len())?;
                    buffer.write(0, vertices);
                    buffer.write(vertices.len(), indices);
                    Ok(buffer)
                });
                let index = match uploaded {
                    Ok(index) => index,
                    Err(e) => {
                        msg![(): encoder, "endEncoding"];
                        return Err(e);
                    }
                };
                let mesh = self.meshes.mesh(index);
                let wanted = d.style.state();
                if state != Some(wanted) {
                    let cull = match wanted.cull {
                        Cull::None => CULL_NONE,
                        Cull::Back => CULL_BACK,
                        Cull::Front => CULL_FRONT,
                    };
                    msg![(): encoder, "setCullMode:", cull => usize];
                    msg![(): encoder, "setDepthStencilState:", self.depth_states[wanted.depth_index()].id() => Id];
                    state = Some(wanted);
                }
                if bound != index {
                    msg![(): encoder, "setVertexBuffer:offset:atIndex:", mesh.buffer.id() => Id, 0 => usize, 0 => usize];
                    bound = index;
                }
                let push = MeshPush::new(scene, d, (pass.width, pass.height));
                msg![(): encoder, "setVertexBytes:length:atIndex:", (&raw const push).cast() => *const c_void, size_of::<MeshPush>() => usize, 1 => usize];
                if kind == Kind::Material {
                    // buffers 0 and 1 of mesh3d_material_fragment
                    msg![(): encoder, "setFragmentBytes:length:atIndex:", (&raw const push).cast() => *const c_void, size_of::<MeshPush>() => usize, 0 => usize];
                    msg![(): encoder, "setFragmentBytes:length:atIndex:", (&raw const material).cast() => *const c_void, size_of::<MaterialUniforms>() => usize, 1 => usize];
                }
                msg![(): encoder, "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:",
                    TRIANGLES => usize, mesh.index_count as usize => usize, INDEX_UINT32 => usize, mesh.buffer.id() => Id, mesh.index_offset => usize];
            }
            msg![(): encoder, "endEncoding"];
        }
        Ok(())
    }
}
