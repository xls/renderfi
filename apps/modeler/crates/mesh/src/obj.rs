//! Wavefront OBJ import and export.
//!
//! OBJ puts UV (0, 0) at the bottom left of the image; this crate uses the
//! top left. So `v` of every UV is flipped (`1 - v`) on the way in and out.

use crate::material::Material;
use crate::math::Vec3;
use crate::polymesh::PolyMesh;
use crate::scene::{Object, Scene};
use std::fmt::Write as _;

/// One `o` or `g` block while it is read. Faces hold indices into the
/// vertex and UV lists of the whole file.
#[derive(Default)]
struct Group {
    name: String,
    material: String,
    /// All face corners in one list: (vertex, UV or `u32::MAX`).
    corners: Vec<(u32, u32)>,
    /// Where each face ends in `corners`.
    face_ends: Vec<usize>,
}

impl Group {
    /// Turns the block into an object. The vertices keep the order of the
    /// file; only the ones this block uses are taken.
    fn finish(self, positions: &[Vec3], uvs: &[[f32; 2]], scene: &mut Scene) {
        if self.face_ends.is_empty() {
            return;
        }
        let mut used: Vec<u32> = self.corners.iter().map(|c| c.0).collect();
        used.sort_unstable();
        used.dedup();
        let has_uvs = self.corners.iter().any(|c| c.1 != u32::MAX);
        let mut mesh = if has_uvs {
            PolyMesh::with_uvs()
        } else {
            PolyMesh::new()
        };
        for &v in &used {
            mesh.add_vertex(positions[v as usize]);
        }
        let (mut verts, mut face_uvs): (Vec<u32>, Vec<[f32; 2]>) = (Vec::new(), Vec::new());
        let mut start = 0;
        for &end in &self.face_ends {
            verts.clear();
            face_uvs.clear();
            for &(v, t) in &self.corners[start..end] {
                // The place of `v` in the sorted list is its new index.
                verts.push(used.binary_search(&v).unwrap_or(0) as u32);
                face_uvs.push(
                    uvs.get(t as usize)
                        .map_or([0.0; 2], |uv| [uv[0], 1.0 - uv[1]]),
                );
            }
            start = end;
            mesh.push_face(&verts, &face_uvs);
        }
        let name = if self.name.is_empty() {
            "object".to_string()
        } else {
            self.name
        };
        let mut object = Object::with_mesh(name, mesh);
        // one scene material per `usemtl` name
        if !self.material.is_empty() {
            let found = scene.materials.iter().position(|m| m.name == self.material);
            object.material = Some(found.unwrap_or_else(|| scene.add_material(Material::named(self.material))));
        }
        scene.add(object, None);
    }
}

/// Turns an OBJ index (1-based, or negative to count from the end) into a
/// 0-based index below `len`.
fn resolve(text: &str, len: usize) -> Option<u32> {
    let i: i64 = text.parse().ok()?;
    let index = if i > 0 { i - 1 } else { len as i64 + i };
    (index >= 0 && (index as usize) < len && i != 0).then_some(index as u32)
}

