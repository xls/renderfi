//! Picking from screen positions.
//!
//! Everything here takes plain matrices, so it runs without a window.
//! Screen positions are in pixels with the origin at the top left and y
//! down. Clip space has y up (`ndc.y = +1` is the top row) and depth from 0
//! (near) to 1 (far), as `Mat4::perspective` and `Mat4::orthographic` make
//! it.
//!
//! "Hidden" means hidden by the mesh itself: a ray from the camera to the
//! element hits a triangle first. Other objects do not hide anything here.

use crate::bvh::{Bvh, Hit};
use crate::math::{Mat4, Ray, Vec3};
use crate::polymesh::PolyMesh;
use crate::select::SelectMode;

/// How much nearer than the element a triangle must be to hide it, as a
/// share of the distance from the near plane.
const BIAS: f32 = 1e-4;
/// Clip points with a smaller w are behind the camera.
const MIN_W: f32 = 1e-6;

/// A camera and its viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Projection * view: world space to clip space.
    pub view_proj: Mat4,
    /// The viewport size in pixels.
    pub width: f32,
    pub height: f32,
}

impl View {
    pub fn new(view_proj: Mat4, width: f32, height: f32) -> View {
        View {
            view_proj,
            width,
            height,
        }
    }

    /// The pixel position and depth (0 near, 1 far) of a world point, or
    /// `None` when it is behind the camera. The position may be outside the
    /// viewport, and the depth outside 0..1.
    pub fn project(&self, world: Vec3) -> Option<(f32, f32, f32)> {
        let [x, y, z, w] = self.view_proj.transform4(world);
        (w > MIN_W).then(|| self.to_screen(x / w, y / w, z / w))
    }

    fn to_screen(self, x: f32, y: f32, z: f32) -> (f32, f32, f32) {
        (
            (x * 0.5 + 0.5) * self.width,
            (0.5 - y * 0.5) * self.height,
            z,
        )
    }

    /// The world point at a pixel position and depth (0 near, 1 far).
    /// `None` when the matrix cannot be inverted.
    pub fn unproject(&self, x: f32, y: f32, depth: f32) -> Option<Vec3> {
        Some(unproject(&self.view_proj.inverse()?, self, x, y, depth))
    }

    /// The world ray through a pixel, from the near plane toward the far
    /// plane, with a unit direction. It works for perspective and
    /// orthographic cameras. A matrix that cannot be inverted gives a ray
    /// along -z from the origin.
    pub fn ray(&self, x: f32, y: f32) -> Ray {
        match self.view_proj.inverse() {
            Some(inv) => {
                let near = unproject(&inv, self, x, y, 0.0);
                Ray::new(near, (unproject(&inv, self, x, y, 1.0) - near).normalize())
            }
            None => Ray::new(Vec3::ZERO, -Vec3::Z),
        }
    }
}

fn unproject(inverse: &Mat4, view: &View, x: f32, y: f32, depth: f32) -> Vec3 {
    let ndc = Vec3::new(
        x / view.width * 2.0 - 1.0,
        1.0 - y / view.height * 2.0,
        depth,
    );
    inverse.project_point(ndc)
}

/// A mesh to pick in: the mesh, a tree built from the same mesh, and the
/// matrix from its object space to world space.
#[derive(Clone, Copy, Debug)]
pub struct PickTarget<'a> {
    pub mesh: &'a PolyMesh,
    pub bvh: &'a Bvh,
    pub model: Mat4,
}

/// A picked element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pick {
    /// The vertex, edge or face index.
    pub index: u32,
    /// The picked point in world space: the vertex, the nearest point of
    /// the edge, or the point of the face under the pointer.
    pub point: Vec3,
    /// How far the element is from the pointer in pixels (0 for a face).
    pub distance_px: f32,
    /// The depth of `point` (0 near, 1 far).
    pub depth: f32,
}

/// Object space <-> screen for one target.
struct Lens<'a> {
    target: &'a PickTarget<'a>,
    /// The view with object space to clip space as its matrix.
    view: View,
    inverse: Mat4,
}

