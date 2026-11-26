//! The parts of the built-in 3D pipeline that are the same for every GPU
//! backend: the per-draw constants, the vertex data of a mesh, and the cache
//! of uploaded meshes.
//!
//! A backend adds its pipeline, its multisampled images and the draw calls.
//! The shaders are `shaders/mesh3d.*` (GLSL) and `shaders/hlsl/mesh3d.*`.

use super::backend::{FRAMES_IN_FLIGHT, rgba};
use super::as_bytes;
use crate::scene3d::{Draw3d, Scene3d};
use crate::soft3d::{Mat4, Mesh, local_light, mat_mul};
use std::sync::Arc;

/// Samples per pixel of the 3D pipeline.
pub const MESH_SAMPLES: u32 = 4;
/// Bytes of one vertex: position and normal, three floats each.
pub const MESH_VERTEX_SIZE: usize = 24;

/// The constants of one draw call: the push constants (root constants,
/// uniforms) of the mesh vertex shader. 96 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshConstants {
    /// Model to clip space: y up, depth 0..1. Column after column.
    pub mvp: Mat4,
    /// Straight alpha r, g, b, a.
    pub color: [f32; 4],
    /// xyz: light direction in model space; w: 1 = lit, 0 = unlit.
    pub light: [f32; 4],
}

impl MeshConstants {
    /// `view_projection` is `scene.projection * scene.view`
    /// ([`view_projection`]).
    pub fn new(view_projection: &Mat4, scene: &Scene3d, draw: &Draw3d) -> MeshConstants {
        let [x, y, z] = local_light(&draw.model, scene.light);
        MeshConstants { mvp: mat_mul(view_projection, &draw.model), color: rgba(draw.color), light: [x, y, z, if draw.lit { 1.0 } else { 0.0 }] }
    }

    pub fn as_bytes(&self) -> &[u8] {
        as_bytes(std::slice::from_ref(self))
    }
}

/// World to clip space of a scene.
pub fn view_projection(scene: &Scene3d) -> Mat4 {
    mat_mul(&scene.projection, &scene.view)
}

/// The draw calls of a scene that draw something.
pub fn mesh_draws(scene: &Scene3d) -> impl Iterator<Item = &Draw3d> {
    scene.draws.iter().filter(|d| !d.mesh.indices.is_empty())
}

/// The vertex buffer of a mesh: position then normal for each vertex
/// ([`MESH_VERTEX_SIZE`] bytes each). A missing normal is zero.
pub fn mesh_vertices(mesh: &Mesh) -> Vec<f32> {
    let mut vertices = Vec::with_capacity(mesh.positions.len() * 6);
    for (i, p) in mesh.positions.iter().enumerate() {
        vertices.extend_from_slice(p);
        vertices.extend_from_slice(mesh.normals.get(i).unwrap_or(&[0.0; 3]));
    }
    vertices
}

/// The size the shared multisampled images must grow to so a
/// `width x height` target fits, or `None` when they are large enough.
pub fn grown_size(size: (u32, u32), width: u32, height: u32) -> Option<(u32, u32)> {
    (width > size.0 || height > size.1).then(|| (width.max(size.0), height.max(size.1)))
}

struct CachedMesh<B> {
    mesh: Arc<Mesh>,
    buffer: B,
    /// The frame count when it was last drawn.
    last_used: u64,
}

