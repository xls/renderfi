//! The data model of the modeler example app.
//!
//! This crate has no dependencies and knows nothing about windows or GPUs.
//! The app holds a [`Scene`], edits its meshes with the [`tools`], and turns
//! them into plain buffers to draw.
//!
//! # Design
//!
//! - [`math`]: `Vec3`, `Quat`, `Mat4` (column-major), `Transform`, `Ray`,
//!   `Aabb`. Right-handed, y up, radians.
//! - [`polymesh`]: [`PolyMesh`], a polygon mesh with n-gon faces. It stores
//!   positions and per-face vertex lists; UVs are optional and stored per
//!   face corner. Edges are derived from the faces and cached. All element
//!   ids are `u32` indices.
//! - [`primitives`]: cube, plane, grid, sphere, cylinder, torus.
//! - [`select`]: [`Selection`], three bit sets (vertices, edges, faces).
//! - [`tools`]: the edit operations (extrude, inset, loop cut, bevel, merge,
//!   delete, subdivide, ...). Each tool is a function that takes the mesh and
//!   the selection and returns the new selection, or an error text. A tool
//!   does not panic on a stale selection.
//! - [`render`]: [`TriBuffers`], triangles with normals and UVs, ready for a
//!   vertex buffer.
//! - [`bvh`]: [`Bvh`], a tree over the triangles for fast ray casts.
//! - [`pick`]: picking of vertices, edges, faces and objects from screen
//!   positions. It takes plain matrices, so it runs without a window.
//! - [`scene`]: [`Scene`], the object tree with transforms, materials and
//!   textures, and a text file format. Meshes and textures sit behind `Arc`,
//!   so a clone of a scene is cheap (the app's undo keeps whole scenes).
//! - [`material`]: [`Material`], the glTF metallic-roughness model with
//!   its texture maps; a scene keeps a list of them.
//! - [`animation`]: [`Animation`]s (keys on properties of objects and
//!   materials) and [`Skin`]s (joints that bend a mesh).
//! - [`obj`], [`gltf`] and [`gltf_export`]: file import and export.
//!
//! # Conventions
//!
//! - Faces are counter-clockwise seen from the front; the normal points at
//!   the viewer.
//! - UV (0, 0) is the top left of the image (as in glTF).
//! - Meshes are in object space. A model matrix takes them to world space.
//! - Screen positions are in pixels, origin top left, y down.
//!
//! # Example
//!
//! ```
//! use mesh::{Selection, primitives, tools};
//! use mesh::math::{Mat4, Vec3};
//!
//! let mut cube = primitives::cube(2.0);
//! // Extrude the top face and move it up.
//! let top = Selection::from_faces(&cube, [4]);
//! let moved = tools::extrude_faces(&mut cube, &top).unwrap();
//! let verts = moved.verts.to_vec();
//! tools::transform_verts(&mut cube, &verts, &Mat4::translation(Vec3::Y));
//! assert_eq!(cube.face_count(), 10);
//! ```

pub mod animation;
pub mod bvh;
pub mod gltf;
pub mod gltf_export;
mod json;
pub mod material;
pub mod math;
pub mod obj;
pub mod pick;
pub mod polymesh;
pub mod primitives;
pub mod render;
pub mod sample;
pub mod scene;
pub mod select;
pub mod tools;
mod util;

pub use bvh::{Bvh, Hit};
pub use math::{Aabb, Mat4, Quat, Ray, Transform, Vec3};
pub use pick::{Pick, PickTarget, View};
pub use polymesh::{MeshReport, PolyMesh, Stats};
pub use render::{Normals, TriBuffers};
pub use animation::{Animation, Channel, Key, Skin, SkinBinding, SkinWeights};
pub use material::{AlphaMode, MapSlot, Material, Sampler, TexRef, UvTransform, Wrap};
pub use scene::{Object, ObjectId, Scene, Texture};
pub use select::{BitSet, SelectMode, Selection};

#[cfg(test)]
pub(crate) mod testutil {
    use crate::polymesh::PolyMesh;

    /// Asserts a closed surface with consistent normals, the given Euler
    /// characteristic (2 for a ball shape, 0 for a ring) and valid data.
    #[track_caller]
    pub fn assert_closed(mesh: &PolyMesh, euler: i64) {
        let report = mesh.validate().expect("valid mesh");
        assert!(report.is_closed_manifold(), "{report:?}");
        assert_eq!(mesh.euler_characteristic(), euler, "V - E + F");
    }
}