impl<'a> Lens<'a> {
    fn new(target: &'a PickTarget<'a>, view: &View) -> Option<Lens<'a>> {
        let mvp = view.view_proj.mul(&target.model);
        Some(Lens {
            target,
            view: View {
                view_proj: mvp,
                ..*view
            },
            inverse: mvp.inverse()?,
        })
    }

    /// The object-space point on the near plane at a pixel.
    fn near(&self, x: f32, y: f32) -> Vec3 {
        unproject(&self.inverse, &self.view, x, y, 0.0)
    }

    /// The ray from the near plane at pixel (x, y) to the object-space
    /// point `p`; `p` is at distance 1.
    fn ray_to(&self, x: f32, y: f32, p: Vec3) -> Ray {
        let near = self.near(x, y);
        Ray::new(near, p - near)
    }

    /// Is the object-space point `p`, seen at pixel (x, y), not hidden by
    /// the mesh?
    fn sees(&self, x: f32, y: f32, p: Vec3) -> bool {
        !self.target.bvh.any_hit(&self.ray_to(x, y, p), 1.0 - BIAS)
    }

    /// Is face `f` the first thing the camera sees toward the point `p` of
    /// that face? A face may be bent, so `p` (its centre) can sit a little
    /// behind the face's own triangles; those do not hide it.
    fn sees_face(&self, x: f32, y: f32, p: Vec3, f: u32) -> bool {
        match self
            .target
            .bvh
            .ray_cast_max(&self.ray_to(x, y, p), 1.0 - BIAS, false)
        {
            Some(hit) => hit.face == f,
            None => true,
        }
    }

    fn pick(&self, index: u32, p: Vec3, distance_px: f32) -> Pick {
        let depth = self.view.project(p).map_or(0.0, |s| s.2);
        Pick {
            index,
            point: self.target.model.transform_point(p),
            distance_px,
            depth,
        }
    }

    /// The screen position of every vertex (`None` behind the camera).
    fn project_all(&self) -> Vec<Option<(f32, f32, f32)>> {
        self.target
            .mesh
            .positions()
            .iter()
            .map(|&p| self.view.project(p))
            .collect()
    }
}

/// The face under the pointer: the first face the ray through the pixel
/// hits, from either side. `Pick::point` is the hit point.
pub fn pick_face(target: &PickTarget, view: &View, x: f32, y: f32) -> Option<Pick> {
    let lens = Lens::new(target, view)?;
    let near = lens.near(x, y);
    let far = unproject(&lens.inverse, &lens.view, x, y, 1.0);
    let ray = Ray::new(near, far - near);
    let hit = target.bvh.ray_cast(&ray, false)?;
    Some(lens.pick(hit.face, hit.point, 0.0))
}

