//! Extrude and inset.

use super::{ToolResult, ids, index_of, lerp_uv, mask};
use crate::polymesh::PolyMesh;
use crate::select::Selection;

/// Extrudes the selected faces as regions. The border of each region gets
/// new vertices and a wall of quads; edges inside a region get no wall. The
/// new geometry sits on top of the old one: the app moves the returned
/// selection (the same faces) to pull it out.
///
/// A region that is a whole closed part has no border; then nothing
/// changes.
pub fn extrude_faces(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let faces = ids(&sel.faces, mesh.face_count());
    if faces.is_empty() {
        return Err("no faces selected");
    }
    let selected = mask(&sel.faces, mesh.face_count());
    // Border half-edges of the region, in the direction of the selected
    // face: (from, to, uv at from, uv at to).
    let mut border: Vec<(u32, u32, [f32; 2], [f32; 2])> = Vec::new();
    for &f in &faces {
        let verts = mesh.face(f);
        let c0 = mesh.face_range(f).start;
        for (i, &e) in mesh.face_edges(f).iter().enumerate() {
            let inside = mesh
                .edge_faces(e)
                .iter()
                .filter(|&&g| selected[g as usize])
                .count();
            if inside == 1 {
                let j = (i + 1) % verts.len();
                border.push((
                    verts[i],
                    verts[j],
                    mesh.corner_uv(c0 + i),
                    mesh.corner_uv(c0 + j),
                ));
            }
        }
    }
    // A copy of each border vertex. The selected faces move to the copies;
    // the old vertices stay with the rest of the mesh.
    let mut copy = vec![u32::MAX; mesh.vertex_count()];
    for &(a, b, ..) in &border {
        for v in [a, b] {
            if copy[v as usize] == u32::MAX {
                copy[v as usize] = mesh.add_vertex(mesh.position(v));
            }
        }
    }
    for &f in &faces {
        let range = mesh.face_range(f);
        for c in &mut mesh.corners_mut()[range] {
            if copy[*c as usize] != u32::MAX {
                *c = copy[*c as usize];
            }
        }
    }
    for &(a, b, uv_a, uv_b) in &border {
        mesh.push_face(
            &[a, b, copy[b as usize], copy[a as usize]],
            &[uv_a, uv_b, uv_b, uv_a],
        );
    }
    Ok(Selection::from_faces(mesh, faces))
}

/// Extrudes the selected edges: each edge gets a quad to a new copy of
/// itself. Returns the new edges selected; the app moves them. Meant for
/// border edges; an edge between two faces gets a third face.
pub fn extrude_edges(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let edges = ids(&sel.edges, mesh.edge_count());
    if edges.is_empty() {
        return Err("no edges selected");
    }
    // Per edge, in the direction of its first face: (from, to, uvs).
    let mut sides: Vec<(u32, u32, [f32; 2], [f32; 2])> = Vec::new();
    for &e in &edges {
        let Some(&f) = mesh.edge_faces(e).first() else {
            continue;
        };
        let Some(i) = index_of(mesh.face_edges(f), e) else {
            continue;
        };
        let verts = mesh.face(f);
        let j = (i + 1) % verts.len();
        let c0 = mesh.face_range(f).start;
        sides.push((
            verts[i],
            verts[j],
            mesh.corner_uv(c0 + i),
            mesh.corner_uv(c0 + j),
        ));
    }
    let mut copy = vec![u32::MAX; mesh.vertex_count()];
    let mut new_pairs = Vec::with_capacity(sides.len());
    for &(a, b, uv_a, uv_b) in &sides {
        for v in [a, b] {
            if copy[v as usize] == u32::MAX {
                copy[v as usize] = mesh.add_vertex(mesh.position(v));
            }
        }
        let (a2, b2) = (copy[a as usize], copy[b as usize]);
        // The new quad runs against the old face along the shared edge.
        mesh.push_face(&[b, a, a2, b2], &[uv_b, uv_a, uv_a, uv_b]);
        new_pairs.push((a2, b2));
    }
    let new_edges: Vec<u32> = new_pairs
        .iter()
        .filter_map(|&(a, b)| mesh.edge_index(a, b))
        .collect();
    Ok(Selection::from_edges(mesh, new_edges))
}

