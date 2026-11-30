//! Tools that remove elements: delete, dissolve, merge.

use super::{ToolResult, dedup_loop, ids, mask};
use crate::math::Vec3;
use crate::polymesh::PolyMesh;
use crate::select::Selection;
use crate::util::{FastMap, fast_map};

/// Removes the faces flagged in `dead`. Then removes the vertices of those
/// faces, and the vertices in `also`, that no face uses any more.
pub(super) fn remove_faces(mesh: &mut PolyMesh, dead: &[bool], also: &[u32]) {
    let mut maybe_loose = vec![false; mesh.vertex_count()];
    for (f, face) in mesh.faces().enumerate() {
        if dead[f] {
            for &v in face {
                maybe_loose[v as usize] = true;
            }
        }
    }
    for &v in also {
        maybe_loose[v as usize] = true;
    }
    mesh.retain_faces(|f| !dead[f as usize]);
    let used = mesh.vert_used();
    mesh.remove_verts(|v| maybe_loose[v as usize] && !used[v as usize]);
}

/// Deletes the selected faces.
pub fn delete_faces(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let dead = mask(&sel.faces, mesh.face_count());
    if !dead.contains(&true) {
        return Err("no faces selected");
    }
    remove_faces(mesh, &dead, &[]);
    Ok(Selection::new())
}

/// Deletes the selected edges and the faces that use them.
pub fn delete_edges(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let edges = ids(&sel.edges, mesh.edge_count());
    if edges.is_empty() {
        return Err("no edges selected");
    }
    let mut dead = vec![false; mesh.face_count()];
    for &e in &edges {
        for &f in mesh.edge_faces(e) {
            dead[f as usize] = true;
        }
    }
    remove_faces(mesh, &dead, &[]);
    Ok(Selection::new())
}

/// Deletes the selected vertices and the faces that use them.
pub fn delete_verts(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let verts = ids(&sel.verts, mesh.vertex_count());
    if verts.is_empty() {
        return Err("no vertices selected");
    }
    let mut dead = vec![false; mesh.face_count()];
    for &v in &verts {
        for &f in mesh.vert_faces(v) {
            dead[f as usize] = true;
        }
    }
    remove_faces(mesh, &dead, &verts);
    Ok(Selection::new())
}