/// The vertex nearest to the pointer on screen, within `radius_px`. With
/// `xray == false`, hidden vertices are skipped.
pub fn pick_vertex(
    target: &PickTarget,
    view: &View,
    x: f32,
    y: f32,
    radius_px: f32,
    xray: bool,
) -> Option<Pick> {
    let lens = Lens::new(target, view)?;
    // (distance, depth, vertex) of the vertices in reach, nearest first.
    let mut near: Vec<(f32, f32, u32)> = Vec::new();
    for (v, &p) in target.mesh.positions().iter().enumerate() {
        if let Some((sx, sy, depth)) = lens.view.project(p) {
            let d = (sx - x).hypot(sy - y);
            if d <= radius_px {
                near.push((d, depth, v as u32));
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    near.into_iter().find_map(|(d, _, v)| {
        let p = target.mesh.position(v);
        let (sx, sy, _) = lens.view.project(p)?;
        (xray || lens.sees(sx, sy, p)).then(|| lens.pick(v, p, d))
    })
}

/// The edge nearest to the pointer on screen, within `radius_px`. With
/// `xray == false`, an edge is skipped when its point nearest to the
/// pointer is hidden.
pub fn pick_edge(
    target: &PickTarget,
    view: &View,
    x: f32,
    y: f32,
    radius_px: f32,
    xray: bool,
) -> Option<Pick> {
    let lens = Lens::new(target, view)?;
    let mesh = target.mesh;
    let clip: Vec<[f32; 4]> = mesh
        .positions()
        .iter()
        .map(|&p| lens.view.view_proj.transform4(p))
        .collect();
    // Screen positions for a quick test; NaN behind the camera.
    let screen: Vec<[f32; 2]> = clip
        .iter()
        .map(|c| {
            let w = if c[3] > MIN_W { c[3] } else { f32::NAN };
            let (sx, sy, _) = lens.view.to_screen(c[0] / w, c[1] / w, 0.0);
            [sx, sy]
        })
        .collect();
    // (distance, depth, edge, share of the way from end a to end b).
    let mut near: Vec<(f32, f32, u32, f32)> = Vec::new();
    for (e, &[a, b]) in mesh.edges().iter().enumerate() {
        // Most edges are far from the pointer: both ends on one side of
        // it. A NaN fails every test here and goes on to the full check.
        let (sa, sb) = (screen[a as usize], screen[b as usize]);
        if (sa[0] > x + radius_px && sb[0] > x + radius_px)
            || (sa[0] < x - radius_px && sb[0] < x - radius_px)
            || (sa[1] > y + radius_px && sb[1] > y + radius_px)
            || (sa[1] < y - radius_px && sb[1] < y - radius_px)
        {
            continue;
        }
        let (ca, cb) = (clip[a as usize], clip[b as usize]);
        // The part of the edge in front of the camera, as shares 0..1.
        let (mut ta, mut tb) = (0.0f32, 1.0f32);
        let cut = (MIN_W - ca[3]) / (cb[3] - ca[3]);
        match (ca[3] > MIN_W, cb[3] > MIN_W) {
            (true, true) => {}
            (false, true) => ta = cut,
            (true, false) => tb = cut,
            (false, false) => continue,
        }
        let at = |t: f32| -> [f32; 4] { std::array::from_fn(|k| ca[k] + (cb[k] - ca[k]) * t) };
        let (pa, pb) = (at(ta), at(tb));
        let (ax, ay, _) = lens.view.to_screen(pa[0] / pa[3], pa[1] / pa[3], 0.0);
        let (bx, by, _) = lens.view.to_screen(pb[0] / pb[3], pb[1] / pb[3], 0.0);
        // The nearest point of the screen segment, as a share `s`.
        let (dx, dy) = (bx - ax, by - ay);
        let len_sq = dx * dx + dy * dy;
        let s = if len_sq > 0.0 {
            (((x - ax) * dx + (y - ay) * dy) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = (ax + dx * s - x).hypot(ay + dy * s - y);
        if d > radius_px {
            continue;
        }
        // A share on screen is not the same share in space: undo the
        // perspective with the w values.
        let u = s * pa[3] / ((1.0 - s) * pb[3] + s * pa[3]);
        let t = ta + (tb - ta) * u;
        let c = at(t);
        near.push((d, c[2] / c[3], e as u32, t));
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    near.into_iter().find_map(|(d, _, e, t)| {
        let [a, b] = mesh.edge(e);
        let p = mesh.position(a).lerp(mesh.position(b), t);
        let (sx, sy, _) = lens.view.project(p)?;
        (xray || lens.sees(sx, sy, p)).then(|| lens.pick(e, p, d))
    })
}

/// The elements inside a screen rectangle `[x0, y0, x1, y1]` (any corner
/// order), in rising index order.
///
/// - A vertex counts when it is inside.
/// - An edge counts when both its ends are inside.
/// - A face counts when its centre (the mean of its vertices) is inside.
///
/// With `xray == false`, hidden elements are skipped: a hidden vertex, an
/// edge whose middle is hidden, a face whose centre is hidden.
pub fn box_select(
    target: &PickTarget,
    view: &View,
    mode: SelectMode,
    rect: [f32; 4],
    xray: bool,
) -> Vec<u32> {
    let (x0, x1) = (rect[0].min(rect[2]), rect[0].max(rect[2]));
    let (y0, y1) = (rect[1].min(rect[3]), rect[1].max(rect[3]));
    region_select(target, view, mode, xray, &|x, y| {
        x >= x0 && x <= x1 && y >= y0 && y <= y1
    })
}

/// The elements inside a closed screen polygon (a lasso). The rules are
/// the ones of [`box_select`]. Where the lasso crosses itself, the
/// even-odd rule decides what is inside.
pub fn lasso_select(
    target: &PickTarget,
    view: &View,
    mode: SelectMode,
    polygon: &[[f32; 2]],
    xray: bool,
) -> Vec<u32> {
    if polygon.len() < 3 {
        return Vec::new();
    }
    let (mut lo, mut hi) = (polygon[0], polygon[0]);
    for p in polygon {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    region_select(target, view, mode, xray, &|x, y| {
        x >= lo[0] && x <= hi[0] && y >= lo[1] && y <= hi[1] && in_polygon(polygon, x, y)
    })
}

/// The even-odd test: is the point inside the closed polygon?
fn in_polygon(polygon: &[[f32; 2]], x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut a = polygon[polygon.len() - 1];
    for &b in polygon {
        if (a[1] > y) != (b[1] > y) && x < a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            inside = !inside;
        }
        a = b;
    }
    inside
}

fn region_select(
    target: &PickTarget,
    view: &View,
    mode: SelectMode,
    xray: bool,
    inside: &dyn Fn(f32, f32) -> bool,
) -> Vec<u32> {
    let Some(lens) = Lens::new(target, view) else {
        return Vec::new();
    };
    let mesh = target.mesh;
    let hit = |p: Vec3| lens.view.project(p).filter(|&(x, y, _)| inside(x, y));
    match mode {
        SelectMode::Vert => (0..mesh.vertex_count() as u32)
            .filter(|&v| {
                let p = mesh.position(v);
                hit(p).is_some_and(|(x, y, _)| xray || lens.sees(x, y, p))
            })
            .collect(),
        SelectMode::Edge => {
            let screen = lens.project_all();
            let is_in = |v: u32| screen[v as usize].is_some_and(|(x, y, _)| inside(x, y));
            (0..mesh.edge_count() as u32)
                .filter(|&e| {
                    let [a, b] = mesh.edge(e);
                    is_in(a)
                        && is_in(b)
                        && (xray || {
                            let mid = mesh.position(a).lerp(mesh.position(b), 0.5);
                            lens.view
                                .project(mid)
                                .is_some_and(|(x, y, _)| lens.sees(x, y, mid))
                        })
                })
                .collect()
        }
        SelectMode::Face => (0..mesh.face_count() as u32)
            .filter(|&f| {
                let p = mesh.face_center(f);
                hit(p).is_some_and(|(x, y, _)| xray || lens.sees_face(x, y, p, f))
            })
            .collect(),
    }
}

/// The nearest object that a world ray hits. Each object is a model matrix
/// and the tree of its mesh. Returns the index in `objects` and the hit
/// with `point` and `normal` in world space; `t` is along the world ray.
/// Objects with a matrix that cannot be inverted are skipped.
pub fn pick_object(objects: &[(Mat4, &Bvh)], ray: &Ray) -> Option<(usize, Hit)> {
    let mut best: Option<(usize, Hit)> = None;
    for (i, (model, bvh)) in objects.iter().enumerate() {
        let Some(inverse) = model.inverse() else {
            continue;
        };
        // The same `t` means the same point in both spaces.
        let local = ray.transformed(&inverse);
        let max_t = best.map_or(f32::INFINITY, |(_, hit)| hit.t);
        if let Some(mut hit) = bvh.ray_cast_max(&local, max_t, false) {
            hit.point = ray.at(hit.t);
            // Normals transform with the inverse transpose.
            hit.normal = inverse.transpose().transform_vector(hit.normal).normalize();
            best = Some((i, hit));
        }
    }
    best
}

#[cfg(test)]
// Tests run natively, so they may time with the standard clock.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::primitives;
    use std::time::Instant;

    const W: f32 = 800.0;
    const H: f32 = 600.0;

    /// A camera on the +z axis that looks at the origin.
    fn front_view(ortho: bool) -> View {
        let view = Mat4::look_at(Vec3::new(0.0, 0.0, 6.0), Vec3::ZERO, Vec3::Y);
        let proj = if ortho {
            Mat4::orthographic(-4.0, 4.0, -3.0, 3.0, 0.1, 100.0)
        } else {
            Mat4::perspective(0.9, W / H, 0.1, 100.0)
        };
        View::new(proj * view, W, H)
    }

    #[test]
    fn project_and_ray_agree() {
        for ortho in [false, true] {
            let view = front_view(ortho);
            let (x, y, depth) = view.project(Vec3::ZERO).unwrap();
            assert!((x - 400.0).abs() < 1e-3 && (y - 300.0).abs() < 1e-3);
            assert!(depth > 0.0 && depth < 1.0);
            // Up in the world is up on screen (a smaller y).
            assert!(view.project(Vec3::Y).unwrap().1 < 300.0);
            assert!(view.project(Vec3::X).unwrap().0 > 400.0);
            // The ray through the pixel of a point passes that point.
            let p = Vec3::new(1.0, -0.5, 0.7);
            let (x, y, depth) = view.project(p).unwrap();
            let ray = view.ray(x, y);
            let along = (p - ray.origin).dot(ray.dir);
            assert!(ray.at(along).distance(p) < 1e-3, "ortho {ortho}");
            assert!((ray.dir.length() - 1.0).abs() < 1e-5);
            assert!(view.unproject(x, y, depth).unwrap().distance(p) < 1e-2);
        }
        let view = front_view(false);
        assert!(view.project(Vec3::new(0.0, 0.0, 10.0)).is_none());
        // Orthographic rays are parallel.
        let ortho = front_view(true);
        assert!(
            ortho
                .ray(10.0, 10.0)
                .dir
                .distance(ortho.ray(700.0, 500.0).dir)
                < 1e-5
        );
    }

    #[test]
    fn pick_face_vertex_edge_on_a_cube() {
        let cube = primitives::cube(2.0);
        let bvh = Bvh::from_mesh(&cube);
        let target = PickTarget {
            mesh: &cube,
            bvh: &bvh,
            model: Mat4::IDENTITY,
        };
        for ortho in [false, true] {
            let view = front_view(ortho);
            let face = pick_face(&target, &view, 400.0, 300.0).unwrap();
            assert_eq!(face.index, 0);
            assert!(face.point.distance(Vec3::new(0.0, 0.0, 1.0)) < 1e-3);
            assert!(pick_face(&target, &view, 5.0, 5.0).is_none());

            // Vertex 7 is the front top right corner.
            let (x, y, _) = view.project(Vec3::ONE).unwrap();
            let v = pick_vertex(&target, &view, x + 3.0, y - 2.0, 10.0, false).unwrap();
            assert_eq!(v.index, 7);
            assert!((v.distance_px - 13.0f32.sqrt()).abs() < 1e-2);
            assert_eq!(v.point, Vec3::ONE);
            assert!(pick_vertex(&target, &view, x + 30.0, y, 10.0, false).is_none());

            // In perspective the back corner is behind the front face.
            if !ortho {
                let (bx, by, _) = view.project(Vec3::new(1.0, 1.0, -1.0)).unwrap();
                let hidden = pick_vertex(&target, &view, bx, by, 2.0, false);
                assert_eq!(hidden.map(|p| p.index), None);
                let through = pick_vertex(&target, &view, bx, by, 2.0, true).unwrap();
                assert_eq!(through.index, 3);
            }

            // The top front edge, picked a little above its middle.
            let (ex, ey, _) = view.project(Vec3::new(0.2, 1.0, 1.0)).unwrap();
            let e = pick_edge(&target, &view, ex, ey - 3.0, 8.0, false).unwrap();
            assert_eq!(cube.edge(e.index), [6, 7]);
            assert!(
                e.point.distance(Vec3::new(0.2, 1.0, 1.0)) < 2e-2,
                "{:?}",
                e.point
            );
            assert!((e.distance_px - 3.0).abs() < 1e-2);
            assert!(pick_edge(&target, &view, 400.0, 300.0, 8.0, true).is_none());
        }
    }

    #[test]
    fn hidden_edges_are_skipped_without_xray() {
        let cube = primitives::cube(2.0);
        let bvh = Bvh::from_mesh(&cube);
        let target = PickTarget {
            mesh: &cube,
            bvh: &bvh,
            model: Mat4::IDENTITY,
        };
        let view = front_view(false);
        // In perspective the back face looks smaller: its top edge is
        // inside the front face on screen.
        let (x, y, _) = view.project(Vec3::new(0.0, 1.0, -1.0)).unwrap();
        assert!(pick_edge(&target, &view, x, y, 3.0, false).is_none());
        let e = pick_edge(&target, &view, x, y, 3.0, true).unwrap();
        assert_eq!(cube.edge(e.index), [2, 3]);
    }

    #[test]
    fn model_matrix_moves_the_target() {
        let cube = primitives::cube(2.0);
        let bvh = Bvh::from_mesh(&cube);
        let model = Mat4::from_trs(
            Vec3::new(1.5, 0.5, 0.0),
            crate::math::Quat::from_axis_angle(Vec3::Y, 0.3),
            Vec3::splat(0.5),
        );
        let target = PickTarget {
            mesh: &cube,
            bvh: &bvh,
            model,
        };
        let view = front_view(false);
        let world = model.transform_point(Vec3::ONE);
        let (x, y, _) = view.project(world).unwrap();
        let v = pick_vertex(&target, &view, x, y, 4.0, false).unwrap();
        assert_eq!(v.index, 7);
        assert!(v.point.distance(world) < 1e-5);
        let (cx, cy, _) = view.project(Vec3::new(1.5, 0.5, 0.0)).unwrap();
        assert!(pick_face(&target, &view, cx, cy).is_some());
        assert!(pick_face(&target, &view, 400.0, 300.0).is_none());
    }

    #[test]
    fn box_and_lasso_select() {
        let cube = primitives::cube(2.0);
        let bvh = Bvh::from_mesh(&cube);
        let target = PickTarget {
            mesh: &cube,
            bvh: &bvh,
            model: Mat4::IDENTITY,
        };
        let view = front_view(false);
        let all = [0.0, 0.0, W, H];
        // Seen from the front: the four front vertices, edges and one face.
        assert_eq!(
            box_select(&target, &view, SelectMode::Vert, all, false),
            vec![4, 5, 6, 7]
        );
        assert_eq!(
            box_select(&target, &view, SelectMode::Vert, all, true).len(),
            8
        );
        assert_eq!(
            box_select(&target, &view, SelectMode::Face, all, false),
            vec![0]
        );
        assert_eq!(
            box_select(&target, &view, SelectMode::Face, all, true).len(),
            6
        );
        assert_eq!(
            box_select(&target, &view, SelectMode::Edge, all, false).len(),
            4
        );
        assert_eq!(
            box_select(&target, &view, SelectMode::Edge, all, true).len(),
            12
        );
        // The right half, given with swapped corners.
        let right = [W, H, 401.0, 0.0];
        assert_eq!(
            box_select(&target, &view, SelectMode::Vert, right, false),
            vec![5, 7]
        );
        let edges = box_select(&target, &view, SelectMode::Edge, right, false);
        assert_eq!(edges.len(), 1);
        assert_eq!(cube.edge(edges[0]), [5, 7]);
        // A lasso around the top right corners (front and back).
        let (x, y, _) = view.project(Vec3::ONE).unwrap();
        let lasso = [
            [x - 60.0, y - 20.0],
            [x + 20.0, y - 20.0],
            [x + 20.0, y + 60.0],
            [x - 60.0, y + 60.0],
        ];
        assert_eq!(
            lasso_select(&target, &view, SelectMode::Vert, &lasso, false),
            vec![7]
        );
        assert_eq!(
            lasso_select(&target, &view, SelectMode::Vert, &lasso, true),
            vec![3, 7]
        );
        assert!(lasso_select(&target, &view, SelectMode::Vert, &lasso[..2], true).is_empty());
        // A lasso around the whole view picks the same as the box.
        let wide = [[0.0, 0.0], [W, 0.0], [W, H], [0.0, H]];
        assert_eq!(
            lasso_select(&target, &view, SelectMode::Face, &wide, false),
            vec![0]
        );
    }

    #[test]
    fn nearest_object_wins() {
        let cube = primitives::cube(2.0);
        let bvh = Bvh::from_mesh(&cube);
        let objects = [
            (Mat4::translation(Vec3::new(0.0, 0.0, -5.0)), &bvh),
            (
                Mat4::translation(Vec3::new(0.0, 0.0, 2.0)) * Mat4::scale(Vec3::splat(0.5)),
                &bvh,
            ),
            (Mat4::translation(Vec3::new(9.0, 0.0, 0.0)), &bvh),
            (Mat4([0.0; 16]), &bvh),
        ];
        let ray = Ray::new(Vec3::new(0.1, 0.1, 10.0), -Vec3::Z);
        let (index, hit) = pick_object(&objects, &ray).unwrap();
        assert_eq!(index, 1);
        assert!((hit.t - 7.5).abs() < 1e-4);
        assert!(hit.point.distance(Vec3::new(0.1, 0.1, 2.5)) < 1e-4);
        assert!(hit.normal.distance(Vec3::Z) < 1e-5);
        let miss = Ray::new(Vec3::new(0.0, 20.0, 10.0), -Vec3::Z);
        assert!(pick_object(&objects, &miss).is_none());
    }

    #[test]
    fn picking_100k_triangles_is_fast() {
        let mesh = primitives::uv_sphere(2.0, 320, 160);
        let start = Instant::now();
        let bvh = Bvh::from_mesh(&mesh);
        let build = start.elapsed();
        assert!(bvh.tri_count() >= 100_000);
        let target = PickTarget {
            mesh: &mesh,
            bvh: &bvh,
            model: Mat4::IDENTITY,
        };
        let view = front_view(false);
        let time = |what: &str, run: &dyn Fn(f32, f32) -> bool| {
            let rounds = 20;
            let start = Instant::now();
            let mut found = 0;
            for i in 0..rounds {
                found += run(330.0 + 7.0 * i as f32, 250.0 + 5.0 * i as f32) as u32;
            }
            let each = start.elapsed() / rounds;
            println!("pick: {what} on {} triangles: {each:?}", bvh.tri_count());
            assert_eq!(found, rounds, "{what}");
            each
        };
        println!("pick: tree build with triangulation: {build:?}");
        let face = time("face", &|x, y| pick_face(&target, &view, x, y).is_some());
        let vert = time("vertex", &|x, y| {
            pick_vertex(&target, &view, x, y, 12.0, false).is_some()
        });
        let edge = time("edge", &|x, y| {
            pick_edge(&target, &view, x, y, 12.0, false).is_some()
        });
        let start = Instant::now();
        let boxed = box_select(
            &target,
            &view,
            SelectMode::Face,
            [300.0, 200.0, 500.0, 400.0],
            false,
        );
        println!(
            "pick: box select of {} faces: {:?}",
            boxed.len(),
            start.elapsed()
        );
        assert!(!boxed.is_empty());
        assert!(build.as_millis() < 1000);
        assert!(face.as_micros() < 2000, "face pick took {face:?}");
        assert!(vert.as_millis() < 20, "vertex pick took {vert:?}");
        assert!(edge.as_millis() < 40, "edge pick took {edge:?}");
    }
}