/// Reads an OBJ file into a scene with one object per `o` or `g` block
/// (blocks without faces are dropped). All objects are roots with an
/// identity transform.
///
/// - Faces may be n-gons; negative indices work.
/// - `vt` gives per-corner UVs; `vn` is ignored (normals come from the
///   faces).
/// - `usemtl` is kept as `Material::name`: the one in effect at the first
///   face of each block. `mtllib` files are not read.
/// - Lines that are not understood are skipped. A face with a bad index or
///   fewer than three different vertices is skipped.
///
/// The only error is a file without any face.
pub fn import_obj(text: &str) -> Result<Scene, String> {
    let mut scene = Scene::new();
    let mut positions: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut group = Group::default();
    // The material of the last `usemtl` line. It stays in effect over `g`
    // lines; an `o` line starts without a material.
    let mut material = String::new();
    let mut face: Vec<(u32, u32)> = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let mut numbers = rest
            .split_ascii_whitespace()
            .map(|t| t.parse::<f32>().unwrap_or(0.0));
        let mut number = || numbers.next().unwrap_or(0.0);
        match key {
            "v" => positions.push(Vec3::new(number(), number(), number())),
            "vt" => uvs.push([number(), number()]),
            "o" | "g" => {
                std::mem::take(&mut group).finish(&positions, &uvs, &mut scene);
                group.name = rest.to_string();
                if key == "o" {
                    material.clear();
                }
            }
            "usemtl" => material = rest.to_string(),
            "f" => {
                face.clear();
                let complete = rest.split_ascii_whitespace().all(|corner| {
                    let mut parts = corner.split('/');
                    let v = parts.next().and_then(|t| resolve(t, positions.len()));
                    let t = parts.next().and_then(|t| resolve(t, uvs.len()));
                    v.map(|v| face.push((v, t.unwrap_or(u32::MAX)))).is_some()
                });
                // Drop repeated neighbours (also last against first); a
                // vertex that still comes twice makes the face unusable.
                face.dedup_by_key(|c| c.0);
                while face.len() > 1 && face[0].0 == face[face.len() - 1].0 {
                    face.pop();
                }
                let repeats = face
                    .iter()
                    .enumerate()
                    .any(|(i, c)| face[..i].iter().any(|d| d.0 == c.0));
                if complete && face.len() >= 3 && !repeats {
                    if group.face_ends.is_empty() {
                        group.material.clone_from(&material);
                    }
                    group.corners.extend_from_slice(&face);
                    group.face_ends.push(group.corners.len());
                }
            }
            _ => {}
        }
    }
    group.finish(&positions, &uvs, &mut scene);
    if scene.is_empty() {
        return Err("the OBJ file has no faces".to_string());
    }
    Ok(scene)
}

