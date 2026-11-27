//! Selections: bit sets of vertex, edge and face indices.

use crate::math::Vec3;
use crate::polymesh::PolyMesh;

/// A set of `u32` indices, one bit per index. It grows when needed.
#[derive(Clone, Debug, Default)]
pub struct BitSet {
    words: Vec<u64>,
}

impl PartialEq for BitSet {
    fn eq(&self, o: &BitSet) -> bool {
        // Zero words at the end do not count.
        let (short, long) = if self.words.len() <= o.words.len() {
            (self, o)
        } else {
            (o, self)
        };
        long.words[..short.words.len()] == short.words[..]
            && long.words[short.words.len()..].iter().all(|&w| w == 0)
    }
}

impl Eq for BitSet {}

impl BitSet {
    pub fn new() -> BitSet {
        BitSet::default()
    }

    /// The set with all indices in `0..n`.
    pub fn full(n: usize) -> BitSet {
        let mut words = vec![u64::MAX; n / 64];
        if !n.is_multiple_of(64) {
            words.push((1u64 << (n % 64)) - 1);
        }
        BitSet { words }
    }

    pub fn contains(&self, i: u32) -> bool {
        self.words
            .get(i as usize / 64)
            .is_some_and(|w| w >> (i % 64) & 1 == 1)
    }

    /// Adds an index. Returns true when it was not in the set.
    pub fn insert(&mut self, i: u32) -> bool {
        let word = i as usize / 64;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        let bit = 1u64 << (i % 64);
        let new = self.words[word] & bit == 0;
        self.words[word] |= bit;
        new
    }

    /// Removes an index. Returns true when it was in the set.
    pub fn remove(&mut self, i: u32) -> bool {
        let had = self.contains(i);
        if had {
            self.words[i as usize / 64] &= !(1u64 << (i % 64));
        }
        had
    }

    /// Adds or removes an index.
    pub fn set(&mut self, i: u32, on: bool) {
        if on {
            self.insert(i);
        } else {
            self.remove(i);
        }
    }

    /// Flips an index. Returns true when it is now in the set.
    pub fn toggle(&mut self, i: u32) -> bool {
        let on = !self.contains(i);
        self.set(i, on);
        on
    }

    pub fn clear(&mut self) {
        self.words.clear();
    }

    /// The number of indices in the set.
    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|&w| w == 0)
    }

    /// The indices in rising order.
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.words.iter().enumerate().flat_map(|(i, &word)| {
            let mut w = word;
            std::iter::from_fn(move || {
                if w == 0 {
                    return None;
                }
                let bit = w.trailing_zeros();
                w &= w - 1;
                Some(i as u32 * 64 + bit)
            })
        })
    }

    pub fn to_vec(&self) -> Vec<u32> {
        self.iter().collect()
    }

    /// The lowest index in the set.
    pub fn first(&self) -> Option<u32> {
        self.iter().next()
    }

    /// Flips every index in `0..n` and drops the indices from `n` on.
    pub fn invert(&mut self, n: usize) {
        let full = BitSet::full(n);
        self.words.resize(full.words.len(), 0);
        for (w, mask) in self.words.iter_mut().zip(&full.words) {
            *w = !*w & mask;
        }
    }

    /// Drops the indices from `n` on.
    pub fn truncate(&mut self, n: usize) {
        let full = BitSet::full(n);
        self.words.truncate(full.words.len());
        for (w, mask) in self.words.iter_mut().zip(&full.words) {
            *w &= mask;
        }
    }
}

impl FromIterator<u32> for BitSet {
    fn from_iter<I: IntoIterator<Item = u32>>(iter: I) -> BitSet {
        let mut set = BitSet::new();
        set.extend(iter);
        set
    }
}

impl Extend<u32> for BitSet {
    fn extend<I: IntoIterator<Item = u32>>(&mut self, iter: I) {
        for i in iter {
            self.insert(i);
        }
    }
}

/// Which kind of element the user selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectMode {
    Vert,
    Edge,
    Face,
}

/// Selected vertices, edges and faces of one mesh.
///
/// The three sets are independent. Tools read the set that fits them
/// (`extrude_faces` reads `faces`). Call [`Selection::flush`] to make the
/// other two sets follow one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub verts: BitSet,
    pub edges: BitSet,
    pub faces: BitSet,
}

impl Selection {
    pub fn new() -> Selection {
        Selection::default()
    }

    /// A selection of these vertices, flushed to edges and faces.
    pub fn from_verts(mesh: &PolyMesh, verts: impl IntoIterator<Item = u32>) -> Selection {
        Selection::from_mode(mesh, SelectMode::Vert, verts)
    }

