//! `PolyMesh`: an editable polygon mesh with n-gon faces.
//!
//! The mesh stores vertex positions and, per face, a list of vertex indices
//! (the corners) in counter-clockwise order seen from the front. Optional
//! UVs are stored per face corner. All ids are plain `u32` indices.
//!
//! A mesh may also have its own normals, one per face corner, for example
//! the normals of an imported file. They are kept while the faces and
//! the vertices stay as they are (faces may be removed or turned around,
//! the whole mesh may be transformed). Moving vertices or adding faces
//! drops them: then the normals are made from the faces again.
//!
//! Edges are not stored: an edge exists when a face uses it. The edge table
//! (and who is next to whom) is built on first use and kept until the faces
//! change. Edge indices are stable while the faces do not change; moving
//! vertices keeps them.

use crate::math::{Aabb, Mat4, Vec3};
use crate::util::{FastMap, edge_key, fast_map};
use std::fmt;
use std::ops::Range;
use std::sync::OnceLock;

/// Lists of items per key, packed in two arrays.
#[derive(Clone, Default)]
struct Csr {
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Csr {
    /// Builds the lists for `n` keys. `emit` must call its argument once per
    /// (key, item) pair, and give the same pairs on both calls.
    fn build(n: usize, emit: impl Fn(&mut dyn FnMut(u32, u32))) -> Csr {
        let mut start = vec![0u32; n + 1];
        emit(&mut |key, _| start[key as usize + 1] += 1);
        for i in 0..n {
            start[i + 1] += start[i];
        }
        let mut fill = start.clone();
        let mut items = vec![0u32; start[n] as usize];
        emit(&mut |key, item| {
            let slot = &mut fill[key as usize];
            items[*slot as usize] = item;
            *slot += 1;
        });
        Csr { start, items }
    }

    fn get(&self, key: u32) -> &[u32] {
        let k = key as usize;
        &self.items[self.start[k] as usize..self.start[k + 1] as usize]
    }
}

/// The cached edge table and neighbour lists.
#[derive(Clone)]
struct Topology {
    edges: Vec<[u32; 2]>,
    edge_map: FastMap<u64, u32>,
    /// Per face corner: the edge from this corner to the next one.
    corner_edge: Vec<u32>,
    edge_faces: Csr,
    vert_edges: Csr,
    vert_faces: Csr,
}

/// Element counts of a mesh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub verts: usize,
    pub edges: usize,
    pub faces: usize,
    pub tris: usize,
}

/// What [`PolyMesh::validate`] found in a mesh that is usable but may not be
/// a clean closed surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshReport {
    /// Edges with one face.
    pub boundary_edges: usize,
    /// Edges with more than two faces.
    pub non_manifold_edges: usize,
    /// Edges with two faces that run along the edge in the same direction
    /// (their normals disagree).
    pub inconsistent_edges: usize,
    /// Vertices that no face uses.
    pub loose_verts: usize,
    /// Faces that use the same set of vertices as an earlier face.
    pub duplicate_faces: usize,
}

impl MeshReport {
    /// True for a closed surface with consistent normals and nothing loose.
    pub fn is_closed_manifold(&self) -> bool {
        *self == MeshReport::default()
    }

    /// True when every edge has one or two faces with consistent normals.
    pub fn is_manifold(&self) -> bool {
        self.non_manifold_edges == 0 && self.inconsistent_edges == 0 && self.duplicate_faces == 0
    }
}

/// An editable polygon mesh. See the module docs.
#[derive(Clone)]
pub struct PolyMesh {
    positions: Vec<Vec3>,
    /// Where the corners of each face start; one more entry than faces.
    face_start: Vec<u32>,
    corners: Vec<u32>,
    uvs: Option<Vec<[f32; 2]>>,
    /// The mesh's own unit normals, one per corner (see the module docs).
    normals: Option<Vec<Vec3>>,
    topo: OnceLock<Topology>,
}

impl Default for PolyMesh {
    fn default() -> PolyMesh {
        PolyMesh::new()
    }
}