/// Removes the selected edges and joins the faces on both sides into one
/// n-gon. Only edges with exactly two faces are dissolved. A group of faces
/// is left alone when the result would not be one simple loop (for example
/// when its faces also share an edge that is not selected).
pub fn dissolve_edges(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let nf = mesh.face_count();
    let mut gone = vec![false; mesh.edge_count()];
    // Union-find over faces.
    let mut parent: Vec<u32> = (0..nf as u32).collect();
    fn root(parent: &mut [u32], mut f: u32) -> u32 {
        while parent[f as usize] != f {
            parent[f as usize] = parent[parent[f as usize] as usize];
            f = parent[f as usize];
        }
        f
    }
    let mut ends: Vec<u32> = Vec::new();
    for e in ids(&sel.edges, mesh.edge_count()) {
        if let &[a, b] = mesh.edge_faces(e)
            && a != b
        {
            gone[e as usize] = true;
            ends.extend(mesh.edge(e));
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            // The lower face index is the root, so a group starts there.
            parent[ra.max(rb) as usize] = ra.min(rb);
        }
    }
    if ends.is_empty() {
        return Err("no edge between two faces selected");
    }
    let roots: Vec<u32> = (0..nf as u32).map(|f| root(&mut parent, f)).collect();
    // Per group root: the half-edges on the outside of the group, as
    // (from, to, uv at from). `None` marks a group that must stay as it is.
    type Border = Vec<(u32, u32, [f32; 2])>;
    let mut borders: FastMap<u32, Option<Border>> = fast_map(ends.len());
    for f in 0..nf as u32 {
        let r = roots[f as usize];
        if r == f && !mesh.face_edges(f).iter().any(|&e| gone[e as usize]) {
            continue; // A face on its own.
        }
        let entry = borders.entry(r).or_insert_with(|| Some(Vec::new()));
        let verts = mesh.face(f);
        let c0 = mesh.face_range(f).start;
        for (i, &e) in mesh.face_edges(f).iter().enumerate() {
            if gone[e as usize] {
                continue;
            }
            let inside = mesh
                .edge_faces(e)
                .iter()
                .filter(|&&g| roots[g as usize] == r)
                .count();
            if inside > 1 {
                *entry = None;
            }
            if let Some(border) = entry {
                border.push((
                    verts[i],
                    verts[(i + 1) % verts.len()],
                    mesh.corner_uv(c0 + i),
                ));
            }
        }
    }
    // Put each border in loop order.
    let mut loops: FastMap<u32, (Vec<u32>, Vec<[f32; 2]>)> = fast_map(borders.len());
    for (&r, border) in &borders {
        let Some(border) = border else { continue };
        let mut next: FastMap<u32, usize> = fast_map(border.len());
        let unique = border
            .iter()
            .enumerate()
            .all(|(i, h)| next.insert(h.0, i).is_none());
        if !unique || border.len() < 3 {
            continue;
        }
        let (mut verts, mut uvs) = (Vec::new(), Vec::new());
        let mut at = 0usize;
        for _ in 0..border.len() {
            verts.push(border[at].0);
            uvs.push(border[at].2);
            match next.get(&border[at].1) {
                Some(&i) => at = i,
                None => break,
            }
        }
        if verts.len() == border.len() && at == 0 {
            loops.insert(r, (verts, uvs));
        }
    }
    let mut out = mesh.empty_like();
    let mut merged: Vec<u32> = Vec::new();
    for f in 0..nf as u32 {
        match loops.get(&roots[f as usize]) {
            Some((verts, uvs)) if roots[f as usize] == f => merged.push(out.push_face(verts, uvs)),
            Some(_) => {}
            None => {
                out.push_face(mesh.face(f), mesh.face_uvs(f).unwrap_or(&[]));
            }
        }
    }
    let used = out.vert_used();
    let mut loose = vec![false; out.vertex_count()];
    for &v in &ends {
        loose[v as usize] = !used[v as usize];
    }
    out.remove_verts(|v| loose[v as usize]);
    *mesh = out;
    Ok(Selection::from_faces(mesh, merged))
}

/// Where merged vertices end up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MergeAt {
    /// The mean of the selected vertices.
    Center,
    /// The position of this vertex (the app passes the first or the last
    /// vertex that the user selected).
    Vertex(u32),
    /// A given point, for example the 3D cursor.
    Point(Vec3),
}

/// Replaces every vertex `v` by `target[v]`. Faces lose corners that became
/// equal neighbours; a face with fewer than three corners left, or with one
/// vertex at two places in its loop, is removed. The replaced vertices are
/// removed. Returns the map from old to new vertex index.
fn weld(mesh: &mut PolyMesh, target: &[u32]) -> Vec<u32> {
    let mut out = mesh.empty_like();
    let (mut verts, mut uvs, mut sorted) = (Vec::new(), Vec::new(), Vec::new());
    for f in 0..mesh.face_count() as u32 {
        verts.clear();
        verts.extend(mesh.face(f).iter().map(|&v| target[v as usize]));
        uvs.clear();
        match mesh.face_uvs(f) {
            Some(u) => uvs.extend_from_slice(u),
            None => uvs.resize(verts.len(), [0.0; 2]),
        }
        dedup_loop(&mut verts, &mut uvs);
        sorted.clone_from(&verts);
        sorted.sort_unstable();
        if verts.len() >= 3 && sorted.windows(2).all(|w| w[0] != w[1]) {
            out.push_face(&verts, &uvs);
        }
    }
    let map = out.remove_verts(|v| target[v as usize] != v);
    *mesh = out;
    target.iter().map(|&t| map[t as usize]).collect()
}

