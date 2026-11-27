//! A camera for 3D views: where a 3D point is on screen, and which ray a
//! screen point looks along.
//!
//! Any app with a 3D view needs these two: to pick what is under the
//! pointer, to drag things in 3D with the mouse, and to keep a label or a
//! toolbar at a 3D point (`renderfi::Anchor3d`). The matrices are the ones
//! a [`Scene3d`](crate::scene3d::Scene3d) draws with, so the numbers match
//! the picture on the CPU path and on every GPU backend.

use crate::soft3d::{Mat4, mat_mul};

/// The view and projection of a 3D view, and its size on screen.
///
/// Screen coordinates are pixels from the top left of the view, y down
/// (the local coordinates of a native widget). Depth is 0 at the near
/// plane and 1 at the far plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// World to camera (`soft3d::look_at`).
    pub view: Mat4,
    /// Camera to clip space: y up, depth 0..1 (`soft3d::perspective`,
    /// `soft3d::orthographic`).
    pub projection: Mat4,
    /// Size of the view in pixels.
    pub width: f32,
    pub height: f32,
}

impl Camera {
    pub fn new(view: Mat4, projection: Mat4, width: f32, height: f32) -> Camera {
        Camera { view, projection, width, height }
    }

    /// World to clip space.
    pub fn view_projection(&self) -> Mat4 {
        mat_mul(&self.projection, &self.view)
    }

    /// True for an orthographic projection (parallel rays).
    pub fn is_orthographic(&self) -> bool {
        self.projection[11] == 0.0
    }

    /// Where the world point `p` is on screen: `[x, y, depth]`. `None`
    /// when the point is behind the camera (or on its plane): it has no
    /// place on screen. A point in front of the camera but outside the
    /// view gives coordinates outside `0..width`, `0..height`; a depth
    /// outside 0..1 is nearer than the near plane or beyond the far one.
    pub fn project(&self, p: [f32; 3]) -> Option<[f32; 3]> {
        let c = transform4(&self.view_projection(), [p[0], p[1], p[2], 1.0]);
        if c[3] <= 1e-6 {
            return None;
        }
        let (x, y, z) = (c[0] / c[3], c[1] / c[3], c[2] / c[3]);
        Some([(x * 0.5 + 0.5) * self.width, (0.5 - y * 0.5) * self.height, z])
    }

    /// The world point at the screen point `(x, y)` and `depth` (0 = near
    /// plane, 1 = far plane): the opposite of [`project`](Self::project).
    /// `None` when the matrices cannot be inverted (a view of size zero).
    pub fn unproject(&self, x: f32, y: f32, depth: f32) -> Option<[f32; 3]> {
        let inverse = invert(&self.view_projection())?;
        let ndc = [x / self.width.max(1e-6) * 2.0 - 1.0, 1.0 - y / self.height.max(1e-6) * 2.0, depth, 1.0];
        let w = transform4(&inverse, ndc);
        (w[3].abs() > 1e-12).then(|| [w[0] / w[3], w[1] / w[3], w[2] / w[3]])
    }