    /// A selection of these edges, flushed to vertices and faces.
    pub fn from_edges(mesh: &PolyMesh, edges: impl IntoIterator<Item = u32>) -> Selection {
        Selection::from_mode(mesh, SelectMode::Edge, edges)
    }

    /// A selection of these faces, flushed to vertices and edges.
    pub fn from_faces(mesh: &PolyMesh, faces: impl IntoIterator<Item = u32>) -> Selection {
        Selection::from_mode(mesh, SelectMode::Face, faces)
    }

    /// A selection of elements of one kind, flushed to the other kinds.
    pub fn from_mode(
        mesh: &PolyMesh,
        mode: SelectMode,
        items: impl IntoIterator<Item = u32>,
    ) -> Selection {
        let mut sel = Selection::new();
        sel.set_mut(mode).extend(items);
        sel.flush(mesh, mode);
        sel
    }

    /// Everything selected.
    pub fn select_all(mesh: &PolyMesh) -> Selection {
        Selection {
            verts: BitSet::full(mesh.vertex_count()),
            edges: BitSet::full(mesh.edge_count()),
            faces: BitSet::full(mesh.face_count()),
        }
    }

    pub fn clear(&mut self) {
        *self = Selection::new();
    }

    pub fn is_empty(&self) -> bool {
        self.verts.is_empty() && self.edges.is_empty() && self.faces.is_empty()
    }

    /// The set of one mode.
    pub fn set(&self, mode: SelectMode) -> &BitSet {
        match mode {
            SelectMode::Vert => &self.verts,
            SelectMode::Edge => &self.edges,
            SelectMode::Face => &self.faces,
        }
    }

    pub fn set_mut(&mut self, mode: SelectMode) -> &mut BitSet {
        match mode {
            SelectMode::Vert => &mut self.verts,
            SelectMode::Edge => &mut self.edges,
            SelectMode::Face => &mut self.faces,
        }
    }

    /// Makes the other two sets follow the set of `mode`, and drops indices
    /// that the mesh does not have.
    ///
    /// - From vertices: an edge or face is selected when all its vertices
    ///   are.
    /// - From edges: the end vertices are selected; a face is selected when
    ///   all its edges are.
    /// - From faces: the vertices and edges of the faces are selected.
    pub fn flush(&mut self, mesh: &PolyMesh, mode: SelectMode) {
        let all_in = |set: &BitSet, items: &[u32]| items.iter().all(|&i| set.contains(i));
        match mode {
            SelectMode::Vert => {
                self.verts.truncate(mesh.vertex_count());
                let verts = &self.verts;
                self.edges = edge_ids(mesh)
                    .filter(|&e| all_in(verts, &mesh.edge(e)))
                    .collect();
                self.faces = face_ids(mesh)
                    .filter(|&f| all_in(verts, mesh.face(f)))
                    .collect();
            }
            SelectMode::Edge => {
                self.edges.truncate(mesh.edge_count());
                let edges = &self.edges;
                self.verts = edges.iter().flat_map(|e| mesh.edge(e)).collect();
                self.faces = face_ids(mesh)
                    .filter(|&f| all_in(edges, mesh.face_edges(f)))
                    .collect();
            }
            SelectMode::Face => {
                self.faces.truncate(mesh.face_count());
                let faces = &self.faces;
                self.verts = faces
                    .iter()
                    .flat_map(|f| mesh.face(f).iter().copied())
                    .collect();
                self.edges = faces
                    .iter()
                    .flat_map(|f| mesh.face_edges(f).iter().copied())
                    .collect();
            }
        }
    }

    /// Inverts the set of `mode` and flushes it to the other sets.
    pub fn invert(&mut self, mesh: &PolyMesh, mode: SelectMode) {
        let n = match mode {
            SelectMode::Vert => mesh.vertex_count(),
            SelectMode::Edge => mesh.edge_count(),
            SelectMode::Face => mesh.face_count(),
        };
        self.set_mut(mode).invert(n);
        self.flush(mesh, mode);
    }

    /// The vertices that the selected elements of `mode` use.
    pub fn touched_verts(&self, mesh: &PolyMesh, mode: SelectMode) -> BitSet {
        match mode {
            SelectMode::Vert => {
                let mut verts = self.verts.clone();
                verts.truncate(mesh.vertex_count());
                verts
            }
            SelectMode::Edge => {
                let n = mesh.edge_count() as u32;
                self.edges
                    .iter()
                    .take_while(|&e| e < n)
                    .flat_map(|e| mesh.edge(e))
                    .collect()
            }
            SelectMode::Face => {
                let n = mesh.face_count() as u32;
                let faces = self.faces.iter().take_while(|&f| f < n);
                faces.flat_map(|f| mesh.face(f).iter().copied()).collect()
            }
        }
    }