/// Insets each selected face on its own: the face shrinks by `amount`
/// (the distance between old and new edges) and a ring of quads fills the
/// gap. Returns the inner faces selected (they keep their indices).
///
/// The amount is not limited: a large amount makes the inner face overlap
/// itself. A negative amount grows the face.
pub fn inset_faces(mesh: &mut PolyMesh, sel: &Selection, amount: f32) -> ToolResult {
    let faces = ids(&sel.faces, mesh.face_count());
    if faces.is_empty() {
        return Err("no faces selected");
    }
    let (mut verts, mut uvs, mut inner, mut inner_uvs) = (vec![], vec![], vec![], vec![]);
    for &f in &faces {
        verts.clear();
        verts.extend_from_slice(mesh.face(f));
        let range = mesh.face_range(f);
        uvs.clear();
        uvs.extend(range.clone().map(|c| mesh.corner_uv(c)));
        let n = verts.len();
        let normal = mesh.face_normal(f);
        let centre = mesh.face_center(f);
        let uv_centre = uvs
            .iter()
            .fold([0.0; 2], |s, uv| [s[0] + uv[0], s[1] + uv[1]]);
        let uv_centre = [uv_centre[0] / n as f32, uv_centre[1] / n as f32];
        inner.clear();
        inner_uvs.clear();
        for i in 0..n {
            let p = mesh.position(verts[i]);
            let prev = mesh.position(verts[(i + n - 1) % n]);
            let next = mesh.position(verts[(i + 1) % n]);
            // The inward directions of the two edges at this corner.
            let d1 = normal.cross((p - prev).normalize());
            let d2 = normal.cross((next - p).normalize());
            let offset = (d1 + d2) * (amount / (1.0 + d1.dot(d2)).max(0.1));
            inner.push(mesh.add_vertex(p + offset));
            // Move the UV toward the centre by the same share of the way.
            let reach = (centre - p).length();
            let share = if reach > 0.0 {
                (offset.length() / reach).min(1.0)
            } else {
                0.0
            };
            inner_uvs.push(lerp_uv(uvs[i], uv_centre, share.copysign(amount)));
        }
        mesh.corners_mut()[range.clone()].copy_from_slice(&inner);
        if let Some(all) = mesh.uvs_mut() {
            all[range].copy_from_slice(&inner_uvs);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.push_face(
                &[verts[i], verts[j], inner[j], inner[i]],
                &[uvs[i], uvs[j], inner_uvs[j], inner_uvs[i]],
            );
        }
    }
    Ok(Selection::from_faces(mesh, faces))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Mat4, Vec3};
    use crate::primitives;
    use crate::select::SelectMode;
    use crate::testutil::assert_closed;
    use crate::tools::transform_verts;

    #[test]
    fn extrude_one_face_of_a_cube() {
        let mut m = primitives::cube(2.0);
        let top = Selection::from_faces(&m, [4]);
        let sel = extrude_faces(&mut m, &top).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (12, 20, 10)
        );
        assert_eq!(sel.faces.to_vec(), vec![4]);
        assert_eq!(sel.verts.count(), 4);
        transform_verts(&mut m, &sel.verts.to_vec(), &Mat4::translation(Vec3::Y));
        assert_closed(&m, 2);
        assert!((m.signed_volume() - 12.0).abs() < 1e-4);
        assert_eq!(m.face_center(4), Vec3::new(0.0, 2.0, 0.0));
        assert_eq!(m.uvs().unwrap().len(), m.corner_count());
    }

    #[test]
    fn extrude_a_region_has_no_inner_walls() {
        let mut m = primitives::grid(3.0, 3.0, 3, 3);
        // Two neighbour quads in the middle row.
        let pair = Selection::from_faces(&m, [3, 4]);
        let sel = extrude_faces(&mut m, &pair).unwrap();
        // 6 border vertices are copied, 6 walls are added.
        assert_eq!((m.vertex_count(), m.face_count()), (16 + 6, 9 + 6));
        assert_eq!(sel.verts.count(), 6);
        transform_verts(&mut m, &sel.verts.to_vec(), &Mat4::translation(Vec3::Y));
        let r = m.validate().unwrap();
        assert!(r.is_manifold(), "{r:?}");
        assert_eq!(r.boundary_edges, 12);
        // The walls face outward: away from the middle of the region.
        let middle = sel.median(&m, SelectMode::Vert).unwrap();
        for f in 9..15 {
            assert!(m.face_normal(f).dot(m.face_center(f) - middle) > 0.0);
        }
    }

    #[test]
    fn extrude_edge_cases() {
        let mut m = primitives::cube(2.0);
        assert!(extrude_faces(&mut m, &Selection::new()).is_err());
        // A whole closed mesh has no border.
        let all = Selection::select_all(&m);
        extrude_faces(&mut m, &all).unwrap();
        assert_eq!(m, primitives::cube(2.0));
        // A lone plane gets four walls and stays open below.
        let mut p = primitives::plane(2.0);
        let all = Selection::select_all(&p);
        let sel = extrude_faces(&mut p, &all).unwrap();
        transform_verts(&mut p, &sel.verts.to_vec(), &Mat4::translation(Vec3::Y));
        assert_eq!((p.vertex_count(), p.face_count()), (8, 5));
        let r = p.validate().unwrap();
        assert!(r.is_manifold());
        assert_eq!(r.boundary_edges, 4);
        // A stale selection does not panic.
        let stale = Selection {
            faces: [0u32, 77].into_iter().collect(),
            ..Selection::new()
        };
        assert!(extrude_faces(&mut p, &stale).is_ok());
    }

    #[test]
    fn extrude_border_edges() {
        let mut m = primitives::plane(2.0);
        let e = m.edge_index(0, 1).unwrap();
        let one = Selection::from_edges(&m, [e]);
        let sel = extrude_edges(&mut m, &one).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (6, 7, 2)
        );
        assert_eq!(sel.edges.count(), 1);
        assert_eq!(sel.verts.to_vec(), vec![4, 5]);
        transform_verts(
            &mut m,
            &sel.verts.to_vec(),
            &Mat4::translation(Vec3::new(0.0, 0.0, -1.0)),
        );
        let r = m.validate().unwrap();
        assert!(r.is_manifold(), "{r:?}");
        assert!(m.face_normal(1).y > 0.999);
        assert!(extrude_edges(&mut m, &Selection::new()).is_err());
    }

    #[test]
    fn inset_one_face() {
        let mut m = primitives::cube(2.0);
        let top = Selection::from_faces(&m, [4]);
        let sel = inset_faces(&mut m, &top, 0.25).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (12, 20, 10)
        );
        assert_closed(&m, 2);
        assert_eq!(sel.faces.to_vec(), vec![4]);
        // The inner face is a square that is 0.25 smaller on each side.
        assert!((m.face_area(4) - 2.25).abs() < 1e-4);
        assert!((m.signed_volume() - 8.0).abs() < 1e-4);
        let uvs = m.face_uvs(4).unwrap();
        assert!(
            uvs.iter()
                .all(|uv| uv[0] > 0.05 && uv[0] < 0.95 && uv[1] > 0.05 && uv[1] < 0.95)
        );
    }

    #[test]
    fn inset_many_faces_and_ngons() {
        let mut m = primitives::cylinder(1.0, 2.0, 8);
        let all = Selection::select_all(&m);
        inset_faces(&mut m, &all, 0.05).unwrap();
        // Each face with n corners adds n vertices and n quads.
        assert_eq!(m.vertex_count(), 16 + 8 * 4 + 2 * 8);
        assert_eq!(m.face_count(), 10 + 8 * 4 + 2 * 8);
        assert_closed(&m, 2);
        assert!(inset_faces(&mut m, &Selection::new(), 0.1).is_err());
    }
}
