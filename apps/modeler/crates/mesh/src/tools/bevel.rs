//! A basic edge bevel with one segment.
//!
//! Each bevelled edge becomes a quad. At a vertex, the faces around it are
//! put in groups: a group is a run of faces between two bevelled edges.
//! Each group gets one new vertex, pushed away from the bevelled edges by
//! about `amount`. Three or more groups leave a hole at the vertex, which
//! gets a polygon. Where a single bevelled edge ends, its two sides slide
//! along the next edges.

use super::{ToolResult, dedup_loop, ids, index_of};
use crate::math::Vec3;
use crate::polymesh::PolyMesh;
use crate::select::Selection;

const NONE: u32 = u32::MAX;
const NON_MANIFOLD: &str = "bevel needs a clean surface around the edges";
const FLIPPED: &str = "the normals are not consistent; recalculate them first";

/// One face around a vertex.
struct FanFace {
    face: u32,
    /// The index of the vertex in the corner array.
    corner: usize,
    /// The face edge that comes into the vertex and the one that leaves it.
    in_edge: u32,
    out_edge: u32,
}

/// The faces around `v` in order: each face is next to the following one
/// over its `out_edge`. Also says if the fan is closed (a full circle) or
/// open (the vertex is on a border).
fn fan_of(mesh: &PolyMesh, v: u32) -> Result<(Vec<FanFace>, bool), &'static str> {
    let faces = mesh.vert_faces(v);
    let info = |f: u32| -> Result<FanFace, &'static str> {
        let i = index_of(mesh.face(f), v).ok_or(NON_MANIFOLD)?;
        let edges = mesh.face_edges(f);
        Ok(FanFace {
            face: f,
            corner: mesh.face_range(f).start + i,
            in_edge: edges[(i + edges.len() - 1) % edges.len()],
            out_edge: edges[i],
        })
    };
    // An open fan must start at the face whose incoming edge is a border.
    let mut start = faces[0];
    for &f in faces {
        if mesh.edge_faces(info(f)?.in_edge).len() == 1 {
            start = f;
            break;
        }
    }
    let mut fan = Vec::with_capacity(faces.len());
    let mut f = start;
    let mut closed = false;
    while fan.len() < faces.len() {
        let here = info(f)?;
        let out_edge = here.out_edge;
        fan.push(here);
        match *mesh.edge_faces(out_edge) {
            [_] => break,
            [a, b] => {
                let g = if a == f { b } else { a };
                if info(g)?.in_edge != out_edge {
                    return Err(FLIPPED);
                }
                if g == start {
                    closed = true;
                    break;
                }
                f = g;
            }
            _ => return Err(NON_MANIFOLD),
        }
    }
    if fan.len() != faces.len() {
        return Err(NON_MANIFOLD);
    }
    Ok((fan, closed))
}

/// The state shared by all vertices of one bevel.
struct Bevel<'a> {
    mesh: &'a PolyMesh,
    out: PolyMesh,
    selected: Vec<bool>,
    amount: f32,
    /// Per face corner: the one or two vertices that replace it.
    replace: Vec<[u32; 2]>,
    /// The polygons that close the holes at vertices: (vertex, the corner
    /// to copy the UV from).
    caps: Vec<Vec<(u32, usize)>>,
    /// Per vertex: the bevel face that ends here also uses the old vertex.
    keeps_middle: Vec<bool>,
}

