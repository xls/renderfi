//! Edit tools. Each tool is a function on a mesh that takes the selection
//! and returns the selection to show after the edit (flushed to all three
//! sets), or an error text when it cannot do anything.
//!
//! No tool panics on a stale selection: indices that the mesh does not have
//! are skipped.
//!
//! The mesh has no edges without faces. So when a tool removes faces, the
//! vertices that are left without a face are removed too.

mod bevel;
mod cut;
mod extrude;
mod remove;

pub use bevel::bevel_edges;
pub use cut::{loop_cut, subdivide_faces};
pub use extrude::{extrude_edges, extrude_faces, inset_faces};
pub use remove::{
    MergeAt, delete_edges, delete_faces, delete_verts, dissolve_edges, merge_by_distance,
    merge_verts,
};

use crate::math::{Mat4, Vec3};
use crate::polymesh::PolyMesh;
use crate::select::{BitSet, Selection};

/// What a tool returns: the new selection, or why it did nothing.
pub type ToolResult = Result<Selection, &'static str>;

/// The indices of a set that are below `n`.
fn ids(set: &BitSet, n: usize) -> Vec<u32> {
    set.iter().take_while(|&i| (i as usize) < n).collect()
}

/// A flag per index in `0..n`: is it in the set?
fn mask(set: &BitSet, n: usize) -> Vec<bool> {
    let mut mask = vec![false; n];
    for i in ids(set, n) {
        mask[i as usize] = true;
    }
    mask
}

/// The index of `item` in a small list.
fn index_of(list: &[u32], item: u32) -> Option<usize> {
    list.iter().position(|&x| x == item)
}

