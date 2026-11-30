//! A bounding volume hierarchy over triangles, for fast ray casts.
//!
//! The tree is a flat array of nodes. It is built with a binned surface
//! area heuristic, which takes a few milliseconds for 100k triangles. It
//! lives in the object space of the mesh; move the ray into that space
//! (see `Ray::transformed`) instead of rebuilding for a moved object.

use crate::math::{Aabb, Ray, Vec3, slab_test};
use crate::polymesh::PolyMesh;
use crate::render::TriBuffers;

const LEAF_SIZE: usize = 4;
const BINS: usize = 16;
/// Below this depth the build splits in the middle, which bounds the depth
/// of the tree (and the size of the stack that walks it).
const SAH_DEPTH: u32 = 24;
const STACK: usize = 64;

#[derive(Clone, Copy, Debug)]
struct Node {
    min: Vec3,
    max: Vec3,
    /// Inner node: the left child (the right one is next to it).
    /// Leaf: the first triangle.
    first: u32,
    /// The number of triangles of a leaf; 0 for an inner node.
    count: u32,
}

/// Where a ray hit the mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The distance along the ray: the point is `origin + dir * t`.
    pub t: f32,
    /// The triangle, as an index into the triangle list the tree was built
    /// from.
    pub tri: u32,
    /// The mesh face of that triangle.
    pub face: u32,
    pub point: Vec3,
    /// The unit normal of the triangle (by its winding; it does not turn to
    /// face the ray).
    pub normal: Vec3,
}

/// The tree. Build it once per mesh edit; see the module docs.
#[derive(Clone, Debug, Default)]
pub struct Bvh {
    nodes: Vec<Node>,
    /// The triangles in leaf order.
    tris: Vec<[Vec3; 3]>,
    /// Per triangle in leaf order: its index in the source list.
    tri_ids: Vec<u32>,
    faces: Vec<u32>,
}

/// What the build knows about one triangle.
#[derive(Clone, Copy)]
struct Item {
    bounds: Aabb,
    centre: Vec3,
    tri: u32,
}

fn axis(v: Vec3, a: usize) -> f32 {
    [v.x, v.y, v.z][a]
}

fn half_area(b: &Aabb) -> f32 {
    let s = b.size();
    s.x * s.y + s.y * s.z + s.z * s.x
}

impl Bvh {
    /// Builds the tree for the triangles of a mesh.
    pub fn from_mesh(mesh: &PolyMesh) -> Bvh {
        Bvh::from_tris(&mesh.triangulate(crate::render::Normals::Smooth))
    }

    /// Builds the tree for a triangle list. `Hit::tri` is an index into
    /// this list.
    pub fn from_tris(buffers: &TriBuffers) -> Bvh {
        Bvh::build(&buffers.positions, &buffers.indices, &buffers.tri_face)
    }

    /// Builds the tree from raw arrays. `tri_face` may be shorter than the
    /// triangle list; missing entries give the triangle index as the face.
    /// Triangles with an index out of range are skipped.
    pub fn build(positions: &[[f32; 3]], indices: &[u32], tri_face: &[u32]) -> Bvh {
        let corner = |i: u32| positions.get(i as usize).map(|&p| Vec3::from(p));
        let mut source: Vec<[Vec3; 3]> = Vec::with_capacity(indices.len() / 3);
        let mut items: Vec<Item> = Vec::with_capacity(indices.len() / 3);
        for (t, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
            let (Some(a), Some(b), Some(c)) = (corner(tri[0]), corner(tri[1]), corner(tri[2]))
            else {
                continue;
            };
            let bounds = Aabb {
                min: a.min(b).min(c),
                max: a.max(b).max(c),
            };
            items.push(Item {
                bounds,
                centre: bounds.center(),
                tri: t as u32,
            });
            source.push([a, b, c]);
        }
        // `source` is indexed by position in `items` before sorting; keep
        // that index next to the source triangle index.
        let mut order: Vec<(Item, u32)> = items
            .into_iter()
            .enumerate()
            .map(|(i, item)| (item, i as u32))
            .collect();
        let mut bvh = Bvh {
            nodes: Vec::with_capacity(order.len() / 2 + 1),
            ..Bvh::default()
        };
        if order.is_empty() {
            return bvh;
        }
        bvh.nodes.push(Node {
            min: Vec3::ZERO,
            max: Vec3::ZERO,
            first: 0,
            count: 0,
        });
        let len = order.len();
        bvh.build_node(0, &mut order, 0, len, 0);
        bvh.tris = order.iter().map(|&(_, i)| source[i as usize]).collect();
        bvh.tri_ids = order.iter().map(|(item, _)| item.tri).collect();
        bvh.faces = bvh
            .tri_ids
            .iter()
            .map(|&t| tri_face.get(t as usize).copied().unwrap_or(t))
            .collect();
        bvh
    }