impl Bevel<'_> {
    fn vertex(&mut self, v: u32) -> Result<(), &'static str> {
        let mesh = self.mesh;
        let (mut fan, closed) = fan_of(mesh, v)?;
        let m = fan.len();
        let p = mesh.position(v);
        let dir = |e: u32| {
            let [a, b] = mesh.edge(e);
            (mesh.position(if a == v { b } else { a }) - p).normalize()
        };
        let selected = &self.selected;
        let is_cut = |face: &FanFace| selected[face.out_edge as usize];
        let cuts = fan.iter().filter(|f| is_cut(f)).count();
        if closed && let Some(last) = fan.iter().rposition(is_cut) {
            // Turn the fan so that it ends at a bevelled edge. Then no
            // group wraps around.
            fan.rotate_left((last + 1) % m);
        }
        if closed && cuts == 1 {
            // One bevelled edge ends here. Its two sides slide along the
            // next edge on each side.
            if m < 3 {
                return Ok(());
            }
            let cut_dir = dir(fan[m - 1].out_edge);
            let mut slide = |e: u32| {
                let u = dir(e);
                let sin = u.cross(cut_dir).length().max(0.1);
                self.out.add_vertex(p + u * (self.amount / sin))
            };
            let left = slide(fan[0].out_edge);
            let right = slide(fan[m - 2].out_edge);
            self.replace[fan[0].corner] = [left, NONE];
            self.replace[fan[m - 1].corner] = [right, NONE];
            if m == 3 {
                self.replace[fan[1].corner] = [left, right];
            } else {
                // The old vertex stays for the faces in between, and becomes
                // a corner of the bevel face.
                self.replace[fan[1].corner] = [left, v];
                self.replace[fan[m - 2].corner] = [v, right];
                self.keeps_middle[v as usize] = true;
            }
            return Ok(());
        }
        let mut cap = Vec::new();
        let mut s = 0;
        for t in 0..m {
            let right_cut = is_cut(&fan[t]);
            if !right_cut && t + 1 < m {
                continue;
            }
            // The group is fan[s..=t]. A side that is not bevelled is a
            // border edge of an open fan.
            let left_cut = closed || s > 0;
            let (d_left, d_right) = (dir(fan[s].in_edge), dir(fan[t].out_edge));
            let mut u = if !left_cut {
                d_left
            } else if !right_cut {
                d_right
            } else if s < t {
                // Slide along the edges inside the group.
                fan[s..t]
                    .iter()
                    .fold(Vec3::ZERO, |sum, f| sum + dir(f.out_edge))
                    .normalize()
            } else {
                (d_left + d_right).normalize()
            };
            if u.length_sq() < 0.5 {
                u = (mesh.face_center(fan[s].face) - p).normalize();
            }
            let mut sin = 0.0;
            let mut sides = 0.0;
            for (cut, d) in [(left_cut, d_left), (right_cut, d_right)] {
                if cut {
                    sin += u.cross(d).length();
                    sides += 1.0;
                }
            }
            let sin = if sides > 0.0 {
                (sin / sides).max(0.1)
            } else {
                1.0
            };
            let g = self.out.add_vertex(p + u * (self.amount / sin));
            for face in &fan[s..=t] {
                self.replace[face.corner] = [g, NONE];
            }
            cap.push((g, fan[s].corner));
            s = t + 1;
        }
        if cap.len() >= 3 {
            // The bevel quads run from group to group in fan order, so the
            // cap must run the other way.
            cap.reverse();
            self.caps.push(cap);
        }
        Ok(())
    }
}

/// Bevels the selected edges with one segment of width about `amount`.
/// Returns the new faces selected.
///
/// Limits (this is a basic bevel):
/// - Only edges with exactly two faces are bevelled; border edges are
///   skipped.
/// - The surface around each end vertex must be clean: consistent normals,
///   no edge with three or more faces. If not, the tool returns an error
///   and changes nothing.
/// - One segment only, no profile, no clamping: a large amount makes faces
///   overlap.
/// - Where bevelled and other edges meet at a vertex, the new vertices
///   slide along the other edges; the width is exact only for simple
///   corners (as on a cube).
/// - UVs of the new faces are copied from the nearest old corners, so they
///   are valid but stretched.
pub fn bevel_edges(mesh: &mut PolyMesh, sel: &Selection, amount: f32) -> ToolResult {
    let (out, made) = build(mesh, sel, amount)?;
    *mesh = out;
    Ok(Selection::from_faces(mesh, made))
}