fn lerp_uv(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Removes repeated neighbours from a face loop (also last against first).
/// `uvs` follows along.
pub(crate) fn dedup_loop(verts: &mut Vec<u32>, uvs: &mut Vec<[f32; 2]>) {
    let mut write = 0;
    for read in 0..verts.len() {
        if write > 0 && verts[write - 1] == verts[read] {
            continue;
        }
        verts[write] = verts[read];
        uvs[write] = uvs[read];
        write += 1;
    }
    while write > 1 && verts[0] == verts[write - 1] {
        write -= 1;
    }
    verts.truncate(write);
    uvs.truncate(write);
}

/// Moves the listed vertices by a matrix. Indices out of range are skipped.
pub fn transform_verts(mesh: &mut PolyMesh, verts: &[u32], m: &Mat4) {
    let positions = mesh.positions_mut();
    for &v in verts {
        if let Some(p) = positions.get_mut(v as usize) {
            *p = m.transform_point(*p);
        }
    }
}

/// The positions of the listed vertices (zero for an index out of range).
pub fn read_positions(mesh: &PolyMesh, verts: &[u32]) -> Vec<Vec3> {
    let positions = mesh.positions();
    verts
        .iter()
        .map(|&v| positions.get(v as usize).copied().unwrap_or(Vec3::ZERO))
        .collect()
}

/// Writes positions back: `positions[i]` goes to vertex `verts[i]`. The
/// gizmo calls this every frame of a drag; undo stores the old and the new
/// list.
pub fn write_positions(mesh: &mut PolyMesh, verts: &[u32], positions: &[Vec3]) {
    let all = mesh.positions_mut();
    for (&v, &p) in verts.iter().zip(positions) {
        if let Some(slot) = all.get_mut(v as usize) {
            *slot = p;
        }
    }
}

/// Flips the normals of the selected faces.
pub fn flip_normals(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let faces = ids(&sel.faces, mesh.face_count());
    if faces.is_empty() {
        return Err("no faces selected");
    }
    for &f in &faces {
        mesh.reverse_face(f);
    }
    Ok(Selection::from_faces(mesh, faces))
}

/// Makes the normals consistent and outward. Works on every connected part
/// that holds a selected face, or on the whole mesh when no face is
/// selected. Faces are "connected" over edges with exactly two faces.
/// "Outward" means a positive volume, measured from the centre of the part;
/// for an open part this is a good guess, not a proof.
pub fn recalc_normals(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let nf = mesh.face_count();
    let mut seeds = ids(&sel.faces, nf);
    if seeds.is_empty() {
        seeds = (0..nf as u32).collect();
    }
    // Does the face run along its edge `i` from the lower to the higher
    // vertex?
    let forward = |f: u32, i: usize| {
        let verts = mesh.face(f);
        verts[i] < verts[(i + 1) % verts.len()]
    };
    let mut visited = vec![false; nf];
    let mut flip = vec![false; nf];
    let mut part: Vec<u32> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for &seed in &seeds {
        if visited[seed as usize] {
            continue;
        }
        visited[seed as usize] = true;
        part.clear();
        stack.push(seed);
        while let Some(f) = stack.pop() {
            part.push(f);
            for (i, &e) in mesh.face_edges(f).iter().enumerate() {
                let &[a, b] = mesh.edge_faces(e) else {
                    continue;
                };
                let g = if a == f { b } else { a };
                if g == f || visited[g as usize] {
                    continue;
                }
                let Some(j) = index_of(mesh.face_edges(g), e) else {
                    continue;
                };
                // Good neighbours run along the shared edge in opposite
                // directions.
                let f_forward = forward(f, i) != flip[f as usize];
                flip[g as usize] = forward(g, j) == f_forward;
                visited[g as usize] = true;
                stack.push(g);
            }
        }
        let centre = part
            .iter()
            .fold(Vec3::ZERO, |s, &f| s + mesh.face_center(f))
            / part.len() as f32;
        let volume: f32 = part
            .iter()
            .map(|&f| mesh.face_volume(f, centre) * if flip[f as usize] { -1.0 } else { 1.0 })
            .sum();
        if volume < 0.0 {
            for &f in &part {
                flip[f as usize] = !flip[f as usize];
            }
        }
    }
    for f in 0..nf as u32 {
        if flip[f as usize] {
            mesh.reverse_face(f);
        }
    }
    Ok(Selection::from_faces(mesh, ids(&sel.faces, nf)))
}

/// A new mesh with copies of the given faces and only their vertices.
fn copy_faces(mesh: &PolyMesh, faces: &[u32]) -> PolyMesh {
    let mut part = if mesh.has_uvs() {
        PolyMesh::with_uvs()
    } else {
        PolyMesh::new()
    };
    let mut map = vec![u32::MAX; mesh.vertex_count()];
    let mut verts: Vec<u32> = Vec::new();
    for &f in faces {
        verts.clear();
        for &v in mesh.face(f) {
            if map[v as usize] == u32::MAX {
                map[v as usize] = part.add_vertex(mesh.position(v));
            }
            verts.push(map[v as usize]);
        }
        part.push_face(&verts, mesh.face_uvs(f).unwrap_or(&[]));
    }
    part
}

/// The selection of everything from vertex `v0` and face `f0` on (what
/// [`PolyMesh::append`] added).
fn appended(mesh: &PolyMesh, v0: u32, f0: u32) -> Selection {
    let mut sel = Selection::from_faces(mesh, f0..mesh.face_count() as u32);
    sel.verts.extend(v0..mesh.vertex_count() as u32);
    sel
}

/// Copies the selected faces (with their vertices) in place. Returns the
/// copies selected; the app then moves them.
pub fn duplicate(mesh: &mut PolyMesh, sel: &Selection) -> ToolResult {
    let faces = ids(&sel.faces, mesh.face_count());
    if faces.is_empty() {
        return Err("no faces selected");
    }
    let part = copy_faces(mesh, &faces);
    let (v0, f0) = mesh.append(&part);
    Ok(appended(mesh, v0, f0))
}

/// Moves the selected faces out of the mesh into a new mesh.
pub fn separate(mesh: &mut PolyMesh, sel: &Selection) -> Result<PolyMesh, &'static str> {
    let faces = ids(&sel.faces, mesh.face_count());
    if faces.is_empty() {
        return Err("no faces selected");
    }
    let part = copy_faces(mesh, &faces);
    remove::remove_faces(mesh, &mask(&sel.faces, mesh.face_count()), &[]);
    Ok(part)
}

/// Adds another mesh to this one. `m` takes the other mesh into the space
/// of this one. Returns the added part selected.
pub fn join(mesh: &mut PolyMesh, other: &PolyMesh, m: &Mat4) -> Selection {
    let (v0, f0) = mesh.append(other);
    for p in &mut mesh.positions_mut()[v0 as usize..] {
        *p = m.transform_point(*p);
    }
    appended(mesh, v0, f0)
}