/// Merges the selected vertices into one.
pub fn merge_verts(mesh: &mut PolyMesh, sel: &Selection, at: MergeAt) -> ToolResult {
    let verts = ids(&sel.verts, mesh.vertex_count());
    if verts.len() < 2 {
        return Err("select two or more vertices");
    }
    let point = match at {
        MergeAt::Center => {
            verts.iter().fold(Vec3::ZERO, |s, &v| s + mesh.position(v)) / verts.len() as f32
        }
        MergeAt::Vertex(v) => match mesh.positions().get(v as usize) {
            Some(&p) => p,
            None => return Err("no such vertex"),
        },
        MergeAt::Point(p) => p,
    };
    let keep = verts[0];
    let mut target: Vec<u32> = (0..mesh.vertex_count() as u32).collect();
    for &v in &verts {
        target[v as usize] = keep;
    }
    mesh.positions_mut()[keep as usize] = point;
    let map = weld(mesh, &target);
    Ok(Selection::from_verts(mesh, [map[keep as usize]]))
}

/// Merges selected vertices that are closer than `eps` to each other. A
/// vertex joins the first (lowest index) vertex within `eps`; chains are
/// not followed. Uses a grid, so the cost is linear. Returns the selected
/// vertices that are left.
pub fn merge_by_distance(mesh: &mut PolyMesh, sel: &Selection, eps: f32) -> ToolResult {
    let verts = ids(&sel.verts, mesh.vertex_count());
    if verts.is_empty() {
        return Err("no vertices selected");
    }
    let eps = eps.max(0.0);
    let cell_size = f64::from(eps.max(1e-9));
    let cell = |p: Vec3| -> [i64; 3] {
        [p.x, p.y, p.z].map(|c| (f64::from(c) / cell_size).floor() as i64)
    };
    // Per grid cell: the kept vertices in it, as a linked list.
    let mut heads: FastMap<(i64, i64, i64), u32> = fast_map(verts.len());
    let mut next = vec![u32::MAX; mesh.vertex_count()];
    let mut target: Vec<u32> = (0..mesh.vertex_count() as u32).collect();
    for &v in &verts {
        let p = mesh.position(v);
        if !p.is_finite() {
            continue;
        }
        let c = cell(p);
        let mut found = u32::MAX;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let mut at = heads.get(&(c[0] + dx, c[1] + dy, c[2] + dz)).copied();
                    while let Some(other) = at.filter(|&o| o != u32::MAX) {
                        if other < found && mesh.position(other).distance(p) <= eps {
                            found = other;
                        }
                        at = Some(next[other as usize]);
                    }
                }
            }
        }
        if found != u32::MAX {
            target[v as usize] = found;
        } else {
            next[v as usize] = heads.insert((c[0], c[1], c[2]), v).unwrap_or(u32::MAX);
        }
    }
    let map = weld(mesh, &target);
    let left = verts
        .iter()
        .filter(|&&v| target[v as usize] == v)
        .map(|&v| map[v as usize]);
    Ok(Selection::from_verts(mesh, left))
}