/// Meshes on the GPU. A mesh is uploaded once and found again by its `Arc`
/// pointer. It is freed some frames after the app dropped it. `B` is the
/// backend's buffer for one mesh.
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
    /// Call once per frame that draws scenes, before it is recorded. `free`
    /// gets the buffers of meshes only this cache still holds and that were
    /// not drawn for longer than a frame can be in flight: the GPU is done
    /// with them.
    pub fn begin_frame(&mut self, mut free: impl FnMut(B)) {
        self.frame += 1;
        let frame = self.frame;
        let mut i = 0;
        while i < self.meshes.len() {
            let m = &self.meshes[i];
            if Arc::strong_count(&m.mesh) > 1 || frame - m.last_used <= FRAMES_IN_FLIGHT as u64 + 1 {
                i += 1;
            } else {
                free(self.meshes.swap_remove(i).buffer);
            }
        }
    }

    /// Index of the GPU copy of `mesh`. A new mesh is uploaded by `upload`,
    /// which gets the bytes of the vertices and of the 32 bit indices.
    pub fn get<E>(&mut self, mesh: &Arc<Mesh>, upload: impl FnOnce(&[u8], &[u8]) -> Result<B, E>) -> Result<usize, E> {
        if let Some(i) = self.meshes.iter().position(|m| Arc::ptr_eq(&m.mesh, mesh)) {
            self.meshes[i].last_used = self.frame;
            return Ok(i);
        }
        let vertices = mesh_vertices(mesh);
        let buffer = upload(as_bytes(&vertices), as_bytes(&mesh.indices))?;
        self.meshes.push(CachedMesh { mesh: mesh.clone(), buffer, last_used: self.frame });
        Ok(self.meshes.len() - 1)
    }

    /// The buffer of the mesh at an index [`get`](Self::get) gave in this frame.
    pub fn buffer(&self, index: usize) -> &B {
        &self.meshes[index].buffer
    }

    /// Forget all meshes and give their buffers back, to free them.
    pub fn drain(&mut self) -> impl Iterator<Item = B> + '_ {
        self.meshes.drain(..).map(|m| m.buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soft3d::IDENTITY4;

    #[test]
    fn a_mesh_is_uploaded_once_and_freed_after_the_app_dropped_it() {
        let mut cache = MeshCache::<usize>::default();
        let mesh = Arc::new(Mesh::cube(1.0));
        let mut uploads = 0;
        let mut freed = Vec::new();
        for _ in 0..3 {
            cache.begin_frame(|b| freed.push(b));
            let i = cache
                .get(&mesh, |vertices, indices| {
                    uploads += 1;
                    assert_eq!(vertices.len(), mesh.positions.len() * MESH_VERTEX_SIZE);
                    assert_eq!(indices.len(), mesh.indices.len() * 4);
                    Ok::<usize, ()>(vertices.len())
                })
                .unwrap();
            assert_eq!(*cache.buffer(i), mesh.positions.len() * MESH_VERTEX_SIZE);
        }
        assert_eq!(uploads, 1);
        drop(mesh);
        // still kept while a frame that drew it can be in flight
        for _ in 0..FRAMES_IN_FLIGHT + 1 {
            cache.begin_frame(|b| freed.push(b));
        }
        assert!(freed.is_empty());
        cache.begin_frame(|b| freed.push(b));
        assert_eq!(freed.len(), 1);
    }

    #[test]
    fn constants_and_sizes() {
        let mut scene = Scene3d::default();
        let mesh = Arc::new(Mesh::cube(1.0));
        scene.unlit(&mesh, IDENTITY4, 0x80FF_0000);
        scene.lit(&Arc::new(Mesh { positions: vec![], normals: vec![], indices: vec![] }), IDENTITY4, 0);
        let draws: Vec<_> = mesh_draws(&scene).collect();
        assert_eq!(draws.len(), 1, "a mesh without indices draws nothing");
        let c = MeshConstants::new(&view_projection(&scene), &scene, draws[0]);
        assert_eq!((c.mvp, c.color[0], c.color[3], c.light[3]), (IDENTITY4, 1.0, 128.0 / 255.0, 0.0));
        assert_eq!(c.as_bytes().len(), 96);
        assert_eq!(grown_size((0, 0), 10, 20), Some((10, 20)));
        assert_eq!(grown_size((10, 20), 10, 5), None);
        assert_eq!(grown_size((10, 20), 30, 5), Some((30, 20)));
    }
}