#[cfg(test)]
// Tests run natively, so they may time with the standard clock.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::primitives;
    use crate::testutil::assert_closed;

    #[test]
    fn read_write_transform() {
        let mut cube = primitives::cube(2.0);
        let verts = [0, 3, 99];
        let old = read_positions(&cube, &verts);
        transform_verts(&mut cube, &verts, &Mat4::translation(Vec3::X));
        assert_eq!(cube.position(0), old[0] + Vec3::X);
        assert_eq!(cube.position(1), Vec3::new(1.0, -1.0, -1.0));
        write_positions(&mut cube, &verts, &old);
        assert_eq!(cube, primitives::cube(2.0));
    }

    #[test]
    fn flip_and_recalc() {
        let mut m = primitives::uv_sphere(1.0, 8, 4);
        let good = m.clone();
        let sel = Selection::from_faces(&m, [1, 5, 6, 20]);
        assert!(flip_normals(&mut m, &sel).is_ok());
        assert_eq!(m.edge_count(), good.edge_count());
        assert!(m.validate().unwrap().inconsistent_edges > 0);
        recalc_normals(&mut m, &Selection::new()).unwrap();
        assert_closed(&m, 2);
        assert!(m.signed_volume() > 0.0);
        // A fully inside-out mesh is turned outward.
        let mut inside_out = good.clone();
        flip_normals(&mut inside_out, &Selection::select_all(&good)).unwrap();
        assert!(inside_out.signed_volume() < 0.0);
        recalc_normals(&mut inside_out, &Selection::new()).unwrap();
        assert!(inside_out.signed_volume() > 0.0);
        assert_closed(&inside_out, 2);
        assert!(flip_normals(&mut m, &Selection::new()).is_err());
    }

    #[test]
    fn recalc_only_touches_selected_parts() {
        let mut m = primitives::cube(1.0);
        let mut far = primitives::cube(1.0);
        far.transform(&Mat4::translation(Vec3::new(5.0, 0.0, 0.0)));
        m.append(&far);
        let all = Selection::select_all(&m);
        flip_normals(&mut m, &all).unwrap();
        let one = Selection::from_faces(&m, [7]);
        recalc_normals(&mut m, &one).unwrap();
        assert!(m.face_normal(0).dot(m.face_center(0)) < 0.0);
        let c = m.face_center(6) - Vec3::new(5.0, 0.0, 0.0);
        assert!(m.face_normal(6).dot(c) > 0.0);
    }

    /// Runs every tool that takes a selection.
    fn run_all(mesh: &PolyMesh, sel: &Selection) {
        type Tool = fn(&mut PolyMesh, &Selection) -> ToolResult;
        let tools: [Tool; 16] = [
            extrude_faces,
            extrude_edges,
            |m, s| inset_faces(m, s, 0.1),
            |m, s| bevel_edges(m, s, 0.1),
            |m, s| subdivide_faces(m, s, 2),
            |m, s| merge_verts(m, s, MergeAt::Center),
            |m, s| merge_by_distance(m, s, 0.5),
            delete_verts,
            delete_edges,
            delete_faces,
            dissolve_edges,
            flip_normals,
            recalc_normals,
            duplicate,
            |m, s| separate(m, s).map(|_| Selection::new()),
            |m, s| loop_cut(m, s.edges.first().unwrap_or(0), 2),
        ];
        for (i, tool) in tools.iter().enumerate() {
            let mut copy = mesh.clone();
            if let Ok(after) = tool(&mut copy, sel) {
                assert!(copy.validate().is_ok(), "tool {i}: {:?}", copy.validate());
                // The returned selection fits the new mesh.
                assert!(
                    after
                        .verts
                        .iter()
                        .all(|v| (v as usize) < copy.vertex_count()),
                    "tool {i}"
                );
                assert!(
                    after.edges.iter().all(|e| (e as usize) < copy.edge_count()),
                    "tool {i}"
                );
                assert!(
                    after.faces.iter().all(|f| (f as usize) < copy.face_count()),
                    "tool {i}"
                );
            }
        }
    }

    #[test]
    fn no_tool_panics_on_odd_input() {
        // Indices that the mesh does not have, in all three sets.
        let stale = Selection {
            verts: [0u32, 3, 500, 100_000].into_iter().collect(),
            edges: [1u32, 2, 700, 100_000].into_iter().collect(),
            faces: [0u32, 5, 900, 100_000].into_iter().collect(),
        };
        let mut open_box = primitives::cube(2.0);
        open_box.retain_faces(|f| f != 4);
        // Three faces on one edge.
        let mut fin = primitives::grid(2.0, 1.0, 2, 1);
        let tip = fin.add_vertex(Vec3::new(0.0, 1.0, 0.0));
        fin.add_face(&[1, 4, tip]);
        let meshes = [
            PolyMesh::new(),
            primitives::cube(2.0),
            open_box,
            fin,
            primitives::uv_sphere(1.0, 6, 4),
            primitives::cylinder(1.0, 1.0, 5),
        ];
        for mesh in &meshes {
            run_all(mesh, &stale);
            run_all(mesh, &Selection::new());
            run_all(mesh, &Selection::select_all(mesh));
            for f in 0..mesh.face_count().min(3) as u32 {
                run_all(mesh, &Selection::from_faces(mesh, [f]));
            }
            for e in 0..mesh.edge_count().min(4) as u32 {
                run_all(mesh, &Selection::from_edges(mesh, [e]));
            }
        }
    }

    #[test]
    fn tools_stay_fast_on_100k_faces() {
        let grid = primitives::grid(100.0, 100.0, 320, 320);
        // Every second column of quads, so there is a lot of border.
        let stripes =
            Selection::from_faces(&grid, (0..grid.face_count() as u32).filter(|f| f % 2 == 0));
        let all = Selection::select_all(&grid);
        let time = |what: &str,
                    sel: &Selection,
                    tool: &dyn Fn(&mut PolyMesh, &Selection) -> ToolResult| {
            let mut mesh = grid.clone();
            let start = std::time::Instant::now();
            tool(&mut mesh, sel).unwrap();
            let took = start.elapsed();
            println!("tools: {what} on {} faces: {took:?}", grid.face_count());
            assert!(took.as_millis() < 1500, "{what} took {took:?}");
            assert!(mesh.validate().is_ok(), "{what}");
        };
        time("extrude_faces", &stripes, &|m, s| extrude_faces(m, s));
        time("inset_faces", &stripes, &|m, s| inset_faces(m, s, 0.01));
        time("subdivide_faces", &stripes, &|m, s| {
            subdivide_faces(m, s, 1)
        });
        time("bevel_edges", &all, &|m, s| bevel_edges(m, s, 0.01));
        time("dissolve_edges", &stripes, &|m, s| dissolve_edges(m, s));
        time("delete_faces", &stripes, &|m, s| delete_faces(m, s));
        time("merge_by_distance", &all, &|m, s| {
            merge_by_distance(m, s, 0.01)
        });
        time("recalc_normals", &all, &|m, s| recalc_normals(m, s));
        time("duplicate", &stripes, &|m, s| duplicate(m, s));
        time("loop_cut", &all, &|m, _| loop_cut(m, 0, 2));
        let start = std::time::Instant::now();
        let buffers = grid.triangulate(crate::render::Normals::Flat);
        println!(
            "tools: triangulate (flat) {} triangles: {:?}",
            buffers.tri_count(),
            start.elapsed()
        );
        // An edit drops the cached edge table, so this builds it again.
        let mut fresh = grid.clone();
        fresh.retain_faces(|_| true);
        let start = std::time::Instant::now();
        let edges = fresh.edge_count();
        println!("tools: edge table of {edges} edges: {:?}", start.elapsed());
    }

    #[test]
    fn duplicate_separate_join() {
        let mut m = primitives::cube(2.0);
        let top = Selection::from_faces(&m, [4]);
        let sel = duplicate(&mut m, &top).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (12, 7));
        assert_eq!(sel.faces.to_vec(), vec![6]);
        assert_eq!(sel.verts.to_vec(), vec![8, 9, 10, 11]);
        assert_eq!(m.face_uvs(6), m.face_uvs(4));
        assert!(m.validate().is_ok());

        let part = separate(&mut m, &sel).unwrap();
        assert_eq!(m, primitives::cube(2.0));
        assert_eq!((part.vertex_count(), part.face_count()), (4, 1));
        assert_eq!(part.face_normal(0), Vec3::Y);

        let everything = Selection::select_all(&m);
        let all = separate(&mut m, &everything).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (0, 0));
        assert_closed(&all, 2);

        let mut a = primitives::cube(1.0);
        let added = join(&mut a, &all, &Mat4::translation(Vec3::new(4.0, 0.0, 0.0)));
        assert_eq!(added.faces.count(), 6);
        assert_eq!(
            added.median(&a, crate::SelectMode::Vert),
            Some(Vec3::new(4.0, 0.0, 0.0))
        );
        assert_eq!(a.validate().unwrap(), Default::default());
    }
}