#[cfg(test)]
// Tests run natively, so they may time with the standard clock.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::math::Mat4;
    use crate::primitives;
    use crate::testutil::assert_closed;

    #[test]
    fn delete_faces_drops_loose_verts() {
        let mut m = primitives::grid(2.0, 2.0, 2, 2);
        // Face 0 is a corner quad: one vertex is used by it alone.
        let sel = Selection::from_faces(&m, [0]);
        delete_faces(&mut m, &sel).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (8, 3));
        assert_eq!(m.validate().unwrap().loose_verts, 0);
        assert_eq!(m.uvs().unwrap().len(), 12);
        assert!(delete_faces(&mut m, &Selection::new()).is_err());
        let all = Selection::select_all(&m);
        delete_faces(&mut m, &all).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (0, 0));
    }

    #[test]
    fn delete_verts_and_edges() {
        let mut m = primitives::cube(2.0);
        let sel = Selection::from_verts(&m, [0]);
        delete_verts(&mut m, &sel).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (7, 9, 3)
        );
        assert!(m.validate().unwrap().is_manifold());

        let mut m = primitives::cube(2.0);
        let sel = Selection::from_edges(&m, [0]);
        delete_edges(&mut m, &sel).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (8, 4));
        assert_eq!(m.validate().unwrap().boundary_edges, 6);

        // The centre vertex of a 2x2 grid takes everything with it.
        let mut m = primitives::grid(2.0, 2.0, 2, 2);
        let sel = Selection::from_verts(&m, [4]);
        delete_verts(&mut m, &sel).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (0, 0));
    }

    #[test]
    fn dissolve_joins_faces() {
        let mut m = primitives::grid(2.0, 2.0, 2, 2);
        // The four inner edges all end at vertex 4.
        let inner: Vec<u32> = m.vert_edges(4).to_vec();
        let inner = Selection::from_edges(&m, inner);
        let sel = dissolve_edges(&mut m, &inner).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (8, 8, 1)
        );
        assert_eq!(sel.faces.to_vec(), vec![0]);
        assert!(m.face_normal(0).y > 0.999);
        assert!(m.validate().is_ok());

        let mut m = primitives::cube(2.0);
        let e = m.edge_index(6, 7).unwrap();
        let sel = Selection::from_edges(&m, [e]);
        dissolve_edges(&mut m, &sel).unwrap();
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (8, 11, 5)
        );
        assert_closed(&m, 2);
        assert_eq!(m.uvs().unwrap().len(), m.corner_count());
        assert!(dissolve_edges(&mut m, &Selection::new()).is_err());
    }

    #[test]
    fn merge_at_center_collapses_a_face() {
        let mut m = primitives::cube(2.0);
        let top = Selection::from_faces(&m, [4]);
        let sel = merge_verts(&mut m, &top, MergeAt::Center).unwrap();
        // The cube becomes a pyramid: the top face is gone, the sides are
        // triangles.
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (5, 8, 5)
        );
        assert_closed(&m, 2);
        let tip = sel.verts.first().unwrap();
        assert_eq!(m.position(tip), Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(sel.verts.count(), 1);
    }

    #[test]
    fn merge_at_vertex_and_point() {
        let mut m = primitives::cube(2.0);
        let sel = Selection::from_verts(&m, [6, 7]);
        merge_verts(&mut m, &sel, MergeAt::Vertex(7)).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (7, 6));
        assert_eq!(m.position(6), Vec3::new(1.0, 1.0, 1.0));
        assert_closed(&m, 2);
        let sel = Selection::from_verts(&m, [0, 1]);
        merge_verts(&mut m, &sel, MergeAt::Point(Vec3::ZERO)).unwrap();
        assert_eq!(m.position(0), Vec3::ZERO);
        let one = Selection::from_verts(&m, [0]);
        assert!(merge_verts(&mut m, &one, MergeAt::Center).is_err());
        let two = Selection::from_verts(&m, [0, 1]);
        assert!(merge_verts(&mut m, &two, MergeAt::Vertex(99)).is_err());
    }

    #[test]
    fn merge_by_distance_stitches_two_grids() {
        let mut m = primitives::grid(1.0, 1.0, 4, 4);
        let mut right = primitives::grid(1.0, 1.0, 4, 4);
        right.transform(&Mat4::translation(Vec3::new(1.0 + 1e-5, 0.0, 0.0)));
        m.append(&right);
        assert_eq!(m.vertex_count(), 50);
        let all = Selection::select_all(&m);
        let left = merge_by_distance(&mut m, &all, 1e-3).unwrap();
        assert_eq!(m.vertex_count(), 45);
        assert_eq!(left.verts.count(), 45);
        assert_eq!(m.face_count(), 32);
        let r = m.validate().unwrap();
        assert!(r.is_manifold());
        assert_eq!(r.boundary_edges, 24);
        // Nothing more to merge.
        let all = Selection::select_all(&m);
        merge_by_distance(&mut m, &all, 1e-3).unwrap();
        assert_eq!(m.vertex_count(), 45);
    }

    #[test]
    fn merge_by_distance_is_fast() {
        // 160k vertices, each doubled.
        let mut m = primitives::grid(100.0, 100.0, 282, 282);
        let copy = m.clone();
        m.append(&copy);
        let all = Selection::select_all(&m);
        let start = std::time::Instant::now();
        merge_by_distance(&mut m, &all, 1e-4).unwrap();
        let time = start.elapsed();
        println!(
            "merge_by_distance of {} vertices: {time:?}",
            copy.vertex_count() * 2
        );
        assert_eq!(m.vertex_count(), copy.vertex_count());
        assert!(time.as_millis() < 2000);
    }
}
