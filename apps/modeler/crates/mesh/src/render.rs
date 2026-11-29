//! Plain buffers for drawing a mesh. No renderer types: the app copies
//! these arrays into its vertex and index buffers.

use crate::math::Vec3;
use crate::polymesh::PolyMesh;

/// A triangle list made from a mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TriBuffers {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// One UV per output vertex; all zero when the mesh has no UVs.
    pub uvs: Vec<[f32; 2]>,
    /// Three indices per triangle, counter-clockwise seen from the front.
    pub indices: Vec<u32>,
    /// Per triangle: the mesh face it came from.
    pub tri_face: Vec<u32>,
    /// Per output vertex: the mesh vertex it came from. The app uses this to
    /// colour or move vertices without a new triangulation.
    pub corner_vert: Vec<u32>,
}

impl TriBuffers {
    pub fn tri_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Copies the vertex positions from the mesh again. Use this after
    /// vertices moved but the faces did not change. Normals stay as they
    /// were; triangulate again when the drag ends.
    pub fn update_positions(&mut self, mesh: &PolyMesh) {
        let positions = mesh.positions();
        for (out, &v) in self.positions.iter_mut().zip(&self.corner_vert) {
            if let Some(p) = positions.get(v as usize) {
                *out = p.to_array();
            }
        }
    }
}

/// Splits one polygon into triangles. `points` are the corners in order;
/// the triangles are added to `tris` as indices into `points`, with the
/// same winding as the polygon. A convex polygon becomes a fan; any other
/// polygon is cut ear by ear, so a concave face gives no flipped triangle.
pub fn triangulate_polygon(points: &[Vec3], tris: &mut Vec<[u32; 3]>) {
    let n = points.len();
    if n < 3 {
        return;
    }
    if n == 3 {
        tris.push([0, 1, 2]);
        return;
    }
    // Newell normal: the corner turns are measured against it.
    let mut normal = Vec3::ZERO;
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        normal += Vec3::new(
            (a.y - b.y) * (a.z + b.z),
            (a.z - b.z) * (a.x + b.x),
            (a.x - b.x) * (a.y + b.y),
        );
    }
    let turn = |a: u32, b: u32, c: u32| {
        let (pa, pb, pc) = (points[a as usize], points[b as usize], points[c as usize]);
        (pb - pa).cross(pc - pb).dot(normal)
    };
    let convex =
        (0..n as u32).all(|i| turn((i + n as u32 - 1) % n as u32, i, (i + 1) % n as u32) >= 0.0);
    if convex {
        tris.extend((1..n as u32 - 1).map(|i| [0, i, i + 1]));
        return;
    }
    let mut left: Vec<u32> = (0..n as u32).collect();
    while left.len() > 3 {
        let m = left.len();
        let is_ear = |i: usize| {
            let (a, b, c) = (left[(i + m - 1) % m], left[i], left[(i + 1) % m]);
            // An ear is a convex corner with no other corner in or on its
            // triangle.
            turn(a, b, c) > 0.0
                && left.iter().all(|&q| {
                    q == a
                        || q == b
                        || q == c
                        || !(turn(a, b, q) >= 0.0 && turn(b, c, q) >= 0.0 && turn(c, a, q) >= 0.0)
                })
        };
        // A broken polygon (crossing or zero area) may have no ear; then cut
        // any corner so the loop ends.
        let i = (0..m).find(|&i| is_ear(i)).unwrap_or(0);
        tris.push([left[(i + m - 1) % m], left[i], left[(i + 1) % m]]);
        left.remove(i);
    }
    tris.push([left[0], left[1], left[2]]);
}

/// Which normals [`PolyMesh::triangulate`] gives the vertices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Normals {
    /// Every face gets its own vertices with the face normal (flat
    /// shading).
    Flat,
    /// Faces share vertices and use the smooth vertex normals made from
    /// the faces (the mesh's own normals are not used).
    Smooth,
    /// The mesh's own normals (an imported file's); [`Normals::Smooth`]
    /// when it has none.
    Own,
}