    /// Grows the selection to every connected part that holds a selected
    /// element of `mode` (a flood fill over edges). All three sets are
    /// filled.
    pub fn select_linked(&mut self, mesh: &PolyMesh, mode: SelectMode) {
        let mut reached = self.touched_verts(mesh, mode);
        let mut stack = reached.to_vec();
        while let Some(v) = stack.pop() {
            for &e in mesh.vert_edges(v) {
                for other in mesh.edge(e) {
                    if reached.insert(other) {
                        stack.push(other);
                    }
                }
            }
        }
        self.verts = reached;
        self.flush(mesh, SelectMode::Vert);
    }

    /// The mean position of the vertices that the selected elements of
    /// `mode` use. `None` for an empty selection.
    pub fn median(&self, mesh: &PolyMesh, mode: SelectMode) -> Option<Vec3> {
        let verts = self.touched_verts(mesh, mode);
        let mut sum = Vec3::ZERO;
        let mut n = 0u32;
        for v in verts.iter() {
            sum += mesh.position(v);
            n += 1;
        }
        (n > 0).then(|| sum / n as f32)
    }
}

fn edge_ids(mesh: &PolyMesh) -> impl Iterator<Item = u32> {
    0..mesh.edge_count() as u32
}

fn face_ids(mesh: &PolyMesh) -> impl Iterator<Item = u32> {
    0..mesh.face_count() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;

    #[test]
    fn bitset_basics() {
        let mut s = BitSet::new();
        assert!(s.insert(3));
        assert!(!s.insert(3));
        assert!(s.insert(200));
        assert!(s.contains(200) && !s.contains(199) && !s.contains(100_000));
        assert_eq!(s.count(), 2);
        assert!(!s.toggle(3));
        assert!(s.toggle(64));
        assert_eq!(s.to_vec(), vec![64, 200]);
        assert!(s.remove(200) && !s.remove(200));
        assert_eq!(s, [64u32].into_iter().collect());
        s.invert(66);
        assert_eq!(s.count(), 65);
        assert!(!s.contains(64) && s.contains(65) && !s.contains(66));
        assert_eq!(BitSet::full(130).count(), 130);
        s.clear();
        assert!(s.is_empty());
        assert_eq!(s, BitSet::new());
    }

    #[test]
    fn flush_between_modes() {
        let cube = primitives::cube(2.0);
        let sel = Selection::from_faces(&cube, [0]);
        assert_eq!((sel.verts.count(), sel.edges.count()), (4, 4));
        // The four vertices of a face select that face and its edges.
        let back = Selection::from_verts(&cube, sel.verts.iter());
        assert_eq!(back, sel);
        let from_edges = Selection::from_edges(&cube, sel.edges.iter());
        assert_eq!(from_edges, sel);
        // One edge selects two vertices and no face.
        let one = Selection::from_edges(&cube, [0]);
        assert_eq!((one.verts.count(), one.faces.count()), (2, 0));
        // Stale indices are dropped.
        let stale = Selection::from_faces(&cube, [2, 99]);
        assert_eq!(stale.faces.to_vec(), vec![2]);
    }

    #[test]
    fn all_invert_linked_median() {
        let mut two = primitives::cube(2.0);
        let mut other = primitives::cube(2.0);
        other.transform(&crate::math::Mat4::translation(Vec3::new(10.0, 0.0, 0.0)));
        two.append(&other);

        let all = Selection::select_all(&two);
        assert_eq!(
            (all.verts.count(), all.edges.count(), all.faces.count()),
            (16, 24, 12)
        );

        let mut sel = Selection::from_faces(&two, [0]);
        sel.select_linked(&two, SelectMode::Face);
        assert_eq!(
            (sel.verts.count(), sel.edges.count(), sel.faces.count()),
            (8, 12, 6)
        );
        assert_eq!(sel.median(&two, SelectMode::Vert), Some(Vec3::ZERO));

        sel.invert(&two, SelectMode::Face);
        assert_eq!(sel.faces.to_vec(), (6..12).collect::<Vec<u32>>());
        assert_eq!(
            sel.median(&two, SelectMode::Face),
            Some(Vec3::new(10.0, 0.0, 0.0))
        );
        assert_eq!(Selection::new().median(&two, SelectMode::Vert), None);
    }
}