    fn build_node(
        &mut self,
        node: usize,
        order: &mut [(Item, u32)],
        first: usize,
        last: usize,
        depth: u32,
    ) {
        let items = &mut order[first..last];
        let mut bounds = Aabb::EMPTY;
        let mut centres = Aabb::EMPTY;
        for (item, _) in items.iter() {
            bounds = bounds.union(&item.bounds);
            centres.grow(item.centre);
        }
        self.nodes[node] = Node {
            min: bounds.min,
            max: bounds.max,
            first: first as u32,
            count: items.len() as u32,
        };
        if items.len() <= LEAF_SIZE {
            return;
        }
        let size = centres.size();
        let a = if size.x >= size.y && size.x >= size.z {
            0
        } else if size.y >= size.z {
            1
        } else {
            2
        };
        let (lo, extent) = (axis(centres.min, a), axis(size, a));
        let mut mid = 0;
        if extent > 0.0 && depth < SAH_DEPTH {
            // Put the triangles in bins along the axis and try every border
            // between bins as the split.
            let bin_of = |item: &Item| {
                (((axis(item.centre, a) - lo) / extent * BINS as f32) as usize).min(BINS - 1)
            };
            let mut bin_bounds = [Aabb::EMPTY; BINS];
            let mut bin_count = [0usize; BINS];
            for (item, _) in items.iter() {
                let b = bin_of(item);
                bin_bounds[b] = bin_bounds[b].union(&item.bounds);
                bin_count[b] += 1;
            }
            // Cost of the right side for each split, from right to left.
            let mut right_cost = [0.0f32; BINS];
            let (mut acc, mut n) = (Aabb::EMPTY, 0);
            for b in (1..BINS).rev() {
                acc = acc.union(&bin_bounds[b]);
                n += bin_count[b];
                right_cost[b] = half_area(&acc) * n as f32;
            }
            let (mut acc, mut n) = (Aabb::EMPTY, 0);
            let (mut best, mut best_cost) = (0, f32::INFINITY);
            for b in 1..BINS {
                acc = acc.union(&bin_bounds[b - 1]);
                n += bin_count[b - 1];
                let cost = half_area(&acc) * n as f32 + right_cost[b];
                if n > 0 && n < items.len() && cost < best_cost {
                    (best, best_cost) = (b, cost);
                }
            }
            if best > 0 {
                // Partition: bins below `best` go left.
                let mut i = 0;
                for j in 0..items.len() {
                    if bin_of(&items[j].0) < best {
                        items.swap(i, j);
                        i += 1;
                    }
                }
                mid = i;
            }
        }
        if mid == 0 || mid == items.len() {
            // No useful split found: cut the list in the middle, sorted
            // along the axis.
            mid = items.len() / 2;
            items.select_nth_unstable_by(mid, |x, y| {
                axis(x.0.centre, a).total_cmp(&axis(y.0.centre, a))
            });
        }
        let left = self.nodes.len();
        let empty = Node {
            min: Vec3::ZERO,
            max: Vec3::ZERO,
            first: 0,
            count: 0,
        };
        self.nodes.push(empty);
        self.nodes.push(empty);
        self.nodes[node].first = left as u32;
        self.nodes[node].count = 0;
        self.build_node(left, order, first, first + mid, depth + 1);
        self.build_node(left + 1, order, first + mid, last, depth + 1);
    }