/// Builds the bevelled mesh and lists its new faces.
fn build(
    mesh: &PolyMesh,
    sel: &Selection,
    amount: f32,
) -> Result<(PolyMesh, Vec<u32>), &'static str> {
    if !amount.is_finite() || amount <= 0.0 {
        return Err("the bevel amount must be positive");
    }
    let mut selected = vec![false; mesh.edge_count()];
    let mut edges = Vec::new();
    for e in ids(&sel.edges, mesh.edge_count()) {
        if let [a, b] = *mesh.edge_faces(e)
            && a != b
        {
            selected[e as usize] = true;
            edges.push(e);
        }
    }
    if edges.is_empty() {
        return Err("no edge between two faces selected");
    }
    let mut bevel = Bevel {
        mesh,
        out: mesh.empty_like(),
        selected,
        amount,
        replace: mesh.corners().iter().map(|&v| [v, NONE]).collect(),
        caps: Vec::new(),
        keeps_middle: vec![false; mesh.vertex_count()],
    };
    let mut touched = vec![false; mesh.vertex_count()];
    for &e in &edges {
        for v in mesh.edge(e) {
            if !std::mem::replace(&mut touched[v as usize], true) {
                bevel.vertex(v)?;
            }
        }
    }
    let Bevel {
        mut out,
        replace,
        caps,
        keeps_middle,
        ..
    } = bevel;
    let (mut verts, mut uvs) = (Vec::new(), Vec::new());
    for f in 0..mesh.face_count() as u32 {
        verts.clear();
        uvs.clear();
        for c in mesh.face_range(f) {
            for v in replace[c].into_iter().filter(|&v| v != NONE) {
                verts.push(v);
                uvs.push(mesh.corner_uv(c));
            }
        }
        out.push_face(&verts, &uvs);
    }
    let mut made = Vec::new();
    for &e in &edges {
        let [f1, f2] = *mesh.edge_faces(e) else {
            continue;
        };
        let (Some(i), Some(j)) = (
            index_of(mesh.face_edges(f1), e),
            index_of(mesh.face_edges(f2), e),
        ) else {
            continue;
        };
        // Face 1 runs a -> b along the edge, face 2 runs b -> a. The quad
        // runs against both.
        let (r1, r2) = (mesh.face_range(f1), mesh.face_range(f2));
        let corners = [
            r1.start + (i + 1) % r1.len(),
            r1.start + i,
            r2.start + (j + 1) % r2.len(),
            r2.start + j,
        ];
        verts.clear();
        uvs.clear();
        for (k, &c) in corners.iter().enumerate() {
            verts.push(replace[c][0]);
            uvs.push(mesh.corner_uv(c));
            // After the second and the fourth corner the quad crosses an
            // end of the edge.
            let old = mesh.corners()[c];
            if k % 2 == 1 && keeps_middle[old as usize] {
                verts.push(old);
                uvs.push(mesh.corner_uv(c));
            }
        }
        dedup_loop(&mut verts, &mut uvs);
        if verts.len() >= 3 {
            made.push(out.push_face(&verts, &uvs));
        }
    }
    for cap in &caps {
        verts.clear();
        uvs.clear();
        verts.extend(cap.iter().map(|&(v, _)| v));
        uvs.extend(cap.iter().map(|&(_, c)| mesh.corner_uv(c)));
        made.push(out.push_face(&verts, &uvs));
    }
    let used = out.vert_used();
    out.remove_verts(|v| !used[v as usize] && touched.get(v as usize) == Some(&true));
    Ok((out, made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;
    use crate::testutil::assert_closed;
    use crate::tools::flip_normals;

    #[test]
    fn bevel_all_edges_of_a_cube() {
        let mut m = primitives::cube(2.0);
        let all = Selection::select_all(&m);
        let sel = bevel_edges(&mut m, &all, 0.2).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (24, 48, 26)
        );
        assert_closed(&m, 2);
        // 12 edge quads and 8 corner triangles.
        assert_eq!(sel.faces.count(), 20);
        assert_eq!(m.faces().filter(|f| f.len() == 3).count(), 8);
        let volume = m.signed_volume();
        assert!(volume > 7.0 && volume < 8.0, "{volume}");
        // The old faces shrink by the amount on each side.
        assert!((m.face_area(0) - 1.6 * 1.6).abs() < 1e-4);
        assert_eq!(m.uvs().unwrap().len(), m.corner_count());
    }

    #[test]
    fn bevel_one_edge_of_a_cube() {
        let mut m = primitives::cube(2.0);
        let e = m.edge_index(6, 7).unwrap();
        let one = Selection::from_edges(&m, [e]);
        let sel = bevel_edges(&mut m, &one, 0.5).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (10, 15, 7)
        );
        assert_closed(&m, 2);
        assert_eq!(sel.faces.count(), 1);
        let quad = sel.faces.first().unwrap();
        assert_eq!(m.face(quad).len(), 4);
        // The cut corner is a prism: 0.5 * 0.5 / 2 * 2.
        assert!((m.signed_volume() - 7.75).abs() < 1e-4);
        let n = m.face_normal(quad);
        assert!((n.y - 0.5f32.sqrt()).abs() < 1e-4 && (n.z - 0.5f32.sqrt()).abs() < 1e-4);
    }

    #[test]
    fn bevel_two_edges_that_share_a_vertex() {
        let mut m = primitives::cube(2.0);
        let edges = [m.edge_index(6, 7).unwrap(), m.edge_index(7, 5).unwrap()];
        let two = Selection::from_edges(&m, edges);
        let sel = bevel_edges(&mut m, &two, 0.3).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (11, 8));
        assert_closed(&m, 2);
        assert_eq!(sel.faces.count(), 2);
        assert!(m.signed_volume() < 8.0);
    }

    #[test]
    fn bevel_a_cylinder_rim() {
        let mut m = primitives::cylinder(1.0, 2.0, 8);
        let rim: Vec<u32> = (0..8)
            .map(|j| m.edge_index(j, (j + 1) % 8).unwrap())
            .collect();
        let rim = Selection::from_edges(&m, rim);
        let sel = bevel_edges(&mut m, &rim, 0.1).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (24, 18));
        assert_closed(&m, 2);
        assert_eq!(sel.faces.count(), 8);
        assert!(sel.faces.iter().all(|f| m.face_normal(f).y > 0.1));
    }

    #[test]
    fn bevel_on_an_open_mesh() {
        // From the centre of a 2x2 grid to the middle of a border.
        let mut m = primitives::grid(2.0, 2.0, 2, 2);
        let e = m.edge_index(4, 1).unwrap();
        let one = Selection::from_edges(&m, [e]);
        let sel = bevel_edges(&mut m, &one, 0.2).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (12, 5));
        assert_eq!(sel.faces.count(), 1);
        // The bevel face keeps the old centre vertex as a fifth corner.
        assert_eq!(m.face(4).len(), 5);
        let r = m.validate().unwrap();
        assert!(r.is_manifold(), "{r:?}");
        assert_eq!(r.loose_verts, 0);
        assert!((0..5).all(|f| m.face_normal(f).y > 0.999));
        // The total area is the same: the bevel only splits the surface.
        let area: f32 = (0..5).map(|f| m.face_area(f)).sum();
        assert!((area - 4.0).abs() < 1e-4);
    }

    #[test]
    fn bevel_refuses_bad_input() {
        let mut m = primitives::grid(2.0, 2.0, 2, 2);
        let before = m.clone();
        assert!(bevel_edges(&mut m, &Selection::new(), 0.1).is_err());
        let border = Selection::from_edges(&m, m.boundary_edges());
        assert!(bevel_edges(&mut m, &border, 0.1).is_err());
        let inner = Selection::from_edges(&m, [m.edge_index(4, 1).unwrap()]);
        assert!(bevel_edges(&mut m, &inner, 0.0).is_err());
        assert!(bevel_edges(&mut m, &inner, f32::NAN).is_err());
        // Flipped neighbours are refused and the mesh stays as it was.
        let mut flipped = before.clone();
        flip_normals(&mut flipped, &Selection::from_faces(&before, [0])).unwrap();
        let copy = flipped.clone();
        let inner = Selection::from_edges(&flipped, [flipped.edge_index(4, 1).unwrap()]);
        assert!(bevel_edges(&mut flipped, &inner, 0.1).is_err());
        assert_eq!(flipped, copy);
        assert_eq!(m, before);
    }
}