impl PartialEq for PolyMesh {
    fn eq(&self, o: &PolyMesh) -> bool {
        self.positions == o.positions
            && self.face_start == o.face_start
            && self.corners == o.corners
            && self.uvs == o.uvs
            && self.normals == o.normals
    }
}

impl fmt::Debug for PolyMesh {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PolyMesh")
            .field("positions", &self.positions)
            .field("faces", &self.faces().collect::<Vec<_>>())
            .field("uvs", &self.uvs)
            .field("normals", &self.normals)
            .finish()
    }
}

impl PolyMesh {
    /// An empty mesh without UVs.
    pub fn new() -> PolyMesh {
        PolyMesh {
            positions: Vec::new(),
            face_start: vec![0],
            corners: Vec::new(),
            uvs: None,
            normals: None,
            topo: OnceLock::new(),
        }
    }

    /// An empty mesh that stores UVs.
    pub fn with_uvs() -> PolyMesh {
        PolyMesh {
            uvs: Some(Vec::new()),
            ..PolyMesh::new()
        }
    }

    /// A mesh from positions and faces. Faces that are not valid (fewer than
    /// three corners, or an index out of range) are skipped.
    pub fn from_faces(positions: Vec<Vec3>, faces: &[&[u32]]) -> PolyMesh {
        let mut mesh = PolyMesh {
            positions,
            ..PolyMesh::new()
        };
        for face in faces {
            mesh.add_face(face);
        }
        mesh
    }

    /// A mesh with the same vertices and UV mode but no faces. Tools build
    /// their result in such a mesh.
    pub(crate) fn empty_like(&self) -> PolyMesh {
        PolyMesh {
            positions: self.positions.clone(),
            uvs: self.uvs.as_ref().map(|_| Vec::new()),
            ..PolyMesh::new()
        }
    }

    // ----- sizes and raw data -----

    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    pub fn face_count(&self) -> usize {
        self.face_start.len() - 1
    }

    pub fn edge_count(&self) -> usize {
        self.topo().edges.len()
    }

    /// The number of face corners (the sum of all face sizes).
    pub fn corner_count(&self) -> usize {
        self.corners.len()
    }

    pub fn positions(&self) -> &[Vec3] {
        &self.positions
    }

    /// Moving vertices keeps the edge table. It drops the mesh's own
    /// normals: they would no longer fit.
    pub fn positions_mut(&mut self) -> &mut [Vec3] {
        self.normals = None;
        &mut self.positions
    }

    pub fn position(&self, v: u32) -> Vec3 {
        self.positions[v as usize]
    }

    /// All face corners in one array; see [`PolyMesh::face_range`].
    pub fn corners(&self) -> &[u32] {
        &self.corners
    }

    /// The corner array for edits in place. The caller must keep every face
    /// valid. It drops the mesh's own normals.
    pub(crate) fn corners_mut(&mut self) -> &mut [u32] {
        self.topo.take();
        self.normals = None;
        &mut self.corners
    }

    /// The range of a face in the corner array (and in the UV array).
    pub fn face_range(&self, f: u32) -> Range<usize> {
        self.face_start[f as usize] as usize..self.face_start[f as usize + 1] as usize
    }

    /// The vertices of a face, counter-clockwise seen from the front.
    pub fn face(&self, f: u32) -> &[u32] {
        &self.corners[self.face_range(f)]
    }

