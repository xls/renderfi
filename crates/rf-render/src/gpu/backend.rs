//! What every GPU backend needs besides the frame, and that does not touch a
//! GPU API: the numbers of a frame, which pipeline a batch uses, colors, the
//! bookkeeping of render targets, and the data of the built-in 3D pipeline.
//!
//! A backend (rf-vulkan, rf-metal) keeps only the calls into its API.

use super::{Batch, BuildStats, TargetRenderer};
use crate::scene3d::{Draw3d, Scene3d};
use crate::soft3d::{Mat4, Mesh, local_light, mat_mul};
use std::collections::HashMap;
use std::sync::Arc;

/// Numbers of the last frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// The CPU work of `rf-render::gpu` (batching, new sprites).
    pub build: BuildStats,
    /// Draw calls.
    pub draws: usize,
    /// Bytes of instance and clip data uploaded (every frame).
    pub buffer_bytes: usize,
    /// Bytes of atlas texels uploaded (0 in a steady frame).
    pub atlas_bytes: usize,
    /// Render targets filled by a scene or a custom renderer in this frame
    /// (0 when no shown target was dirty).
    pub target_fills: usize,
    /// CPU time to upload buffers and atlas regions and to record the draw
    /// calls, without `build.micros`.
    pub record_micros: u128,
    /// CPU time of the submit call.
    pub submit_micros: u128,
    /// Offscreen only: time from submit until the GPU finished the frame
    /// (includes `submit_micros`).
    pub gpu_micros: u128,
    /// Offscreen only: time to copy the pixels into the `Surface`.
    pub readback_micros: u128,
}

/// What a batch needs from its pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineKind {
    /// Nearly everything: the plain fragment shader and blend.
    Plain,
    /// The fragment shader built with `TRANSFORMS`.
    Transforms,
    /// The blend per color channel, for LCD text.
    Lcd,
}

impl PipelineKind {
    /// The kinds a backend makes only when a frame first needs them.
    pub const LAZY: [PipelineKind; 2] = [PipelineKind::Transforms, PipelineKind::Lcd];

    /// The builder never sets `lcd` and `transformed` on one batch.
    pub fn of(batch: &Batch) -> PipelineKind {
        match (batch.lcd, batch.transformed) {
            (true, _) => PipelineKind::Lcd,
            (false, true) => PipelineKind::Transforms,
            (false, false) => PipelineKind::Plain,
        }
    }
}

/// A straight alpha 0xAARRGGBB color as r g b a in 0..1.
pub fn straight_rgba(color: u32) -> [f32; 4] {
    let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    [channel(16), channel(8), channel(0), channel(24)]
}

/// A straight alpha 0xAARRGGBB color as premultiplied r g b a in 0..1: what
/// a target is cleared to.
pub fn premultiplied_rgba(color: u32) -> [f32; 4] {
    let [r, g, b, a] = straight_rgba(color);
    [r * a, g * a, b * a, a]
}

// ---- render targets -----------------------------------------------------------

/// How a render target gets its content when it is dirty. `P` is the
/// backend's pass type (see `RenderTargets::Pass`).
#[derive(Default)]
pub enum TargetFill<P> {
    /// Only by `render_to_target`.
    #[default]
    None,
    Scene(Scene3d),
    Custom(TargetRenderer<P>),
}

/// One render target. `T` is what the backend keeps for its texture.
pub struct TargetState<T, P> {
    /// `None` until a size is known.
    pub texture: Option<T>,
    pub width: u32,
    pub height: u32,
    /// The texture has content the UI can show.
    pub ready: bool,
    pub dirty: bool,
    pub fill: TargetFill<P>,
}

impl<T, P> Default for TargetState<T, P> {
    fn default() -> Self {
        TargetState { texture: None, width: 0, height: 0, ready: false, dirty: false, fill: TargetFill::None }
    }
}

impl<T, P> TargetState<T, P> {
    /// A scene or a custom renderer must draw before the target is shown.
    pub fn needs_fill(&self) -> bool {
        self.dirty && !matches!(self.fill, TargetFill::None)
    }

    /// The target was drawn.
    pub fn filled(&mut self) {
        (self.ready, self.dirty) = (true, false);
    }
}

/// The render targets of a backend by name, with the rules of
/// `RenderTargets` that are the same for every API.
pub struct TargetTable<T, P> {
    pub map: HashMap<String, TargetState<T, P>>,
}

impl<T, P> Default for TargetTable<T, P> {
    fn default() -> Self {
        TargetTable { map: HashMap::new() }
    }
}

impl<T, P> TargetTable<T, P> {
    /// The target has a texture of this size: `create_target` has nothing to do.
    pub fn has_size(&self, name: &str, width: u32, height: u32) -> bool {
        self.map.get(name).is_some_and(|t| t.texture.is_some() && (t.width, t.height) == (width, height))
    }

    /// The target `name`, made empty when it is new.
    pub fn entry(&mut self, name: &str) -> &mut TargetState<T, P> {
        if !self.map.contains_key(name) {
            self.map.insert(name.to_string(), TargetState::default());
        }
        self.map.get_mut(name).expect("just added")
    }

    /// Give the target a new texture: its content is lost and it is dirty.
    /// Returns the old texture for the backend to free.
    pub fn set_texture(&mut self, name: &str, texture: T, width: u32, height: u32) -> Option<T> {
        let target = self.entry(name);
        let old = target.texture.replace(texture);
        (target.width, target.height, target.ready, target.dirty) = (width, height, false, true);
        old
    }

