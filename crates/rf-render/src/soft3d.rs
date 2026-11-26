//! A small CPU 3D renderer for viewports, built on fatmap's fm3d.
//!
//! It renders lit, depth-tested meshes into pixels that a UI shows with an
//! `<image>` node (`Ui::set_image`). This is the reference path for 3D views
//! and tests; GPU 3D views will plug into the same image node later.

use crate::fatmap::Surface;
use fatmap_sys as fm;

/// Column-major 4x4 matrix (the glm layout).
pub type Mat4 = [f32; 16];

pub const IDENTITY4: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `a * b` (b is applied first).
pub fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut r = [0.0; 16];
    for c in 0..4 {
        for row in 0..4 {
            r[c * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[c * 4 + k]).sum();
        }
    }
    r
}

/// Right-handed perspective with 0..1 depth (Vulkan style).
pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y * 0.5).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect.max(1e-6);
    m[5] = f;
    m[10] = far / (near - far);
    m[11] = -1.0;
    m[14] = near * far / (near - far);
    m
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt().max(1e-12);
    [a[0] / l, a[1] / l, a[2] / l]
}

/// A camera at `eye` looking at `target` (right-handed, y up).
pub fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> Mat4 {
    let f = norm(sub(target, eye));
    let s = norm(cross(f, up));
    let u = cross(s, f);
    [s[0], u[0], -f[0], 0.0, s[1], u[1], -f[1], 0.0, s[2], u[2], -f[2], 0.0, -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0]
}

/// Rotation around the y axis, then x (radians).
pub fn rotate_yx(y: f32, x: f32) -> Mat4 {
    let (sy, cy) = y.sin_cos();
    let (sx, cx) = x.sin_cos();
    let ry = [cy, 0.0, -sy, 0.0, 0.0, 1.0, 0.0, 0.0, sy, 0.0, cy, 0.0, 0.0, 0.0, 0.0, 1.0];
    let rx = [1.0, 0.0, 0.0, 0.0, 0.0, cx, sx, 0.0, 0.0, -sx, cx, 0.0, 0.0, 0.0, 0.0, 1.0];
    mat_mul(&ry, &rx)
}

/// Triangles with a normal per vertex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Mesh {
    /// A cube from -s to s with flat faces.
    pub fn cube(s: f32) -> Mesh {
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ];
        let mut m = Mesh::default();
        for (n, a, b) in faces {
            let base = m.positions.len() as u32;
            for (i, j) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                m.positions.push([(n[0] + a[0] * i + b[0] * j) * s, (n[1] + a[1] * i + b[1] * j) * s, (n[2] + a[2] * i + b[2] * j) * s]);
                m.normals.push(n);
            }
            // counter-clockwise seen from outside
            let ccw = dot(cross(a, b), n) > 0.0;
            let tri: [u32; 6] = if ccw { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            m.indices.extend(tri.iter().map(|k| base + k));
        }
        m
    }
}

/// Renders meshes into an owned color + depth buffer.
pub struct Soft3d {
    ctx: *mut fm::fm3d_ctx,
    color: Surface,
    depth: *mut fm::fm_surface,
    vertices: Vec<fm::fm3d_vertex>,
}

// The context and buffers are owned and used from one thread at a time.
unsafe impl Send for Soft3d {}

impl Soft3d {
    pub fn new(width: u32, height: u32) -> Soft3d {
        let color = Surface::new(width.max(1), height.max(1));
        let depth = unsafe { fm::fm_surface_create(width.max(1) as i32, height.max(1) as i32, fm::FM_FORMAT_D32F) };
        assert!(!depth.is_null(), "out of memory");
        let ctx = unsafe { fm::fm3d_create() };
        assert!(!ctx.is_null(), "out of memory");
        let mut s = Soft3d { ctx, color, depth, vertices: Vec::new() };
        s.bind();
        s
    }

    fn bind(&mut self) {
        unsafe {
            fm::fm3d_set_target(self.ctx, self.color.raw(), self.depth);
            fm::fm3d_set_clip_depth(self.ctx, fm::FM3D_DEPTH_ZERO_ONE);
            fm::fm3d_set_cull(self.ctx, fm::FM3D_CULL_BACK, fm::FM3D_FRONT_CCW);
            fm::fm3d_set_depth_test(self.ctx, fm::FM3D_LEQUAL, 1);
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.color.width(), self.color.height())
    }

