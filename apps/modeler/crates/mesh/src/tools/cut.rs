//! Tools that split edges: loop cut and subdivide.
//!
//! Both work the same way: choose the edges to split, give each of them
//! `cuts` new vertices, then build every face again. A face with a special
//! pattern (a quad of the loop, a subdivided face) gets new inner faces; any
//! other face just gets the new vertices in its loop, so nothing cracks.

use super::{ToolResult, ids, index_of, lerp_uv, mask};
use crate::math::Vec3;
use crate::polymesh::PolyMesh;
use crate::select::Selection;

const NONE: u32 = u32::MAX;

/// The new vertices on split edges.
struct Splits {
    /// Per edge: the first new vertex, or `NONE`. The new vertices of an
    /// edge are in a row, from its lower to its higher end vertex.
    first: Vec<u32>,
    cuts: u32,
}

impl Splits {
    fn new(mesh: &PolyMesh, cuts: u32) -> Splits {
        Splits {
            first: vec![NONE; mesh.edge_count()],
            cuts,
        }
    }

    /// Splits an edge of `mesh`: adds evenly spaced vertices to `out`.
    fn split(&mut self, mesh: &PolyMesh, out: &mut PolyMesh, e: u32) {
        if self.first[e as usize] != NONE {
            return;
        }
        let [a, b] = mesh.edge(e);
        let (pa, pb) = (mesh.position(a), mesh.position(b));
        self.first[e as usize] = out.vertex_count() as u32;
        for k in 1..=self.cuts {
            out.add_vertex(pa.lerp(pb, self.share(k)));
        }
    }

    /// How far along an edge point `k` (1..=cuts) is, from 0 to 1.
    fn share(&self, k: u32) -> f32 {
        k as f32 / (self.cuts + 1) as f32
    }

    /// Point `k` (1..=cuts) of edge `e`, counted from the end vertex `from`.
    fn point(&self, mesh: &PolyMesh, e: u32, from: u32, k: u32) -> u32 {
        let first = self.first[e as usize];
        if mesh.edge(e)[0] == from {
            first + k - 1
        } else {
            first + self.cuts - k
        }
    }

    /// The loop of face `f` with the new vertices of its split edges put
    /// in, written to `verts` and `uvs`.
    fn border(&self, mesh: &PolyMesh, f: u32, verts: &mut Vec<u32>, uvs: &mut Vec<[f32; 2]>) {
        verts.clear();
        uvs.clear();
        let face = mesh.face(f);
        let c0 = mesh.face_range(f).start;
        for (i, &e) in mesh.face_edges(f).iter().enumerate() {
            let j = (i + 1) % face.len();
            let (uv_a, uv_b) = (mesh.corner_uv(c0 + i), mesh.corner_uv(c0 + j));
            verts.push(face[i]);
            uvs.push(uv_a);
            if self.first[e as usize] != NONE {
                for k in 1..=self.cuts {
                    verts.push(self.point(mesh, e, face[i], k));
                    uvs.push(lerp_uv(uv_a, uv_b, self.share(k)));
                }
            }
        }
    }
}