    pub fn size(&self, name: &str) -> Option<(u32, u32)> {
        self.map.get(name).filter(|t| t.texture.is_some()).map(|t| (t.width, t.height))
    }

    pub fn mark_dirty(&mut self, name: &str) {
        if let Some(target) = self.map.get_mut(name) {
            target.dirty = true;
        }
    }

    /// Set how the target is filled (the target may get its texture later).
    pub fn set_fill(&mut self, name: &str, fill: TargetFill<P>) {
        let target = self.entry(name);
        (target.fill, target.dirty) = (fill, true);
    }

    /// The size the shared 3D images need for this frame: the largest of
    /// the dirty scene targets among `shown`, if there is one.
    pub fn scene_size<'a>(&self, shown: impl Iterator<Item = &'a str>) -> Option<(u32, u32)> {
        let mut size = None::<(u32, u32)>;
        for target in shown.filter_map(|name| self.map.get(name)) {
            if target.dirty && matches!(target.fill, TargetFill::Scene(_)) {
                let (w, h) = size.unwrap_or((0, 0));
                size = Some((w.max(target.width), h.max(target.height)));
            }
        }
        size
    }
}

// ---- the built-in 3D pipeline ---------------------------------------------------

/// Bytes of one vertex of the 3D pipeline: position and normal, three floats each.
pub const MESH_VERTEX_SIZE: usize = 24;

/// The vertices of `mesh` as the 3D shaders read them: position then normal.
pub fn mesh_vertices(mesh: &Mesh) -> Vec<f32> {
    let mut vertices = Vec::with_capacity(mesh.positions.len() * 6);
    for (i, p) in mesh.positions.iter().enumerate() {
        vertices.extend_from_slice(p);
        vertices.extend_from_slice(mesh.normals.get(i).unwrap_or(&[0.0; 3]));
    }
    vertices
}

/// What changes per draw call of the 3D pipeline (the push constants of
/// shaders/mesh3d.vert, the uniforms of the other shader languages).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MeshPush {
    /// Model to clip space: y up, depth 0..1.
    pub mvp: Mat4,
    /// Straight alpha r g b a.
    pub color: [f32; 4],
    /// xyz: the light's direction in model space; w: 1 = lit, 0 = unlit.
    pub light: [f32; 4],
}

impl MeshPush {
    pub fn new(view_projection: &Mat4, draw: &Draw3d, light: [f32; 3]) -> MeshPush {
        let [x, y, z] = local_light(&draw.model, light);
        MeshPush { mvp: mat_mul(view_projection, &draw.model), color: straight_rgba(draw.color), light: [x, y, z, if draw.lit { 1.0 } else { 0.0 }] }
    }
}

/// A mesh on the GPU: `buffer` holds the vertices, then the indices.
pub struct CachedMesh<B> {
    mesh: Arc<Mesh>,
    pub buffer: B,
    /// Where the indices start in the buffer, in bytes.
    pub index_offset: usize,
    /// The frame (of the cache) that drew it last.
    last_used: u64,
}

/// The meshes a backend has uploaded. A mesh is uploaded once and found
/// again by its `Arc` pointer; it is freed some frames after the app
/// dropped it.
pub struct MeshCache<B> {
    meshes: Vec<CachedMesh<B>>,
    /// Counts the frames that draw scenes.
    frame: u64,
}

impl<B> Default for MeshCache<B> {
    fn default() -> Self {
        MeshCache { meshes: Vec::new(), frame: 0 }
    }
}

impl<B> MeshCache<B> {
    /// Call once per frame that draws scenes. Frees (with `free`) every mesh
    /// that only this cache holds and that was not drawn for more than
    /// `in_flight + 1` frames: the GPU is done with it.
    pub fn begin_frame(&mut self, in_flight: usize, mut free: impl FnMut(&mut B)) {
        self.frame += 1;
        let frame = self.frame;
        self.meshes.retain_mut(|m| {
            let keep = Arc::strong_count(&m.mesh) > 1 || frame - m.last_used <= in_flight as u64 + 1;
            if !keep {
                free(&mut m.buffer);
            }
            keep
        });
    }

    /// Index of the GPU copy of `mesh`. A new mesh is uploaded with
    /// `upload(vertices, indices)`, which makes one buffer with both.
    pub fn get<E>(&mut self, mesh: &Arc<Mesh>, upload: impl FnOnce(&[u8], &[u8]) -> Result<B, E>) -> Result<usize, E> {
        if let Some(i) = self.meshes.iter().position(|m| Arc::ptr_eq(&m.mesh, mesh)) {
            self.meshes[i].last_used = self.frame;
            return Ok(i);
        }
        let vertices = mesh_vertices(mesh);
        let (vertices, indices) = (super::as_bytes(&vertices), super::as_bytes(&mesh.indices));
        let buffer = upload(vertices, indices)?;
        self.meshes.push(CachedMesh { mesh: mesh.clone(), buffer, index_offset: vertices.len(), last_used: self.frame });
        Ok(self.meshes.len() - 1)
    }

    pub fn mesh(&self, index: usize) -> &CachedMesh<B> {
        &self.meshes[index]
    }

    /// Take every mesh out, for the backend to free.
    pub fn drain(&mut self) -> impl Iterator<Item = B> + '_ {
        self.meshes.drain(..).map(|m| m.buffer)
    }
}
