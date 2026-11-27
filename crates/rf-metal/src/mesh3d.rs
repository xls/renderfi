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
//! - One pipeline draws everything. Culling is set per draw; the depth
//!   test and depth writes are four depth states (`MeshState::depth_index`).
//! - Per draw call only 128 bytes change (`rf_render::mesh3d::MeshPush`).
//!
//! The shaders are in `shaders/msl/mesh3d.metal`.

use crate::mtl::{self, Buffer, Error, FORMAT_DEPTH32, Gpu, LOAD_CLEAR, STORE_DONT_CARE, TRIANGLES, USAGE_RENDER_TARGET, made};
use rf_objc::{Id, NIL, Obj, class, msg};
use crate::shaders::{self, Library, PipelineInfo};
use crate::targets::TargetPass;
use crate::TARGET_FORMAT;
use rf_render::gpu::{FRAMES_IN_FLIGHT, MeshCache, MeshPush, MeshState, premultiplied_rgba};
use rf_render::scene3d::{Cull, Scene3d};
use std::ffi::c_void;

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

pub struct Mesh3d {
    pipeline: Obj,
    /// By `MeshState::depth_index`: the depth test on or off, depth
    /// written or not.
    depth_states: [Obj; 4],
    images: Vec<Images>,
    meshes: MeshCache<Buffer>,
    /// Counts the frames that draw scenes.
    frame: u64,
}

impl Mesh3d {
    pub fn new(gpu: &Gpu) -> Result<Mesh3d, Error> {
        let library = shaders::library(gpu, Library::Mesh3d)?;
        let info = PipelineInfo {
            library: &library,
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
        Ok(Mesh3d { pipeline, depth_states, images: Vec::new(), meshes: MeshCache::default(), frame: 0 })
    }

    /// Call once per frame that draws scenes: frees meshes the app dropped
    /// and images no scene used lately.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        // dropping a buffer frees it once no frame in flight uses it
        self.meshes.begin_frame(FRAMES_IN_FLIGHT, |_| {});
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
            msg![(): encoder, "setRenderPipelineState:", self.pipeline.id() => Id];
            // Front faces are counter-clockwise with y up, and Metal's clip
            // space has y up too: they are counter-clockwise on the screen.
            msg![(): encoder, "setFrontFacingWinding:", COUNTER_CLOCKWISE => usize];
            // what is bound now: the mesh and the states
            let (mut bound, mut state): (usize, Option<MeshState>) = (usize::MAX, None);
            for d in scene.draws.iter().filter(|d| d.index_count() > 0) {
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
                msg![(): encoder, "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:",
                    TRIANGLES => usize, mesh.index_count as usize => usize, INDEX_UINT32 => usize, mesh.buffer.id() => Id, mesh.index_offset => usize];
            }
            msg![(): encoder, "endEncoding"];
        }
        Ok(())
    }
}