    /// New buffers when the size changes (no work when it does not).
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.size() == (width.max(1), height.max(1)) {
            return;
        }
        self.color = Surface::new(width.max(1), height.max(1));
        unsafe {
            fm::fm_surface_destroy(self.depth);
            self.depth = fm::fm_surface_create(width.max(1) as i32, height.max(1) as i32, fm::FM_FORMAT_D32F);
        }
        self.bind();
    }

    /// Clear color (straight 0xAARRGGBB) and depth, and set the camera.
    pub fn begin(&mut self, clear: u32, view: &Mat4, projection: &Mat4) {
        unsafe {
            fm::fm3d_clear_color(self.ctx, clear);
            fm::fm3d_clear_depth(self.ctx, 1.0);
            fm::fm3d_set_view(self.ctx, view);
            fm::fm3d_set_projection(self.ctx, projection);
        }
    }

    /// Draw a mesh lit by one directional light (`light` points from the
    /// light into the scene) plus some ambient light.
    pub fn draw(&mut self, mesh: &Mesh, model: &Mat4, color: u32, light: [f32; 3]) {
        let l = norm(light);
        let (a, r, g, b) = (color >> 24, (color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
        self.vertices.clear();
        for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
            // the normal in world space (the model has no scaling)
            let wn = norm([
                model[0] * n[0] + model[4] * n[1] + model[8] * n[2],
                model[1] * n[0] + model[5] * n[1] + model[9] * n[2],
                model[2] * n[0] + model[6] * n[1] + model[10] * n[2],
            ]);
            let k = 0.25 + 0.75 * (-dot(wn, l)).max(0.0);
            let ch = |c: u32| ((c as f32 * k).round() as u32).min(255);
            let c = (a << 24) | (ch(r) << 16) | (ch(g) << 8) | ch(b);
            self.vertices.push(fm::fm3d_vertex { x: p[0], y: p[1], z: p[2], nx: n[0], ny: n[1], nz: n[2], u: 0.0, v: 0.0, color: c });
        }
        unsafe {
            fm::fm3d_set_model(self.ctx, model);
            fm::fm3d_draw_indexed(self.ctx, self.vertices.as_ptr(), self.vertices.len() as i32, mesh.indices.as_ptr(), mesh.indices.len() as i32);
        }
    }

    /// The rendered pixels (premultiplied 0xAARRGGBB), tightly packed rows.
    pub fn pixels(&self) -> Vec<u32> {
        let (w, h) = self.size();
        let mut out = Vec::with_capacity((w * h) as usize);
        for row in self.color.rows() {
            out.extend_from_slice(&row[..w as usize]);
        }
        out
    }

    pub fn surface(&self) -> &Surface {
        &self.color
    }
}

impl Drop for Soft3d {
    fn drop(&mut self) {
        unsafe {
            fm::fm3d_destroy(self.ctx);
            fm::fm_surface_destroy(self.depth);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_lit_cube() {
        let mut r = Soft3d::new(64, 64);
        let view = look_at([2.5, 2.0, 3.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let proj = perspective(0.9, 1.0, 0.1, 50.0);
        r.begin(0xFF10_1010, &view, &proj);
        r.draw(&Mesh::cube(1.0), &IDENTITY4, 0xFFCC_8844, [-0.4, -1.0, -0.6]);
        let px = r.pixels();
        assert_eq!(px.len(), 64 * 64);
        assert_eq!(px[0], 0xFF10_1010, "corner shows the clear color");
        let center = px[32 * 64 + 32];
        assert_ne!(center, 0xFF10_1010, "the cube covers the center");
        // faces facing the light are brighter than the others: more than one shade
        let mut shades: Vec<u32> = px.iter().copied().filter(|&p| p != 0xFF10_1010).collect();
        shades.sort();
        shades.dedup();
        assert!(shades.len() >= 3, "three visible faces, lit differently");
        // resizing keeps working
        r.resize(32, 16);
        r.begin(0xFF00_0000, &view, &perspective(0.9, 2.0, 0.1, 50.0));
        r.draw(&Mesh::cube(1.0), &rotate_yx(0.5, 0.2), 0xFFFF_FFFF, [0.0, -1.0, 0.0]);
        assert_eq!(r.pixels().len(), 32 * 16);
    }
}