impl PolyMesh {
    /// Makes triangles for drawing, with the normals `normals` says.
    ///
    /// With smooth or own normals faces share vertices. A vertex is split
    /// only where its UVs (or its own normals) differ between faces.
    /// Smooth, without UVs: output vertex `i` is mesh vertex `i`.
    pub fn triangulate(&self, normals: Normals) -> TriBuffers {
        let mut out = TriBuffers::default();
        out.indices
            .reserve(self.corner_count().saturating_sub(2 * self.face_count()) * 3);
        let own = match normals {
            Normals::Own => self.normals(),
            _ => None,
        };
        let smooth = normals != Normals::Flat;
        let vertex_normals = if smooth && own.is_none() {
            self.vertex_normals()
        } else {
            Vec::new()
        };
        let emit = |out: &mut TriBuffers, v: u32, normal: Vec3, uv: [f32; 2]| -> u32 {
            out.positions.push(self.position(v).to_array());
            out.normals.push(normal.to_array());
            out.uvs.push(uv);
            out.corner_vert.push(v);
            (out.positions.len() - 1) as u32
        };
        // The normal of a corner (by index in the corner array).
        let corner_normal = |corner: usize, v: u32| match own {
            Some(n) => n[corner],
            None => vertex_normals[v as usize],
        };
        // Smooth mode: the output vertices of each mesh vertex as a linked
        // list (`first` per mesh vertex, `next` per output vertex).
        let mut first = vec![u32::MAX; if smooth { self.vertex_count() } else { 0 }];
        let mut next: Vec<u32> = Vec::new();
        let shared = smooth && own.is_none() && !self.has_uvs();
        if shared {
            for v in 0..self.vertex_count() as u32 {
                emit(&mut out, v, vertex_normals[v as usize], [0.0; 2]);
            }
        }
        let mut points: Vec<Vec3> = Vec::new();
        let mut tris: Vec<[u32; 3]> = Vec::new();
        // The output vertex of each corner of the current face.
        let mut face_out: Vec<u32> = Vec::new();
        for (f, face) in self.faces().enumerate() {
            let c0 = self.face_range(f as u32).start;
            face_out.clear();
            if !smooth {
                let normal = self.face_normal(f as u32);
                for (i, &v) in face.iter().enumerate() {
                    face_out.push(emit(&mut out, v, normal, self.corner_uv(c0 + i)));
                }
            } else if shared {
                face_out.extend_from_slice(face);
            } else {
                for (i, &v) in face.iter().enumerate() {
                    let uv = self.corner_uv(c0 + i);
                    let normal = corner_normal(c0 + i, v);
                    let mut at = first[v as usize];
                    while at != u32::MAX && (out.uvs[at as usize] != uv || out.normals[at as usize] != normal.to_array()) {
                        at = next[at as usize];
                    }
                    if at == u32::MAX {
                        at = emit(&mut out, v, normal, uv);
                        next.push(first[v as usize]);
                        first[v as usize] = at;
                    }
                    face_out.push(at);
                }
            }
            tris.clear();
            if face.len() == 3 {
                tris.push([0, 1, 2]);
            } else {
                points.clear();
                points.extend(face.iter().map(|&v| self.position(v)));
                triangulate_polygon(&points, &mut tris);
            }
            for t in &tris {
                out.indices.extend(t.iter().map(|&i| face_out[i as usize]));
                out.tri_face.push(f as u32);
            }
        }
        out
    }
}