/// Writes every object that has a mesh, in tree order, as one `o` block.
///
/// With `world_space`, vertices are written in world space (the object
/// transforms are applied; a mirrored object gets its faces turned so the
/// normals stay outward). Without it, vertices are written as stored and
/// the transforms are lost.
///
/// UVs are written when the mesh has them. The tree, colours and textures
/// are not written; the material name goes out as `usemtl`.
pub fn export_obj(scene: &Scene, world_space: bool) -> String {
    let mut out = String::from("# modeler OBJ export\n");
    let one_line = |s: &str| s.replace(['\n', '\r'], " ");
    // OBJ indices count over the whole file, from 1.
    let (mut v0, mut t0) = (1usize, 1usize);
    for (id, world) in scene.world_matrices() {
        let Some(object) = scene.get(id) else {
            continue;
        };
        let Some(mesh) = &object.mesh else { continue };
        let _ = writeln!(out, "o {}", one_line(&object.name));
        let material = &scene.material(object.material).name;
        if !material.is_empty() {
            let _ = writeln!(out, "usemtl {}", one_line(material));
        }
        let mirrored =
            world_space && world.column(0).cross(world.column(1)).dot(world.column(2)) < 0.0;
        for &p in mesh.positions() {
            let p = if world_space {
                world.transform_point(p)
            } else {
                p
            };
            let _ = writeln!(out, "v {} {} {}", p.x, p.y, p.z);
        }
        for uv in mesh.uvs().unwrap_or(&[]) {
            let _ = writeln!(out, "vt {} {}", uv[0], 1.0 - uv[1]);
        }
        for f in 0..mesh.face_count() as u32 {
            out.push('f');
            let range = mesh.face_range(f);
            let n = range.len();
            for k in 0..n {
                // Backward for a mirrored object, from the same first corner.
                let c = range.start + if mirrored { (n - k) % n } else { k };
                let v = mesh.corners()[c] as usize + v0;
                let _ = if mesh.has_uvs() {
                    write!(out, " {v}/{}", c + t0)
                } else {
                    write!(out, " {v}")
                };
            }
            out.push('\n');
        }
        v0 += mesh.vertex_count();
        t0 += mesh.uvs().map_or(0, |uvs| uvs.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Transform;
    use crate::primitives;
    use crate::testutil::assert_closed;

    fn mesh_of(scene: &Scene, i: usize) -> &PolyMesh {
        scene.iter().nth(i).unwrap().1.mesh.as_deref().unwrap()
    }

    #[test]
    fn import_ngons_negative_indices_and_junk() {
        let text = "\
# a square and a triangle in two objects
mtllib ignored.mtl
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt 0 0
vt 1 0
vt 1 1
vt 0 1
vn 0 0 1
this line is junk
o square
usemtl paint
f 1/1/1 2/2/1 3/3/1 4/4/1
s off
g tri group
v 2 0 0
usemtl metal
f -1 -3 -4   # the new vertex, then 3 and 2
f 1 2
f 1 2 99
f 1 1 2
";
        let scene = import_obj(text).unwrap();
        assert_eq!(scene.len(), 2);
        let (_, square) = scene.iter().next().unwrap();
        assert_eq!(
            (square.name.as_str(), scene.material(square.material).name.as_str()),
            ("square", "paint")
        );
        let mesh = mesh_of(&scene, 0);
        assert_eq!(mesh.face(0), &[0, 1, 2, 3]);
        assert_eq!(mesh.face_normal(0), Vec3::Z);
        // v is flipped: OBJ (0, 0) is the bottom left.
        assert_eq!(
            mesh.face_uvs(0).unwrap(),
            &[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]
        );
        let (_, tri) = scene.iter().nth(1).unwrap();
        assert_eq!(
            (tri.name.as_str(), scene.material(tri.material).name.as_str()),
            ("tri group", "metal")
        );
        let mesh = mesh_of(&scene, 1);
        // Only the used vertices, in file order: 2, 3 and the new one.
        assert_eq!((mesh.vertex_count(), mesh.face_count()), (3, 1));
        assert_eq!(mesh.face(0), &[2, 1, 0]);
        assert_eq!(mesh.position(2), Vec3::new(2.0, 0.0, 0.0));
        assert!(!mesh.has_uvs());
        assert!(mesh.validate().is_ok());
        assert!(import_obj("v 0 0 0\nnothing here").is_err());
    }

    #[test]
    fn export_then_import_gives_the_same_meshes() {
        let mut scene = Scene::new();
        let mut cube = Object::with_mesh("cube one", primitives::cube(2.0));
        cube.material = Some(scene.add_material(crate::Material::named("paint")));
        scene.add(cube, None);
        let mut sphere = primitives::uv_sphere(1.5, 12, 6);
        sphere.set_uvs(None);
        scene.add(Object::with_mesh("ball", sphere), None);
        scene.add(Object::new("empty"), None);
        scene.add(
            Object::with_mesh("cap", primitives::cylinder(0.33, 1.7, 9)),
            None,
        );

        let back = import_obj(&export_obj(&scene, false)).unwrap();
        assert_eq!(back.len(), 3);
        let sources = [0, 1, 3].map(|i| scene.iter().nth(i).unwrap().1);
        for (i, source) in sources.into_iter().enumerate() {
            let (_, object) = back.iter().nth(i).unwrap();
            let (a, b) = (
                source.mesh.as_deref().unwrap(),
                object.mesh.as_deref().unwrap(),
            );
            assert_eq!(object.name, source.name);
            assert_eq!(back.material(object.material).name, scene.material(source.material).name);
            assert_eq!(a.positions(), b.positions());
            assert_eq!(a.faces().collect::<Vec<_>>(), b.faces().collect::<Vec<_>>());
            assert_eq!(a.has_uvs(), b.has_uvs());
            for (x, y) in a.uvs().unwrap_or(&[]).iter().zip(b.uvs().unwrap_or(&[])) {
                assert!((x[0] - y[0]).abs() < 1e-6 && (x[1] - y[1]).abs() < 1e-6);
            }
            assert_closed(b, 2);
        }
    }

    #[test]
    fn export_in_world_space() {
        let mut scene = Scene::new();
        let mut parent = Object::new("parent");
        parent.transform = Transform::from_translation(Vec3::new(10.0, 0.0, 0.0));
        let parent = scene.add(parent, None);
        let mut child = Object::with_mesh("child", primitives::cube(2.0));
        child.transform.scale = Vec3::new(-1.0, 2.0, 1.0);
        scene.add(child, Some(parent));

        let world = import_obj(&export_obj(&scene, true)).unwrap();
        let mesh = mesh_of(&world, 0);
        let bounds = mesh.bounds();
        assert_eq!(
            (bounds.min, bounds.max),
            (Vec3::new(9.0, -2.0, -1.0), Vec3::new(11.0, 2.0, 1.0))
        );
        // The mirror did not turn the mesh inside out.
        assert_closed(mesh, 2);
        assert!((mesh.signed_volume() - 16.0).abs() < 1e-3);

        let local = import_obj(&export_obj(&scene, false)).unwrap();
        assert_eq!(
            mesh_of(&local, 0).positions(),
            primitives::cube(2.0).positions()
        );
    }
}