    pub fn tri_count(&self) -> usize {
        self.tris.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// The box around all triangles.
    pub fn bounds(&self) -> Aabb {
        self.nodes.first().map_or(Aabb::EMPTY, |n| Aabb {
            min: n.min,
            max: n.max,
        })
    }

    /// The nearest hit of a ray. With `cull_backfaces`, triangles that face
    /// away from the ray are ignored.
    pub fn ray_cast(&self, ray: &Ray, cull_backfaces: bool) -> Option<Hit> {
        self.ray_cast_max(ray, f32::INFINITY, cull_backfaces)
    }

    /// The nearest hit with a distance below `max_t`.
    pub fn ray_cast_max(&self, ray: &Ray, max_t: f32, cull_backfaces: bool) -> Option<Hit> {
        let mut best_t = max_t;
        let mut best = usize::MAX;
        self.walk(ray, max_t, |i, limit| {
            match hit_triangle(ray, &self.tris[i], cull_backfaces) {
                Some(t) if t < *limit => {
                    *limit = t;
                    best_t = t;
                    best = i;
                }
                _ => {}
            }
            false
        });
        let [a, b, c] = *self.tris.get(best)?;
        Some(Hit {
            t: best_t,
            tri: self.tri_ids[best],
            face: self.faces[best],
            point: ray.at(best_t),
            normal: (b - a).cross(c - a).normalize(),
        })
    }

    /// True when anything is hit at a distance below `max_t`. Both sides of
    /// a triangle count. This is faster than [`Bvh::ray_cast`] because it
    /// stops at the first hit.
    pub fn any_hit(&self, ray: &Ray, max_t: f32) -> bool {
        let mut found = false;
        self.walk(ray, max_t, |i, limit| {
            found = hit_triangle(ray, &self.tris[i], false).is_some_and(|t| t < *limit);
            found
        });
        found
    }

    /// Visits the triangles whose boxes the ray touches, near boxes first.
    /// `visit` gets the triangle (in leaf order) and the current distance
    /// limit, which it may lower; it returns true to stop.
    fn walk(&self, ray: &Ray, max_t: f32, mut visit: impl FnMut(usize, &mut f32) -> bool) {
        let Some(root) = self.nodes.first() else {
            return;
        };
        let inv = Vec3::new(1.0 / ray.dir.x, 1.0 / ray.dir.y, 1.0 / ray.dir.z);
        let mut limit = max_t;
        if slab_test(root.min, root.max, ray.origin, inv, limit).is_none() {
            return;
        }
        let mut stack = [0u32; STACK];
        let mut top = 0;
        let mut at = 0u32;
        loop {
            let node = &self.nodes[at as usize];
            if node.count > 0 {
                for i in node.first..node.first + node.count {
                    if visit(i as usize, &mut limit) {
                        return;
                    }
                }
            } else {
                let (l, r) = (node.first, node.first + 1);
                let (ln, rn) = (&self.nodes[l as usize], &self.nodes[r as usize]);
                let tl = slab_test(ln.min, ln.max, ray.origin, inv, limit);
                let tr = slab_test(rn.min, rn.max, ray.origin, inv, limit);
                match (tl, tr) {
                    (Some(a), Some(b)) => {
                        // Go into the nearer child; keep the other for
                        // later.
                        let (near, far) = if a <= b { (l, r) } else { (r, l) };
                        if top < STACK {
                            stack[top] = far;
                            top += 1;
                        }
                        at = near;
                        continue;
                    }
                    (Some(_), None) => {
                        at = l;
                        continue;
                    }
                    (None, Some(_)) => {
                        at = r;
                        continue;
                    }
                    (None, None) => {}
                }
            }
            // Take the next waiting node that is still in reach.
            loop {
                if top == 0 {
                    return;
                }
                top -= 1;
                let n = &self.nodes[stack[top] as usize];
                if slab_test(n.min, n.max, ray.origin, inv, limit).is_some() {
                    at = stack[top];
                    break;
                }
            }
        }
    }
}

/// Möller–Trumbore: the distance where the ray hits the triangle, if it
/// does (at a distance above zero).
#[inline]
fn hit_triangle(ray: &Ray, tri: &[Vec3; 3], cull_backfaces: bool) -> Option<f32> {
    let e1 = tri[1] - tri[0];
    let e2 = tri[2] - tri[0];
    let p = ray.dir.cross(e2);
    let det = e1.dot(p);
    // `det` is above zero when the ray meets the front side.
    if det == 0.0 || (cull_backfaces && det < 0.0) {
        return None;
    }
    let inv = 1.0 / det;
    let s = ray.origin - tri[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = ray.dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

#[cfg(test)]
// Tests run natively, so they may time with the standard clock.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::primitives;
    use std::time::Instant;

    #[test]
    fn hits_the_nearest_face_of_a_cube() {
        let cube = primitives::cube(2.0);
        let bvh = Bvh::from_mesh(&cube);
        assert_eq!(bvh.tri_count(), 12);
        assert_eq!(bvh.bounds().size(), Vec3::splat(2.0));
        let ray = Ray::new(Vec3::new(0.2, 0.3, 5.0), -Vec3::Z);
        let hit = bvh.ray_cast(&ray, true).unwrap();
        assert_eq!(hit.face, 0);
        assert!((hit.t - 4.0).abs() < 1e-5);
        assert!(hit.point.distance(Vec3::new(0.2, 0.3, 1.0)) < 1e-5);
        assert_eq!(hit.normal, Vec3::Z);
        // From inside: the front side is culled, the back side is not.
        let inside = Ray::new(Vec3::ZERO, Vec3::X);
        assert!(bvh.ray_cast(&inside, true).is_none());
        let hit = bvh.ray_cast(&inside, false).unwrap();
        assert_eq!(hit.face, 2);
        assert!((hit.t - 1.0).abs() < 1e-5);
        assert!(
            bvh.ray_cast(&Ray::new(Vec3::new(3.0, 0.0, 5.0), -Vec3::Z), false)
                .is_none()
        );
        // Behind the origin does not count.
        assert!(
            bvh.ray_cast(&Ray::new(Vec3::new(0.0, 0.0, 5.0), Vec3::Z), false)
                .is_none()
        );
    }

    #[test]
    fn any_hit_respects_the_distance() {
        let bvh = Bvh::from_mesh(&primitives::cube(2.0));
        let ray = Ray::new(Vec3::new(0.0, 0.0, 5.0), -Vec3::Z);
        assert!(bvh.any_hit(&ray, 4.5));
        assert!(!bvh.any_hit(&ray, 3.9));
        assert!(bvh.ray_cast_max(&ray, 3.9, false).is_none());
        // The direction length scales t.
        let long = Ray::new(ray.origin, ray.dir * 2.0);
        assert!((bvh.ray_cast(&long, false).unwrap().t - 2.0).abs() < 1e-5);
        assert!(!Bvh::default().any_hit(&ray, 100.0));
        assert!(Bvh::build(&[[0.0; 3]], &[0, 1, 2], &[]).is_empty());
    }

    #[test]
    fn matches_brute_force() {
        let mesh = primitives::torus(2.0, 0.7, 40, 20);
        let buffers = mesh.triangulate(crate::render::Normals::Flat);
        let bvh = Bvh::from_tris(&buffers);
        let tri = |t: usize| {
            [0, 1, 2].map(|k| Vec3::from(buffers.positions[buffers.indices[t * 3 + k] as usize]))
        };
        let mut hits = 0;
        for i in 0..400 {
            // Rays from a ring around the torus toward points near it.
            let a = i as f32 * 0.37;
            let origin = Vec3::new(a.cos() * 6.0, (i % 7) as f32 - 3.0, a.sin() * 6.0);
            let target = Vec3::new((a * 1.7).sin() * 2.0, 0.0, (a * 2.3).cos() * 2.0);
            let ray = Ray::new(origin, target - origin);
            let mut best: Option<(f32, usize)> = None;
            for t in 0..buffers.tri_count() {
                if let Some(d) = hit_triangle(&ray, &tri(t), false)
                    && best.is_none_or(|(b, _)| d < b)
                {
                    best = Some((d, t));
                }
            }
            let hit = bvh.ray_cast(&ray, false);
            assert_eq!(hit.map(|h| h.t), best.map(|b| b.0), "ray {i}");
            if let Some(hit) = hit {
                // The reported triangle is the one that was hit.
                assert_eq!(
                    hit_triangle(&ray, &tri(hit.tri as usize), false),
                    Some(hit.t)
                );
                assert_eq!(hit.face, buffers.tri_face[hit.tri as usize]);
                hits += 1;
            }
            assert_eq!(bvh.any_hit(&ray, f32::INFINITY), best.is_some());
        }
        assert!(hits > 100);
    }

    #[test]
    fn build_and_cast_100k_triangles_fast() {
        let mesh = primitives::uv_sphere(1.0, 320, 160);
        let buffers = mesh.triangulate(crate::render::Normals::Smooth);
        assert!(buffers.tri_count() >= 100_000);
        let start = Instant::now();
        let bvh = Bvh::from_tris(&buffers);
        let build = start.elapsed();
        let start = Instant::now();
        let rays = 10_000;
        let mut hits = 0;
        for i in 0..rays {
            let a = i as f32 * 0.01;
            let origin = Vec3::new(a.cos() * 3.0, (a * 0.3).sin() * 0.9, a.sin() * 3.0);
            let ray = Ray::new(origin, Vec3::new(0.0, origin.y, 0.0) - origin);
            hits += bvh.ray_cast(&ray, true).is_some() as u32;
        }
        let cast = start.elapsed() / rays;
        println!(
            "bvh: {} triangles, {} nodes, build {build:?}, ray cast {cast:?}",
            bvh.tri_count(),
            bvh.nodes.len()
        );
        assert_eq!(hits, rays);
        assert!(build.as_millis() < 500, "build took {build:?}");
        assert!(cast.as_micros() < 200, "one ray cast took {cast:?}");
    }
}