/// The edges of a mesh as index pairs into `mesh.positions()`, in edge
/// index order (line `i` is edge `i`).
pub fn edge_lines(mesh: &PolyMesh) -> Vec<[u32; 2]> {
    mesh.edges().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;

    /// Every triangle has the winding of its face.
    fn assert_no_flips(mesh: &PolyMesh, buffers: &TriBuffers) {
        for (t, tri) in buffers.indices.chunks(3).enumerate() {
            let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(buffers.positions[tri[k] as usize]));
            let n = (b - a).cross(c - a);
            assert!(
                n.dot(mesh.face_normal(buffers.tri_face[t])) > 0.0,
                "triangle {t}"
            );
        }
    }

    #[test]
    fn flat_cube() {
        let cube = primitives::cube(2.0);
        let b = cube.triangulate(Normals::Flat);
        assert_eq!((b.positions.len(), b.tri_count()), (24, 12));
        assert_eq!(b.normals.len(), 24);
        assert_eq!(b.uvs.len(), 24);
        assert_eq!(b.tri_face, vec![0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5]);
        assert_eq!(&b.corner_vert[..4], cube.face(0));
        assert_eq!(b.normals[0], [0.0, 0.0, 1.0]);
        assert_eq!(b.uvs[1], [0.0, 1.0]);
        assert_no_flips(&cube, &b);
    }

    #[test]
    fn smooth_shares_vertices() {
        // Without UVs the output vertices are the mesh vertices.
        let mut cube = primitives::cube(2.0);
        cube.set_uvs(None);
        let b = cube.triangulate(Normals::Smooth);
        assert_eq!(b.positions.len(), 8);
        assert_eq!(b.corner_vert, (0..8).collect::<Vec<u32>>());
        assert_eq!(b.uvs, vec![[0.0; 2]; 8]);
        let n = Vec3::from(b.normals[7]);
        assert!((n - Vec3::ONE.normalize()).length() < 1e-5);
        assert_no_flips(&cube, &b);

        // With UVs a vertex is split only at a seam.
        let sphere = primitives::uv_sphere(1.0, 8, 4);
        let b = sphere.triangulate(Normals::Smooth);
        // 3 inner rings of 8 + 1 seam copy each, and 8 copies per pole.
        assert_eq!(b.positions.len(), 3 * 9 + 2 * 8);
        assert_eq!(b.tri_count(), 8 * 2 + 8 * 2 * 2);
        assert_no_flips(&sphere, &b);
        let grid = primitives::grid(1.0, 1.0, 3, 3);
        assert_eq!(grid.triangulate(Normals::Smooth).positions.len(), 16);
    }

    #[test]
    fn concave_ngon_has_no_flipped_triangles() {
        // An L shape and an arrow head, both in the xy plane.
        let l = [(0, 0), (2, 0), (2, 1), (1, 1), (1, 2), (0, 2)];
        let arrow = [(0, 0), (2, 1), (0, 2), (1, 1)];
        for shape in [&l[..], &arrow[..]] {
            let positions: Vec<Vec3> = shape
                .iter()
                .map(|&(x, y)| Vec3::new(x as f32, y as f32, 0.0))
                .collect();
            let face: Vec<u32> = (0..shape.len() as u32).collect();
            let mesh = PolyMesh::from_faces(positions, &[&face]);
            for normals in [Normals::Flat, Normals::Smooth] {
                let b = mesh.triangulate(normals);
                assert_eq!(b.tri_count(), shape.len() - 2);
                assert_no_flips(&mesh, &b);
                // The triangles cover the polygon exactly.
                let area: f32 = b
                    .indices
                    .chunks(3)
                    .map(|t| {
                        let [a, b2, c] = [0, 1, 2].map(|k| Vec3::from(b.positions[t[k] as usize]));
                        (b2 - a).cross(c - a).length() * 0.5
                    })
                    .sum();
                assert!((area - mesh.face_area(0)).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn edge_lines_and_position_update() {
        let mut cube = primitives::cube(2.0);
        let lines = edge_lines(&cube);
        assert_eq!(lines.len(), 12);
        assert_eq!(lines[3], cube.edge(3));
        let mut b = cube.triangulate(Normals::Flat);
        cube.positions_mut()[0] = Vec3::splat(-5.0);
        b.update_positions(&cube);
        let moved = b.corner_vert.iter().position(|&v| v == 0).unwrap();
        assert_eq!(b.positions[moved], [-5.0; 3]);
        assert_eq!(PolyMesh::new().triangulate(Normals::Smooth), TriBuffers::default());
    }
}