    /// The ray through the screen point `(x, y)`: `(origin, direction)`.
    /// The origin is on the near plane and the direction has unit length.
    /// Works for perspective and orthographic cameras.
    pub fn ray(&self, x: f32, y: f32) -> Option<([f32; 3], [f32; 3])> {
        let (near, far) = (self.unproject(x, y, 0.0)?, self.unproject(x, y, 1.0)?);
        let d = [far[0] - near[0], far[1] - near[1], far[2] - near[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        (len > 1e-12).then(|| (near, [d[0] / len, d[1] / len, d[2] / len]))
    }

    /// How many world units one pixel covers at the world point `p`, so a
    /// handle can keep its size on screen: draw it `pixels *
    /// world_per_pixel(p)` large. `None` when `p` is behind the camera.
    pub fn world_per_pixel(&self, p: [f32; 3]) -> Option<f32> {
        let v = transform4(&self.view, [p[0], p[1], p[2], 1.0]);
        let c = transform4(&self.projection, v);
        if c[3] <= 1e-6 {
            return None;
        }
        // one pixel is 2 / height in clip space; the projection scales y by projection[5]
        Some(2.0 * c[3] / (self.height.max(1e-6) * self.projection[5].abs().max(1e-12)))
    }
}

/// `m * v` for a column-major matrix.
pub fn transform4(m: &Mat4, v: [f32; 4]) -> [f32; 4] {
    let mut r = [0.0; 4];
    for (row, out) in r.iter_mut().enumerate() {
        *out = m[row] * v[0] + m[4 + row] * v[1] + m[8 + row] * v[2] + m[12 + row] * v[3];
    }
    r
}

/// The inverse of a 4x4 matrix. `None` when it has none.
pub fn invert(m: &Mat4) -> Option<Mat4> {
    // Gauss-Jordan with row pivoting, in double precision: view-projection
    // matrices mix large and small numbers
    let mut a = [[0.0f64; 8]; 4];
    for (row, line) in a.iter_mut().enumerate() {
        for col in 0..4 {
            line[col] = m[col * 4 + row] as f64;
        }
        line[4 + row] = 1.0;
    }
    for col in 0..4 {
        let pivot = (col..4).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-30 {
            return None;
        }
        a.swap(col, pivot);
        let k = a[col][col];
        a[col].iter_mut().for_each(|v| *v /= k);
        for row in (0..4).filter(|&r| r != col) {
            let f = a[row][col];
            if f != 0.0 {
                let pivot_row = a[col];
                a[row].iter_mut().zip(pivot_row).for_each(|(v, p)| *v -= f * p);
            }
        }
    }
    Some(std::array::from_fn(|i| a[i % 4][4 + i / 4] as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soft3d::{look_at, orthographic, perspective};

    fn close(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= eps)
    }

    #[test]
    fn a_point_goes_to_the_screen_and_back() {
        let view = look_at([3.0, 2.0, 5.0], [0.0, 0.5, 0.0], [0.0, 1.0, 0.0]);
        for projection in [perspective(0.8, 1.6, 0.1, 100.0), orthographic(3.0, 1.6, 0.1, 100.0)] {
            let cam = Camera::new(view, projection, 800.0, 500.0);
            // what the camera looks at is in the middle of the view
            let mid = cam.project([0.0, 0.5, 0.0]).unwrap();
            assert!((mid[0] - 400.0).abs() < 0.01 && (mid[1] - 250.0).abs() < 0.01, "{mid:?}");
            assert!(mid[2] > 0.0 && mid[2] < 1.0);
            for p in [[1.0, 0.0, -2.0], [-0.7, 1.4, 0.3], [0.0, 0.0, 0.0]] {
                let s = cam.project(p).unwrap();
                assert!(close(cam.unproject(s[0], s[1], s[2]).unwrap(), p, 5e-3), "{p:?}");
                // the ray through its screen point passes the point
                let (o, d) = cam.ray(s[0], s[1]).unwrap();
                let t = (0..3).map(|i| (p[i] - o[i]) * d[i]).sum::<f32>();
                assert!(close([o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t], p, 5e-3), "{p:?}");
            }
        }
    }

    #[test]
    fn up_is_up_and_behind_is_none() {
        let cam = Camera::new(look_at([0.0, 0.0, 5.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]), perspective(0.8, 1.0, 0.1, 100.0), 200.0, 200.0);
        let (a, b) = (cam.project([0.0, 1.0, 0.0]).unwrap(), cam.project([1.0, 0.0, 0.0]).unwrap());
        assert!(a[1] < 100.0 && (a[0] - 100.0).abs() < 1e-3, "y up in the world is up on screen");
        assert!(b[0] > 100.0);
        assert_eq!(cam.project([0.0, 0.0, 6.0]), None, "behind the camera");
        assert!(!cam.is_orthographic());
    }

    #[test]
    fn a_handle_keeps_its_size_on_screen() {
        let view = look_at([0.0, 0.0, 5.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        for projection in [perspective(0.8, 1.5, 0.1, 100.0), orthographic(2.0, 1.5, 0.1, 100.0)] {
            let cam = Camera::new(view, projection, 600.0, 400.0);
            for p in [[0.0, 0.0, 0.0], [0.5, 0.2, -8.0], [-1.0, 0.0, 2.0]] {
                let k = cam.world_per_pixel(p).unwrap();
                // 50 pixels up from p in the world is 50 pixels up on screen
                let (a, b) = (cam.project(p).unwrap(), cam.project([p[0], p[1] + 50.0 * k, p[2]]).unwrap());
                assert!((a[1] - b[1] - 50.0).abs() < 0.05, "{} px", a[1] - b[1]);
            }
        }
    }

    #[test]
    fn inverse_of_a_matrix() {
        let m = mat_mul(&perspective(0.9, 1.3, 0.5, 50.0), &look_at([1.0, 2.0, 3.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        let p = mat_mul(&m, &invert(&m).unwrap());
        for (i, v) in p.iter().enumerate() {
            let want = if i % 5 == 0 { 1.0 } else { 0.0 };
            assert!((v - want).abs() < 1e-4, "{p:?}");
        }
        assert_eq!(invert(&[0.0; 16]), None);
    }
}