    /// All faces in index order.
    pub fn faces(&self) -> impl ExactSizeIterator<Item = &[u32]> + '_ {
        self.face_start
            .windows(2)
            .map(|w| &self.corners[w[0] as usize..w[1] as usize])
    }

    pub fn has_uvs(&self) -> bool {
        self.uvs.is_some()
    }

    /// The UVs of all face corners, in the order of [`PolyMesh::corners`].
    pub fn uvs(&self) -> Option<&[[f32; 2]]> {
        self.uvs.as_deref()
    }

    pub fn uvs_mut(&mut self) -> Option<&mut [[f32; 2]]> {
        self.uvs.as_deref_mut()
    }

    /// The UVs of the corners of one face.
    pub fn face_uvs(&self, f: u32) -> Option<&[[f32; 2]]> {
        self.uvs.as_ref().map(|uvs| &uvs[self.face_range(f)])
    }

    /// The UV of one corner (by index in the corner array), or zero when the
    /// mesh has no UVs.
    pub(crate) fn corner_uv(&self, corner: usize) -> [f32; 2] {
        self.uvs.as_ref().map_or([0.0; 2], |uvs| uvs[corner])
    }

    /// Replaces all UVs. Returns false (and changes nothing) when the length
    /// is not the corner count. `None` removes the UVs.
    pub fn set_uvs(&mut self, uvs: Option<Vec<[f32; 2]>>) -> bool {
        if uvs.as_ref().is_some_and(|u| u.len() != self.corners.len()) {
            return false;
        }
        self.uvs = uvs;
        true
    }

    pub fn has_normals(&self) -> bool {
        self.normals.is_some()
    }

    /// The mesh's own normals, one per corner in the order of
    /// [`PolyMesh::corners`], if it has them.
    pub fn normals(&self) -> Option<&[Vec3]> {
        self.normals.as_deref()
    }

    /// Sets the mesh's own normals, one unit vector per corner. Returns
    /// false (and changes nothing) when the length is not the corner count.
    /// `None` removes them.
    pub fn set_normals(&mut self, normals: Option<Vec<Vec3>>) -> bool {
        if normals.as_ref().is_some_and(|n| n.len() != self.corners.len()) {
            return false;
        }
        self.normals = normals;
        true
    }

    // ----- building -----

    pub fn add_vertex(&mut self, p: Vec3) -> u32 {
        self.positions.push(p);
        (self.positions.len() - 1) as u32
    }

    /// Adds a face. Returns `None` (and adds nothing) for fewer than three
    /// corners or an index out of range. When the mesh has UVs, the new
    /// corners get UV zero.
    pub fn add_face(&mut self, verts: &[u32]) -> Option<u32> {
        let n = self.positions.len() as u32;
        if verts.len() < 3 || verts.iter().any(|&v| v >= n) {
            return None;
        }
        Some(self.push_face(verts, &[]))
    }

    /// Adds a face with one UV per corner. Turns UVs on for the mesh if it
    /// had none (older corners get zero). Missing UVs are zero.
    pub fn add_face_uv(&mut self, verts: &[u32], uvs: &[[f32; 2]]) -> Option<u32> {
        if self.uvs.is_none() {
            self.uvs = Some(vec![[0.0; 2]; self.corners.len()]);
        }
        let face = self.add_face(verts)?;
        let range = self.face_range(face);
        let n = uvs.len().min(verts.len());
        if let Some(all) = &mut self.uvs {
            all[range][..n].copy_from_slice(&uvs[..n]);
        }
        Some(face)
    }

    /// Adds a face without checks. The UVs are used only when the mesh
    /// stores UVs; missing ones are zero. It drops the mesh's own normals.
    pub(crate) fn push_face(&mut self, verts: &[u32], uvs: &[[f32; 2]]) -> u32 {
        self.topo.take();
        self.normals = None;
        self.corners.extend_from_slice(verts);
        if let Some(all) = &mut self.uvs {
            let n = uvs.len().min(verts.len());
            all.extend_from_slice(&uvs[..n]);
            all.resize(self.corners.len(), [0.0; 2]);
        }
        self.face_start.push(self.corners.len() as u32);
        (self.face_start.len() - 2) as u32
    }

    /// Adds all vertices and faces of another mesh. Returns the index of the
    /// first new vertex and of the first new face. Own normals stay only
    /// when both meshes have them (or this one has no faces yet).
    pub fn append(&mut self, other: &PolyMesh) -> (u32, u32) {
        self.topo.take();
        let (v0, f0) = (self.positions.len() as u32, self.face_count() as u32);
        let c0 = self.corners.len() as u32;
        self.normals = match (self.normals.take(), &other.normals) {
            (Some(mut mine), Some(theirs)) => {
                mine.extend_from_slice(theirs);
                Some(mine)
            }
            (None, Some(theirs)) if c0 == 0 => Some(theirs.clone()),
            _ => None,
        };
        if other.uvs.is_some() && self.uvs.is_none() {
            self.uvs = Some(vec![[0.0; 2]; self.corners.len()]);
        }
        self.positions.extend_from_slice(&other.positions);
        self.corners.extend(other.corners.iter().map(|&v| v + v0));
        self.face_start
            .extend(other.face_start[1..].iter().map(|&s| s + c0));
        if let Some(all) = &mut self.uvs {
            match &other.uvs {
                Some(o) => all.extend_from_slice(o),
                None => all.resize(self.corners.len(), [0.0; 2]),
            }
        }
        (v0, f0)
    }

    /// Keeps only the faces for which `keep` is true. The other faces keep
    /// their order, so face `i` moves down by the number of removed faces
    /// before it. Vertices stay.
    pub fn retain_faces(&mut self, mut keep: impl FnMut(u32) -> bool) {
        self.topo.take();
        let mut write = 0usize;
        let mut kept = 0usize;
        for f in 0..self.face_count() {
            let range = self.face_start[f] as usize..self.face_start[f + 1] as usize;
            if !keep(f as u32) {
                continue;
            }
            let len = range.len();
            self.corners.copy_within(range.clone(), write);
            if let Some(uvs) = &mut self.uvs {
                uvs.copy_within(range.clone(), write);
            }
            if let Some(normals) = &mut self.normals {
                normals.copy_within(range, write);
            }
            write += len;
            kept += 1;
            self.face_start[kept] = write as u32;
        }
        self.face_start.truncate(kept + 1);
        self.corners.truncate(write);
        if let Some(uvs) = &mut self.uvs {
            uvs.truncate(write);
        }
        if let Some(normals) = &mut self.normals {
            normals.truncate(write);
        }
    }

    /// Removes the vertices for which `remove` is true, and every face that
    /// uses one of them. Returns the map from old to new vertex index
    /// (`u32::MAX` for a removed vertex).
    pub fn remove_verts(&mut self, remove: impl Fn(u32) -> bool) -> Vec<u32> {
        let mut map = vec![u32::MAX; self.positions.len()];
        let mut next = 0u32;
        for (v, slot) in map.iter_mut().enumerate() {
            if !remove(v as u32) {
                *slot = next;
                self.positions[next as usize] = self.positions[v];
                next += 1;
            }
        }
        if next as usize == map.len() {
            return map;
        }
        self.positions.truncate(next as usize);
        let dead: Vec<bool> = self
            .faces()
            .map(|face| face.iter().any(|&v| map[v as usize] == u32::MAX))
            .collect();
        if dead.contains(&true) {
            self.retain_faces(|f| !dead[f as usize]);
        }
        self.topo.take();
        for c in &mut self.corners {
            *c = map[*c as usize];
        }
        map
    }

    /// Removes the vertices that no face uses. Returns the map from old to
    /// new vertex index (`u32::MAX` for a removed vertex).
    pub fn remove_loose_verts(&mut self) -> Vec<u32> {
        let used = self.vert_used();
        self.remove_verts(|v| !used[v as usize])
    }

    /// Per vertex: does a face use it?
    pub fn vert_used(&self) -> Vec<bool> {
        let mut used = vec![false; self.positions.len()];
        for &v in &self.corners {
            used[v as usize] = true;
        }
        used
    }

    /// Turns a face around: its normal flips. The first corner stays first.
    pub fn reverse_face(&mut self, f: u32) {
        self.topo.take();
        let range = self.face_range(f);
        self.corners[range.start + 1..range.end].reverse();
        if let Some(uvs) = &mut self.uvs {
            uvs[range.start + 1..range.end].reverse();
        }
        if let Some(normals) = &mut self.normals {
            let face = &mut normals[range.clone()];
            face[1..].reverse();
            face.iter_mut().for_each(|n| *n = -*n);
        }
    }

    /// Moves all vertices by a matrix. Own normals turn with the mesh (by
    /// the inverse transpose of the matrix).
    pub fn transform(&mut self, m: &Mat4) {
        for p in &mut self.positions {
            *p = m.transform_point(*p);
        }
        if let Some(normals) = &mut self.normals {
            match m.inverse() {
                Some(inv) => {
                    let it = inv.transpose();
                    normals.iter_mut().for_each(|n| *n = it.transform_vector(*n).normalize());
                }
                None => self.normals = None,
            }
        }
    }

    // ----- topology -----

    fn topo(&self) -> &Topology {
        self.topo.get_or_init(|| self.build_topology())
    }

    fn build_topology(&self) -> Topology {
        let mut edges: Vec<[u32; 2]> = Vec::with_capacity(self.corners.len() / 2 + 16);
        let mut edge_map = fast_map(self.corners.len() / 2 + 16);
        let mut corner_edge = Vec::with_capacity(self.corners.len());
        for face in self.faces() {
            for (i, &a) in face.iter().enumerate() {
                let b = face[(i + 1) % face.len()];
                let id = *edge_map.entry(edge_key(a, b)).or_insert_with(|| {
                    edges.push([a.min(b), a.max(b)]);
                    (edges.len() - 1) as u32
                });
                corner_edge.push(id);
            }
        }
        let starts = &self.face_start;
        let edge_faces = Csr::build(edges.len(), |put| {
            for f in 0..starts.len() - 1 {
                for c in starts[f]..starts[f + 1] {
                    put(corner_edge[c as usize], f as u32);
                }
            }
        });
        let vert_faces = Csr::build(self.positions.len(), |put| {
            for f in 0..starts.len() - 1 {
                for c in starts[f]..starts[f + 1] {
                    put(self.corners[c as usize], f as u32);
                }
            }
        });
        let vert_edges = Csr::build(self.positions.len(), |put| {
            for (e, pair) in edges.iter().enumerate() {
                put(pair[0], e as u32);
                if pair[1] != pair[0] {
                    put(pair[1], e as u32);
                }
            }
        });
        Topology {
            edges,
            edge_map,
            corner_edge,
            edge_faces,
            vert_edges,
            vert_faces,
        }
    }

    /// The unique edges as vertex pairs (lower index first). An edge keeps
    /// its index while the faces do not change. The order is the order of
    /// first use by the faces.
    pub fn edges(&self) -> &[[u32; 2]] {
        &self.topo().edges
    }

    /// The two vertices of an edge.
    pub fn edge(&self, e: u32) -> [u32; 2] {
        self.topo().edges[e as usize]
    }

    /// The edge between two vertices, if a face uses it.
    pub fn edge_index(&self, a: u32, b: u32) -> Option<u32> {
        self.topo().edge_map.get(&edge_key(a, b)).copied()
    }

    /// The faces that use an edge, in face order.
    pub fn edge_faces(&self, e: u32) -> &[u32] {
        self.topo().edge_faces.get(e)
    }

    /// The edges of a face: edge `i` joins corner `i` and corner `i + 1`.
    pub fn face_edges(&self, f: u32) -> &[u32] {
        &self.topo().corner_edge[self.face_range(f)]
    }

    /// The edges that end at a vertex.
    pub fn vert_edges(&self, v: u32) -> &[u32] {
        self.topo().vert_edges.get(v)
    }

    /// The faces that use a vertex, in face order.
    pub fn vert_faces(&self, v: u32) -> &[u32] {
        self.topo().vert_faces.get(v)
    }

    /// True for an edge with exactly one face.
    pub fn is_boundary_edge(&self, e: u32) -> bool {
        self.edge_faces(e).len() == 1
    }

    /// All edges with exactly one face.
    pub fn boundary_edges(&self) -> Vec<u32> {
        (0..self.edge_count() as u32)
            .filter(|&e| self.is_boundary_edge(e))
            .collect()
    }

    // ----- geometry -----

    /// The face normal times twice the face area (Newell's method). It works
    /// for n-gons that are not flat or not convex.
    pub fn face_area_normal(&self, f: u32) -> Vec3 {
        let face = self.face(f);
        let mut n = Vec3::ZERO;
        let mut prev = self.positions[face[face.len() - 1] as usize];
        for &v in face {
            let cur = self.positions[v as usize];
            n.x += (prev.y - cur.y) * (prev.z + cur.z);
            n.y += (prev.z - cur.z) * (prev.x + cur.x);
            n.z += (prev.x - cur.x) * (prev.y + cur.y);
            prev = cur;
        }
        n
    }

    /// The unit normal of a face (zero for a face without area).
    pub fn face_normal(&self, f: u32) -> Vec3 {
        self.face_area_normal(f).normalize()
    }

    pub fn face_area(&self, f: u32) -> f32 {
        self.face_area_normal(f).length() * 0.5
    }

    /// The average of the vertices of a face.
    pub fn face_center(&self, f: u32) -> Vec3 {
        let face = self.face(f);
        let sum = face
            .iter()
            .fold(Vec3::ZERO, |s, &v| s + self.positions[v as usize]);
        sum / face.len() as f32
    }

    /// Smooth vertex normals: the area-weighted mean of the face normals
    /// around each vertex. A loose vertex gets zero.
    pub fn vertex_normals(&self) -> Vec<Vec3> {
        let mut normals = vec![Vec3::ZERO; self.positions.len()];
        for (f, face) in self.faces().enumerate() {
            let n = self.face_area_normal(f as u32);
            for &v in face {
                normals[v as usize] += n;
            }
        }
        for n in &mut normals {
            *n = n.normalize();
        }
        normals
    }

    /// The box around all vertices.
    pub fn bounds(&self) -> Aabb {
        Aabb::from_points(&self.positions)
    }

    pub fn stats(&self) -> Stats {
        Stats {
            verts: self.vertex_count(),
            edges: self.edge_count(),
            faces: self.face_count(),
            tris: self.corners.len() - 2 * self.face_count(),
        }
    }

    /// The volume inside a closed mesh. It is positive when the faces are
    /// counter-clockwise seen from outside, negative when they are flipped.
    pub fn signed_volume(&self) -> f32 {
        (0..self.face_count() as u32)
            .map(|f| self.face_volume(f, Vec3::ZERO))
            .sum()
    }

    /// The signed volume of the pyramid from `apex` to a face.
    pub(crate) fn face_volume(&self, f: u32, apex: Vec3) -> f32 {
        (self.position(self.face(f)[0]) - apex).dot(self.face_area_normal(f)) / 6.0
    }

    /// V - E + F. It is 2 for a closed surface without holes or handles.
    pub fn euler_characteristic(&self) -> i64 {
        self.vertex_count() as i64 - self.edge_count() as i64 + self.face_count() as i64
    }

    /// Checks the mesh. An `Err` means broken data (a face with fewer than
    /// three corners, a vertex twice in one face, an index out of range, a
    /// wrong UV count). An `Ok` report lists things that files may contain
    /// and that the tools accept: open borders, edges with three or more
    /// faces, flipped neighbours, loose vertices, double faces.
    pub fn validate(&self) -> Result<MeshReport, String> {
        let nv = self.positions.len() as u32;
        if let Some(uvs) = &self.uvs
            && uvs.len() != self.corners.len()
        {
            return Err(format!(
                "{} UVs for {} corners",
                uvs.len(),
                self.corners.len()
            ));
        }
        if let Some(normals) = &self.normals
            && normals.len() != self.corners.len()
        {
            return Err(format!(
                "{} normals for {} corners",
                normals.len(),
                self.corners.len()
            ));
        }
        let mut sorted: Vec<u32> = Vec::new();
        // (hash of the sorted vertices, face) to find double faces.
        let mut keys: Vec<(u64, u32)> = Vec::with_capacity(self.face_count());
        for (f, face) in self.faces().enumerate() {
            if face.len() < 3 {
                return Err(format!("face {f} has {} corners", face.len()));
            }
            if let Some(&v) = face.iter().find(|&&v| v >= nv) {
                return Err(format!("face {f} uses vertex {v} of {nv}"));
            }
            sorted.clear();
            sorted.extend_from_slice(face);
            sorted.sort_unstable();
            if sorted.windows(2).any(|w| w[0] == w[1]) {
                return Err(format!("face {f} uses a vertex twice"));
            }
            let hash = sorted.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &v| {
                (h ^ u64::from(v)).wrapping_mul(0x100_0000_01b3)
            });
            keys.push((hash, f as u32));
        }
        let mut report = MeshReport::default();
        keys.sort_unstable();
        let same_verts = |a: u32, b: u32| {
            let (fa, fb) = (self.face(a), self.face(b));
            fa.len() == fb.len() && {
                let mut sa = fa.to_vec();
                let mut sb = fb.to_vec();
                sa.sort_unstable();
                sb.sort_unstable();
                sa == sb
            }
        };
        for w in keys.windows(2) {
            if w[0].0 == w[1].0 && same_verts(w[0].1, w[1].1) {
                report.duplicate_faces += 1;
            }
        }
        // Per edge: how many faces run along it from the lower to the higher
        // vertex.
        let topo = self.topo();
        let mut forward = vec![0u32; topo.edges.len()];
        for face in 0..self.face_count() as u32 {
            let verts = self.face(face);
            for (i, &e) in self.face_edges(face).iter().enumerate() {
                if verts[i] < verts[(i + 1) % verts.len()] {
                    forward[e as usize] += 1;
                }
            }
        }
        for (e, &fwd) in forward.iter().enumerate() {
            match topo.edge_faces.get(e as u32).len() {
                1 => report.boundary_edges += 1,
                2 if fwd != 1 => report.inconsistent_edges += 1,
                2 => {}
                _ => report.non_manifold_edges += 1,
            }
        }
        report.loose_verts = self.vert_used().iter().filter(|&&u| !u).count();
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit square made of two triangles, in the xy plane.
    fn two_tris() -> PolyMesh {
        PolyMesh::from_faces(
            vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y],
            &[&[0, 1, 2], &[0, 2, 3]],
        )
    }

    #[test]
    fn topology_queries() {
        let m = two_tris();
        assert_eq!(
            m.stats(),
            Stats {
                verts: 4,
                edges: 5,
                faces: 2,
                tris: 2
            }
        );
        assert_eq!(m.edges(), &[[0, 1], [1, 2], [0, 2], [2, 3], [0, 3]]);
        assert_eq!(m.edge_index(2, 0), Some(2));
        assert_eq!(m.edge_index(1, 3), None);
        assert_eq!(m.edge_faces(2), &[0, 1]);
        assert_eq!(m.face_edges(1), &[2, 3, 4]);
        assert_eq!(m.vert_faces(0), &[0, 1]);
        assert_eq!(m.vert_edges(0), &[0, 2, 4]);
        assert_eq!(m.boundary_edges(), vec![0, 1, 3, 4]);
        assert_eq!(m.face(1), &[0, 2, 3]);
        assert_eq!(m.faces().count(), 2);
    }

    #[test]
    fn geometry_queries() {
        let m = two_tris();
        assert_eq!(m.face_normal(0), Vec3::Z);
        assert!((m.face_area(0) - 0.5).abs() < 1e-6);
        assert_eq!(m.vertex_normals(), vec![Vec3::Z; 4]);
        assert_eq!(m.bounds().max, Vec3::new(1.0, 1.0, 0.0));
        assert_eq!(m.face_center(1), Vec3::new(1.0 / 3.0, 2.0 / 3.0, 0.0));
        assert_eq!(m.euler_characteristic(), 1);
    }

    #[test]
    fn validate_reports() {
        let mut m = two_tris();
        let r = m.validate().unwrap();
        assert_eq!(r.boundary_edges, 4);
        assert!(r.is_manifold() && !r.is_closed_manifold());
        // A third face on the shared edge makes it non-manifold.
        m.add_vertex(Vec3::Z);
        m.add_face(&[0, 2, 4]);
        assert_eq!(m.validate().unwrap().non_manifold_edges, 1);
        // The same face twice, and a loose vertex.
        let mut m = two_tris();
        m.add_face(&[1, 2, 0]);
        m.add_vertex(Vec3::Z);
        let r = m.validate().unwrap();
        assert_eq!((r.duplicate_faces, r.loose_verts), (1, 1));
        // Flipped neighbour.
        let mut m = two_tris();
        m.reverse_face(1);
        assert_eq!(m.validate().unwrap().inconsistent_edges, 1);
        // Broken data.
        let mut m = two_tris();
        assert_eq!(m.add_face(&[0, 1]), None);
        assert_eq!(m.add_face(&[0, 1, 9]), None);
        m.push_face(&[0, 1, 1], &[]);
        assert!(m.validate().is_err());
    }

    #[test]
    fn editing_keeps_uvs_in_step() {
        let mut m = two_tris();
        m.add_face_uv(&[0, 3, 1], &[[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]]);
        assert_eq!(m.uvs().unwrap().len(), 9);
        assert_eq!(m.face_uvs(2).unwrap()[1], [0.0, 1.0]);
        m.reverse_face(2);
        assert_eq!(m.face(2), &[0, 1, 3]);
        assert_eq!(m.face_uvs(2).unwrap()[2], [0.0, 1.0]);
        m.retain_faces(|f| f != 0);
        assert_eq!(m.face_count(), 2);
        assert_eq!(m.face(0), &[0, 2, 3]);
        assert_eq!(m.face_uvs(1).unwrap()[2], [0.0, 1.0]);
        let map = m.remove_verts(|v| v == 1);
        assert_eq!(map, vec![0, u32::MAX, 1, 2]);
        assert_eq!(m.face_count(), 1);
        assert_eq!(m.face(0), &[0, 1, 2]);
        assert!(m.validate().is_ok());
        assert!(!m.set_uvs(Some(vec![[0.0; 2]; 2])));
    }

    #[test]
    fn own_normals_stay_while_the_surface_stays() {
        let mut m = two_tris();
        let n: Vec<Vec3> = (0..m.corner_count()).map(|i| Vec3::new(0.0, (i as f32 * 0.1).sin(), 1.0).normalize()).collect();
        assert!(!m.set_normals(Some(n[..2].to_vec())), "one per corner");
        assert!(m.set_normals(Some(n.clone())));
        assert!(m.validate().is_ok());
        // turned around: the face's normals turn too, in the corners' order
        m.reverse_face(1);
        assert_eq!(m.normals().unwrap()[3], -n[3]);
        assert_eq!(m.normals().unwrap()[4], -n[5]);
        m.reverse_face(1);
        // removing a face keeps the others' normals
        m.retain_faces(|f| f == 1);
        assert_eq!(m.normals().unwrap(), &n[3..]);
        // a rotation turns them with the mesh
        m.transform(&Mat4::rotation(crate::math::Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2)));
        assert!((m.normals().unwrap()[0] - Vec3::new(n[3].z, n[3].y, -n[3].x)).length() < 1e-5);
        // appending a mesh without normals, moving vertices or adding a face drops them
        let mut a = m.clone();
        a.append(&two_tris());
        assert!(!a.has_normals());
        let mut b = m.clone();
        b.positions_mut()[0] = Vec3::ONE;
        assert!(!b.has_normals());
        m.add_face(&[0, 1, 2]);
        assert!(!m.has_normals());
    }

    #[test]
    fn append_and_loose() {
        let mut a = two_tris();
        let b = two_tris();
        let (v0, f0) = a.append(&b);
        assert_eq!((v0, f0), (4, 2));
        assert_eq!(a.face(3), &[4, 6, 7]);
        a.retain_faces(|f| f < 2);
        let map = a.remove_loose_verts();
        assert_eq!(map[4], u32::MAX);
        assert_eq!(a, two_tris());
        // The cached edge table follows the edit.
        assert_eq!(a.edge_count(), 5);
    }
}