/// Cuts the ring of quads that runs through `edge` with `cuts` evenly
/// spaced new edge loops. The ring stops at a face that is not a quad, at a
/// border, and at an edge with more than two faces. Returns the new edges
/// selected.
pub fn loop_cut(mesh: &mut PolyMesh, edge: u32, cuts: u32) -> ToolResult {
    if edge as usize >= mesh.edge_count() {
        return Err("no such edge");
    }
    if cuts == 0 || cuts > 1024 {
        return Err("the number of cuts must be 1 to 1024");
    }
    // Per face of the ring: the corner where its first ring edge starts.
    // The other ring edge of the quad is the opposite one.
    let mut entry = vec![NONE; mesh.face_count()];
    let mut ring_edges = vec![edge];
    if mesh.edge_faces(edge).len() > 2 {
        return Err("the edge has more than two faces");
    }
    for &start in mesh.edge_faces(edge) {
        let (mut e, mut f) = (edge, start);
        while entry[f as usize] == NONE && mesh.face(f).len() == 4 {
            let Some(i) = index_of(mesh.face_edges(f), e) else {
                break;
            };
            entry[f as usize] = i as u32;
            e = mesh.face_edges(f)[(i + 2) % 4];
            ring_edges.push(e);
            let &[a, b] = mesh.edge_faces(e) else { break };
            f = if a == f { b } else { a };
        }
    }
    if ring_edges.len() == 1 {
        return Err("the edge is not on a quad");
    }
    let mut out = mesh.empty_like();
    let mut splits = Splits::new(mesh, cuts);
    for &e in &ring_edges {
        splits.split(mesh, &mut out, e);
    }
    let n = cuts as usize + 1;
    let (mut verts, mut uvs) = (Vec::new(), Vec::new());
    let (mut face, mut face_uvs) = (Vec::new(), Vec::new());
    let mut new_pairs: Vec<(u32, u32)> = Vec::new();
    for f in 0..mesh.face_count() as u32 {
        splits.border(mesh, f, &mut verts, &mut uvs);
        if entry[f as usize] == NONE {
            out.push_face(&verts, &uvs);
            continue;
        }
        // Where the four corners sit in the border loop, starting with the
        // corner at the first ring edge.
        let edges = mesh.face_edges(f);
        let mut corner_at = [0usize; 4];
        let mut at = 0;
        for i in 0..4 {
            corner_at[i] = at;
            at += if splits.first[edges[i] as usize] != NONE {
                n
            } else {
                1
            };
        }
        let len = verts.len();
        let i0 = entry[f as usize] as usize;
        let [a, b, c, d] = [0, 1, 2, 3].map(|k| corner_at[(i0 + k) % 4]);
        // Step `j` from corner a toward b, and from d toward c.
        let top = |j: usize| (a + j) % len;
        let bottom = |j: usize| (c + n - j) % len;
        for j in 0..n {
            face.clear();
            face_uvs.clear();
            let mut put = |at: usize| {
                face.push(verts[at]);
                face_uvs.push(uvs[at]);
            };
            put(top(j));
            put(top(j + 1));
            if j == n - 1 {
                // The side from b to c may be split too.
                let mut at = (b + 1) % len;
                while at != c {
                    put(at);
                    at = (at + 1) % len;
                }
            }
            put(bottom(j + 1));
            put(bottom(j));
            if j == 0 {
                // The side from d back to a.
                let mut at = (d + 1) % len;
                while at != a {
                    put(at);
                    at = (at + 1) % len;
                }
            } else {
                new_pairs.push((verts[top(j)], verts[bottom(j)]));
            }
            out.push_face(&face, &face_uvs);
        }
    }
    *mesh = out;
    let new_edges: Vec<u32> = new_pairs
        .iter()
        .filter_map(|&(a, b)| mesh.edge_index(a, b))
        .collect();
    Ok(Selection::from_edges(mesh, new_edges))
}

/// Subdivides the selected faces. Every edge of a selected face gets `cuts`
/// new vertices (shared with the neighbour, so the mesh stays watertight).
///
/// - A quad becomes a grid of `(cuts + 1)^2` quads.
/// - A triangle becomes `(cuts + 1)^2` triangles.
/// - A larger n-gon gets a centre vertex: with one cut it becomes n quads,
///   with more cuts a fan of triangles.
/// - A neighbour that is not selected keeps its shape and becomes an n-gon
///   with the new vertices on the shared edge.
///
/// Returns the new faces selected.
pub fn subdivide_faces(mesh: &mut PolyMesh, sel: &Selection, cuts: u32) -> ToolResult {
    let faces = ids(&sel.faces, mesh.face_count());
    if faces.is_empty() {
        return Err("no faces selected");
    }
    if cuts == 0 || cuts > 256 {
        return Err("the number of cuts must be 1 to 256");
    }
    let selected = mask(&sel.faces, mesh.face_count());
    let mut out = mesh.empty_like();
    let mut splits = Splits::new(mesh, cuts);
    for &f in &faces {
        for &e in mesh.face_edges(f) {
            splits.split(mesh, &mut out, e);
        }
    }
    let n = cuts as usize + 1;
    let (mut verts, mut uvs) = (Vec::new(), Vec::new());
    let mut made: Vec<u32> = Vec::new();
    // New inner points of the current face: (vertex, uv) per grid cell.
    let mut inner: Vec<(u32, [f32; 2])> = Vec::new();
    for f in 0..mesh.face_count() as u32 {
        splits.border(mesh, f, &mut verts, &mut uvs);
        if !selected[f as usize] {
            out.push_face(&verts, &uvs);
            continue;
        }
        let len = verts.len();
        let sides = mesh.face(f).len();
        // The border loop has `n` steps per side; corner `k` is at `k * n`.
        let corner = |k: usize| (out.position(verts[k * n]), uvs[k * n]);
        match sides {
            3 | 4 => {
                // Point (i, j) is `i` steps from corner a toward b, and `j`
                // steps toward the last corner (d for a quad, c for a
                // triangle). Points on the border exist; the others are new.
                let quad = sides == 4;
                let ((pa, ta), (pb, tb), (pc, tc)) = (corner(0), corner(1), corner(2));
                let (pd, td) = if quad { corner(3) } else { (pc, tc) };
                let max_i = |j: usize| if quad { n } else { n - j };
                inner.clear();
                for j in 0..=n {
                    for i in 0..=max_i(j) {
                        let (s, t) = (i as f32 / n as f32, j as f32 / n as f32);
                        let on_border = if j == 0 {
                            Some(i)
                        } else if i == max_i(j) {
                            Some(n + j)
                        } else if quad && j == n {
                            Some(2 * n + (n - i))
                        } else if i == 0 {
                            Some((len - j) % len)
                        } else {
                            None
                        };
                        inner.push(match on_border {
                            Some(at) => (verts[at], uvs[at]),
                            None if quad => {
                                let p = pa.lerp(pb, s).lerp(pd.lerp(pc, s), t);
                                let uv = lerp_uv(lerp_uv(ta, tb, s), lerp_uv(td, tc, s), t);
                                (out.add_vertex(p), uv)
                            }
                            None => {
                                let p = pa + (pb - pa) * s + (pc - pa) * t;
                                let uv = [
                                    ta[0] + (tb[0] - ta[0]) * s + (tc[0] - ta[0]) * t,
                                    ta[1] + (tb[1] - ta[1]) * s + (tc[1] - ta[1]) * t,
                                ];
                                (out.add_vertex(p), uv)
                            }
                        });
                    }
                }
                // Where row `j` starts in `inner`.
                let row = |j: usize| -> usize { (0..j).map(|r| max_i(r) + 1).sum() };
                let mut put = |cells: &[usize]| {
                    let v: Vec<u32> = cells.iter().map(|&c| inner[c].0).collect();
                    let t: Vec<[f32; 2]> = cells.iter().map(|&c| inner[c].1).collect();
                    made.push(out.push_face(&v, &t));
                };
                for j in 0..n {
                    let (r0, r1) = (row(j), row(j + 1));
                    for i in 0..max_i(j) {
                        if quad {
                            put(&[r0 + i, r0 + i + 1, r1 + i + 1, r1 + i]);
                        } else {
                            put(&[r0 + i, r0 + i + 1, r1 + i]);
                            if i + 1 < max_i(j) {
                                put(&[r0 + i + 1, r1 + i + 1, r1 + i]);
                            }
                        }
                    }
                }
            }
            _ => {
                let mut p = Vec3::ZERO;
                let mut uv = [0.0f32; 2];
                for k in 0..sides {
                    let (cp, cuv) = corner(k);
                    p += cp;
                    uv = [uv[0] + cuv[0], uv[1] + cuv[1]];
                }
                let centre = out.add_vertex(p / sides as f32);
                let uv = [uv[0] / sides as f32, uv[1] / sides as f32];
                if cuts == 1 {
                    for k in 0..sides {
                        let (at, next, prev) = (2 * k, 2 * k + 1, (2 * k + len - 1) % len);
                        made.push(out.push_face(
                            &[verts[at], verts[next], centre, verts[prev]],
                            &[uvs[at], uvs[next], uv, uvs[prev]],
                        ));
                    }
                } else {
                    for at in 0..len {
                        let next = (at + 1) % len;
                        made.push(out.push_face(
                            &[verts[at], verts[next], centre],
                            &[uvs[at], uvs[next], uv],
                        ));
                    }
                }
            }
        }
    }
    *mesh = out;
    Ok(Selection::from_faces(mesh, made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;
    use crate::testutil::assert_closed;

    #[test]
    fn loop_cut_around_a_cube() {
        let mut m = primitives::cube(2.0);
        // A vertical edge: the ring runs around the four side faces.
        let e = m.edge_index(4, 6).unwrap();
        let sel = loop_cut(&mut m, e, 1).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (12, 20, 10)
        );
        assert_closed(&m, 2);
        assert_eq!(sel.edges.count(), 4);
        // The new loop is at half height.
        assert!(sel.verts.iter().all(|v| m.position(v).y == 0.0));
        assert!((m.signed_volume() - 8.0).abs() < 1e-4);
        assert_eq!(m.uvs().unwrap().len(), m.corner_count());
    }

    #[test]
    fn loop_cut_with_more_cuts() {
        let mut m = primitives::cube(2.0);
        let e = m.edge_index(4, 6).unwrap();
        let sel = loop_cut(&mut m, e, 3).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (20, 36, 18)
        );
        assert_closed(&m, 2);
        assert_eq!(sel.edges.count(), 12);
        let mut heights: Vec<f32> = sel.verts.iter().map(|v| m.position(v).y).collect();
        heights.sort_by(f32::total_cmp);
        heights.dedup();
        assert_eq!(heights, vec![-0.5, 0.0, 0.5]);
    }

    #[test]
    fn loop_cut_stops_at_borders_and_ngons() {
        // An open strip: the ring ends at both borders.
        let mut m = primitives::grid(3.0, 1.0, 3, 1);
        let e = m.edge_index(0, 1).unwrap();
        let sel = loop_cut(&mut m, e, 1).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (8 + 2, 3 + 1));
        assert_eq!(sel.edges.count(), 1);
        assert!(m.validate().unwrap().is_manifold());

        // A cylinder side edge of a cap: the ring is one quad, then the
        // caps (n-gons) take the new vertex.
        let mut m = primitives::cylinder(1.0, 2.0, 6);
        let e = m.edge_index(0, 1).unwrap();
        let sel = loop_cut(&mut m, e, 1).unwrap();
        assert_eq!(sel.edges.count(), 1);
        assert_closed(&m, 2);
        assert_eq!(m.face_count(), 9);
        // An edge between the caps runs around the whole side.
        let mut m = primitives::cylinder(1.0, 2.0, 6);
        let e = m.edge_index(0, 6).unwrap();
        let sel = loop_cut(&mut m, e, 2).unwrap();
        assert_eq!(sel.edges.count(), 12);
        assert_closed(&m, 2);

        let mut tri = primitives::uv_sphere(1.0, 3, 2);
        assert!(loop_cut(&mut tri, 0, 1).is_err());
        assert!(loop_cut(&mut tri, 999, 1).is_err());
        assert!(loop_cut(&mut tri, 0, 0).is_err());
    }

    #[test]
    fn subdivide_whole_cube() {
        let mut m = primitives::cube(2.0);
        let all = Selection::select_all(&m);
        let sel = subdivide_faces(&mut m, &all, 1).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (26, 48, 24)
        );
        assert_eq!(sel.faces.count(), 24);
        assert_closed(&m, 2);
        assert!((m.signed_volume() - 8.0).abs() < 1e-4);
        let all = Selection::select_all(&m);
        subdivide_faces(&mut m, &all, 2).unwrap();
        assert_eq!(m.face_count(), 24 * 9);
        assert_closed(&m, 2);
    }

    #[test]
    fn subdivide_one_face_keeps_neighbours_watertight() {
        let mut m = primitives::cube(2.0);
        let top = Selection::from_faces(&m, [4]);
        let sel = subdivide_faces(&mut m, &top, 2).unwrap();
        // 8 edge points and 4 inner points; 9 quads replace 1.
        assert_eq!((m.vertex_count(), m.face_count()), (8 + 8 + 4, 6 + 8));
        assert_eq!(sel.faces.count(), 9);
        assert_closed(&m, 2);
        // The four side faces now have six corners.
        assert_eq!(m.faces().filter(|f| f.len() == 6).count(), 4);
        // UVs of the new quads cover the old face evenly.
        let area: f32 = sel.faces.iter().map(|f| m.face_area(f)).sum();
        assert!((area - 4.0).abs() < 1e-4);
        let uv = m.face_uvs(sel.faces.first().unwrap()).unwrap();
        let (min, max) = uv
            .iter()
            .fold((1.0f32, 0.0f32), |(lo, hi), t| (lo.min(t[0]), hi.max(t[0])));
        assert!((max - min - 1.0 / 3.0).abs() < 1e-5);
    }

    #[test]
    fn subdivide_triangles_and_ngons() {
        // Triangles only.
        let mut m = primitives::uv_sphere(1.0, 4, 2);
        let all = Selection::select_all(&m);
        subdivide_faces(&mut m, &all, 2).unwrap();
        assert_eq!(m.face_count(), 8 * 9);
        assert!(m.faces().all(|f| f.len() == 3));
        assert_closed(&m, 2);
        // Quads and two n-gon caps, one cut and three cuts.
        for cuts in [1, 3] {
            let mut m = primitives::cylinder(1.0, 2.0, 7);
            let all = Selection::select_all(&m);
            subdivide_faces(&mut m, &all, cuts).unwrap();
            assert_closed(&m, 2);
            assert!(m.signed_volume() > 0.0);
        }
        let mut m = primitives::cube(1.0);
        assert!(subdivide_faces(&mut m, &Selection::new(), 1).is_err());
        let all = Selection::select_all(&m);
        assert!(subdivide_faces(&mut m, &all, 0).is_err());
    }
}
