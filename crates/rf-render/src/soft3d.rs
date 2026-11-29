//! A small CPU 3D renderer for viewports, built on fatmap's fm3d.
//!
//! It renders depth-tested meshes into pixels that a UI shows with an
//! `<image>` node (`Ui::set_image`). This is the reference path for 3D views
//! and tests. GPU backends draw the same [`Scene3d`] into a render target.
//!
//! The vertices go through [`vertex_stage`], the vertex shader of the GPU
//! backends written in Rust, so every [`DrawStyle`] looks the same here and
//! there. fatmap then clips, fills and blends the triangles.

use crate::scene3d::AMBIENT;
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
use {
    crate::fatmap::Surface,
    crate::gpu::TextureCache,
    crate::mesh3d::{
        ClipVertex, MAT_ALPHA_MASK, MAT_BASE_MAP, MAT_EMISSIVE_MAP, MAT_MR_MAP, MAT_NORMAL_MAP, MAT_OCCLUSION_MAP, MaterialLights, MaterialPixel, MaterialUniforms, MeshPush, PrimitiveKind,
        SrgbCurves, expand_indices, expand_vertices, shade_material_with, vertex_stage,
    },
    crate::scene3d::{Cull, DrawStyle, MATERIAL_MAPS, Material3d, Primitive, Scene3d, Shade, Texture3d, Wrap, linear_to_srgb, srgb_to_linear},
    fatmap_sys as fm,
    std::sync::Arc,
};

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

/// Right-handed orthographic projection with 0..1 depth: `half_height` world
/// units from the middle to the top edge.
pub fn orthographic(half_height: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let mut m = [0.0; 16];
    m[0] = 1.0 / (half_height * aspect.max(1e-6));
    m[5] = 1.0 / half_height;
    m[10] = 1.0 / (near - far);
    m[14] = near / (near - far);
    m[15] = 1.0;
    m
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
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

/// The normal matrix of `model`, as three rows: it turns a normal of the
/// mesh into a normal in world space (not of unit length). It is the
/// inverse transpose of the model's 3x3 part, times a positive number, so
/// normals stay at right angles to their faces when the model stretches
/// one axis more than another. A matrix that only turns, moves and scales
/// all axes alike gives the same lighting as before.
pub fn normal_matrix(model: &Mat4) -> [[f32; 3]; 3] {
    let m = model;
    let (x, y, z) = ([m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]);
    // the columns: cross products of the model's axes
    let (a, b, c) = (cross(y, z), cross(z, x), cross(x, y));
    // a mirrored model: keep the normals pointing out
    let sign = if dot(x, a) < 0.0 { -1.0 } else { 1.0 };
    [[a[0] * sign, b[0] * sign, c[0] * sign], [a[1] * sign, b[1] * sign, c[1] * sign], [a[2] * sign, b[2] * sign, c[2] * sign]]
}

/// The direction of a light with unit length, as lighting needs it.
pub fn unit_light(light: [f32; 3]) -> [f32; 3] {
    norm(light)
}

/// How bright a vertex with the mesh normal `n` is: 0..1 (`Shade::Lit`).
/// `normal` is [`normal_matrix`] of the model and `light` the unit
/// direction of the light, both in the same space. The vertex stage
/// (`mesh3d::vertex_stage`, shaders/mesh3d.vert) uses the same formula in
/// view space.
pub fn brightness(n: [f32; 3], normal: &[[f32; 3]; 3], light: [f32; 3]) -> f32 {
    let world = norm([dot(normal[0], n), dot(normal[1], n), dot(normal[2], n)]);
    AMBIENT + (1.0 - AMBIENT) * (-dot(world, light)).max(0.0)
}

/// Vertices and indices. The indices are triangles (three each), line
/// segments (two each) or points (one each): the `Primitive` of the draw
/// says which.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    /// One per vertex, for lighting. Empty for lines and points.
    pub normals: Vec<[f32; 3]>,
    /// Texture coordinates per vertex, or empty. The base color texture
    /// and the maps of a material read them.
    pub uvs: Vec<[f32; 2]>,
    /// A color per vertex (straight alpha 0xAARRGGBB), multiplied with the
    /// color of the draw. Empty: white.
    pub colors: Vec<u32>,
    pub indices: Vec<u32>,
}

impl Mesh {
    /// A cube from -s to s with flat faces. Each face has the texture
    /// coordinates 0..1.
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
                m.uvs.push([(i + 1.0) * 0.5, (1.0 - j) * 0.5]);
            }
            // counter-clockwise seen from outside
            let ccw = dot(cross(a, b), n) > 0.0;
            let tri: [u32; 6] = if ccw { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            m.indices.extend(tri.iter().map(|k| base + k));
        }
        m
    }

    /// A sphere around the origin with smooth normals: `rings` bands from
    /// pole to pole, twice as many around. The texture coordinates go once
    /// around (u) and from the top to the bottom (v).
    pub fn sphere(radius: f32, rings: u32) -> Mesh {
        let (rings, around) = (rings.max(2), rings.max(2) * 2);
        let mut m = Mesh::default();
        for i in 0..=rings {
            let (sin_v, cos_v) = (std::f32::consts::PI * i as f32 / rings as f32).sin_cos();
            for j in 0..=around {
                let (sin_u, cos_u) = (std::f32::consts::TAU * j as f32 / around as f32).sin_cos();
                let n = [sin_v * cos_u, cos_v, sin_v * sin_u];
                m.positions.push([n[0] * radius, n[1] * radius, n[2] * radius]);
                m.normals.push(n);
                m.uvs.push([j as f32 / around as f32, i as f32 / rings as f32]);
            }
        }
        for i in 0..rings {
            for j in 0..around {
                let (a, b) = (i * (around + 1) + j, (i + 1) * (around + 1) + j);
                // counter-clockwise seen from outside
                m.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        m
    }

    /// Grid lines on the ground (y = 0) from -`half` to `half`, every `step`,
    /// as thin quads `width` wide that face up. Draw with `draw_unlit`.
    pub fn grid(half: f32, step: f32, width: f32) -> Mesh {
        let mut m = Mesh::default();
        let n = (half / step).round() as i32;
        let w = width / 2.0;
        for i in -n..=n {
            let t = i as f32 * step;
            // along x, then along z
            m.quad([[-half, 0.0, t - w], [-half, 0.0, t + w], [half, 0.0, t + w], [half, 0.0, t - w]]);
            m.quad([[t - w, 0.0, -half], [t - w, 0.0, half], [t + w, 0.0, half], [t + w, 0.0, -half]]);
        }
        m
    }

    /// A line from `a` to `b` as a thin quad `width` wide, flat in the plane
    /// that holds the line and `side` (a direction across the line).
    pub fn line(a: [f32; 3], b: [f32; 3], side: [f32; 3], width: f32) -> Mesh {
        let s = norm(side);
        let o = [s[0] * width / 2.0, s[1] * width / 2.0, s[2] * width / 2.0];
        let (p, q) = (|v: [f32; 3]| [v[0] - o[0], v[1] - o[1], v[2] - o[2]], |v: [f32; 3]| [v[0] + o[0], v[1] + o[1], v[2] + o[2]]);
        let mut m = Mesh::default();
        m.quad([p(a), q(a), q(b), p(b)]);
        m
    }

    /// Add a quad (for `draw_unlit`, which draws both sides).
    fn quad(&mut self, c: [[f32; 3]; 4]) {
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(&c);
        self.normals.extend_from_slice(&[[0.0, 1.0, 0.0]; 4]);
        self.indices.extend([0, 1, 2, 0, 2, 3].iter().map(|k| base + k));
    }
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
/// Renders meshes into an owned color + depth buffer.
pub struct Soft3d {
    ctx: *mut fm::fm3d_ctx,
    color: Surface,
    depth: *mut fm::fm_surface,
    /// Samples per pixel (`set_msaa`).
    msaa: u32,
    /// The camera and the lights of the draws (it has no draws itself).
    camera: Scene3d,
    /// The vertices of the draw call at work, after the vertex stage.
    vertices: Vec<ClipVertex>,
    /// fatmap's copies of the textures of the draws. One is freed when the
    /// app dropped the texture and a later `render` did not use it.
    textures: TextureCache<*mut fm::fm3d_texture>,
    /// The vertices of the draw call at work when it has a material.
    material_vertices: Vec<MaterialVertex>,
    /// The program fatmap has now: the plain one, or the one of materials
    /// with or without dropped pixels.
    program: Program,
}

/// The programs of [`Soft3d`].
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    /// The vertex stage in Rust ([`vertex_stage`]), fatmap's fixed
    /// fragment stage (the texture times the color).
    Plain,
    /// The fragment stage of materials; `discards`: it may drop pixels.
    Material { discards: bool },
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
// The context and buffers are owned and used from one thread at a time.
unsafe impl Send for Soft3d {}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
/// fatmap's vertex stage: the vertices are [`ClipVertex`], already in clip
/// space. Copy the position, and u v r g b a for fatmap's fragment stage.
unsafe extern "C" fn copy_clip_vertices(io: *const fm::fm3d_vs_io) {
    const POSITION: usize = 4;
    const VARYINGS: usize = 6;
    const _: () = assert!(size_of::<ClipVertex>() == (POSITION + VARYINGS) * 4);
    unsafe {
        let io = &*io;
        let vertices = std::slice::from_raw_parts(io.vertices as *const ClipVertex, io.count as usize);
        for (i, v) in vertices.iter().enumerate() {
            let at = i * io.out_stride as usize;
            let v = (v as *const ClipVertex).cast::<f32>();
            std::ptr::copy_nonoverlapping(v, io.pos.add(at), POSITION);
            std::ptr::copy_nonoverlapping(v.add(POSITION), io.varyings.add(at), VARYINGS);
        }
    }
}

/// A vertex of a draw with a material, after the vertex stage: the clip
/// space position, then the varyings u v, the mesh's position and normal.
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct MaterialVertex {
    position: [f32; 4],
    uv: [f32; 2],
    mesh_position: [f32; 3],
    mesh_normal: [f32; 3],
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
const MATERIAL_VARYINGS: usize = 8;

/// The uniforms of a draw with a material on the CPU.
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
#[derive(Clone, Copy, Debug)]
struct MaterialDraw {
    lights: MaterialLights,
    material: MaterialUniforms,
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
/// fatmap's vertex stage for draws with a material: copy the position and
/// the eight varyings of [`MaterialVertex`].
unsafe extern "C" fn copy_material_vertices(io: *const fm::fm3d_vs_io) {
    const POSITION: usize = 4;
    const _: () = assert!(size_of::<MaterialVertex>() == (POSITION + MATERIAL_VARYINGS) * 4);
    unsafe {
        let io = &*io;
        let vertices = std::slice::from_raw_parts(io.vertices as *const MaterialVertex, io.count as usize);
        for (i, v) in vertices.iter().enumerate() {
            let at = i * io.out_stride as usize;
            let v = (v as *const MaterialVertex).cast::<f32>();
            std::ptr::copy_nonoverlapping(v, io.pos.add(at), POSITION);
            std::ptr::copy_nonoverlapping(v.add(POSITION), io.varyings.add(at), MATERIAL_VARYINGS);
        }
    }
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
/// fatmap's fragment stage for draws with a material: one batch of two
/// rows of 32 pixels. The maps are read for the whole batch (structure of
/// arrays), then [`shade_material`] runs per pixel. The changes between
/// pixels come from the 2 x 2 quads, like dFdx and dFdy on a GPU.
unsafe extern "C" fn material_fragments(io: *const fm::fm3d_fs_io) {
    const N: usize = fm::FM3D_BATCH_PIXELS;
    const COLS: usize = N / 2;
    unsafe {
        let io = &*io;
        let draw = std::ptr::read_unaligned(io.uniforms as *const MaterialDraw);
        let varying = |k: usize| std::slice::from_raw_parts(*io.varyings.add(k), N);
        let (u, v) = (varying(0), varying(1));
        let position = [varying(2), varying(3), varying(4)];
        let normal = [varying(5), varying(6), varying(7)];
        let cols = (io.cols.max(0) as usize).min(COLS);
        let mask = std::slice::from_raw_parts_mut(io.mask, N);
        let out: [&mut [f32]; 4] = std::array::from_fn(|c| std::slice::from_raw_parts_mut(io.out[c], N));
        // the texture coordinates of the batch; 0 past the columns, where they may be anything
        let (mut us, mut vs) = ([0.0f32; N], [0.0f32; N]);
        for row in 0..2 {
            for col in 0..cols {
                let i = row * COLS + col;
                (us[i], vs[i]) = (u[i], v[i]);
            }
        }
        // the maps: r g b a per map and pixel (white for a map that is not there)
        let mut texels = [[[1.0f32; N]; 4]; MATERIAL_MAPS];
        let bits = [MAT_BASE_MAP, MAT_MR_MAP, MAT_NORMAL_MAP, MAT_OCCLUSION_MAP, MAT_EMISSIVE_MAP];
        for (unit, bit) in bits.into_iter().enumerate() {
            let texture = *io.textures.add(unit);
            if draw.material.flags & bit == 0 || texture.is_null() {
                continue;
            }
            let [r, g, b, a] = &mut texels[unit];
            fm::fm3d_sample(texture, io.samplers.add(unit), us.as_ptr(), vs.as_ptr(), N as i32, r.as_mut_ptr(), g.as_mut_ptr(), b.as_mut_ptr(), a.as_mut_ptr());
        }
        // the changes one pixel right (inside the quad) and one pixel down
        let ddx = |a: &[f32], i: usize| a[i | 1] - a[i & !1];
        let ddy = |a: &[f32], i: usize| a[(i & 31) + 32] - a[i & 31];
        let back_facing = io.back_facing != 0;
        let curves = TableCurves::get();
        for row in 0..2 {
            for col in 0..cols {
                let i = row * COLS + col;
                if mask[i] == 0 {
                    continue;
                }
                let pixel = MaterialPixel {
                    normal: [normal[0][i], normal[1][i], normal[2][i]],
                    dp_dx: [ddx(position[0], i), ddx(position[1], i), ddx(position[2], i)],
                    dp_dy: [ddy(position[0], i), ddy(position[1], i), ddy(position[2], i)],
                    duv_dx: [ddx(u, i), ddx(v, i)],
                    duv_dy: [ddy(u, i), ddy(v, i)],
                    dn_dx: [ddx(normal[0], i), ddx(normal[1], i), ddx(normal[2], i)],
                    dn_dy: [ddy(normal[0], i), ddy(normal[1], i), ddy(normal[2], i)],
                    back_facing,
                    texels: std::array::from_fn(|m| [texels[m][0][i], texels[m][1][i], texels[m][2][i], texels[m][3][i]]),
                };
                match shade_material_with(curves, &draw.lights, &draw.material, &pixel) {
                    Some(color) => (0..4).for_each(|c| out[c][i] = color[c]),
                    None => mask[i] = 0,
                }
            }
        }
    }
}

/// Points in the tables of [`TableCurves`], less one.
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
const CURVE_STEPS: usize = 4096;

/// The sRGB curves from tables, with straight lines between their points.
/// They are within 1/50 000 of the exact curves (far less than one step of
/// an 8-bit channel) and many times faster than `powf`.
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
struct TableCurves {
    decode: Box<[f32]>,
    encode: Box<[f32]>,
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
impl TableCurves {
    /// The tables, made once.
    fn get() -> &'static TableCurves {
        static TABLES: std::sync::OnceLock<TableCurves> = std::sync::OnceLock::new();
        TABLES.get_or_init(|| {
            let table = |f: fn(f32) -> f32| (0..=CURVE_STEPS).map(|i| f(i as f32 / CURVE_STEPS as f32)).collect();
            TableCurves { decode: table(srgb_to_linear), encode: table(linear_to_srgb) }
        })
    }

    fn lookup(table: &[f32], c: f32) -> f32 {
        let x = c.clamp(0.0, 1.0) * CURVE_STEPS as f32;
        let i = (x as usize).min(CURVE_STEPS - 1);
        table[i] + (table[i + 1] - table[i]) * (x - i as f32)
    }
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
impl SrgbCurves for TableCurves {
    fn decode(&self, c: f32) -> f32 {
        Self::lookup(&self.decode, c)
    }
    fn encode(&self, c: f32) -> f32 {
        Self::lookup(&self.encode, c)
    }
}

/// fatmap's sampler for a texture: its wraps and its filter.
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
fn sampler_of(texture: &Texture3d) -> fm::fm3d_sampler {
    let wrap = |w: Wrap| match w {
        Wrap::Repeat => fm::FM_WRAP_REPEAT,
        Wrap::Clamp => fm::FM_WRAP_CLAMP,
        Wrap::Mirror => fm::FM_WRAP_MIRROR,
    };
    let filter = if texture.nearest { fm::FM3D_FILTER_NEAREST } else { fm::FM3D_FILTER_BILINEAR };
    fm::fm3d_sampler { filter, wrap_u: wrap(texture.wrap[0]), wrap_v: wrap(texture.wrap[1]), ..Default::default() }
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
impl Soft3d {
    pub fn new(width: u32, height: u32) -> Soft3d {
        let color = Surface::new(width.max(1), height.max(1));
        let depth = unsafe { fm::fm_surface_create(width.max(1) as i32, height.max(1) as i32, fm::FM_FORMAT_D32F) };
        assert!(!depth.is_null(), "out of memory");
        let ctx = unsafe { fm::fm3d_create() };
        assert!(!ctx.is_null(), "out of memory");
        let mut s = Soft3d {
            ctx,
            color,
            depth,
            msaa: 1,
            camera: Scene3d::default(),
            vertices: Vec::new(),
            textures: TextureCache::default(),
            material_vertices: Vec::new(),
            program: Program::Material { discards: true },
        };
        s.use_program(Program::Plain);
        unsafe { fm::fm3d_set_clip_depth(ctx, fm::FM3D_DEPTH_ZERO_ONE) };
        s.bind();
        s
    }

    /// Give fatmap `program` if it has another one.
    fn use_program(&mut self, program: Program) {
        if self.program == program {
            return;
        }
        let made = match program {
            Program::Plain => fm::fm3d_program { vs: Some(copy_clip_vertices), nvaryings: 6, ..Default::default() },
            Program::Material { discards } => fm::fm3d_program {
                vs: Some(copy_material_vertices),
                fs: Some(material_fragments),
                nvaryings: MATERIAL_VARYINGS as i32,
                discards: discards as i32,
                ..Default::default()
            },
        };
        unsafe { fm::fm3d_set_program(self.ctx, &made) };
        self.program = program;
    }

    /// fatmap's copy of `texture`: made the first time it is drawn. Null
    /// when it could not be made.
    fn texture(&mut self, texture: &Arc<Texture3d>) -> *mut fm::fm3d_texture {
        let made = self.textures.get(texture, (), || {
            let mut image = Surface::new(texture.width, texture.height);
            let (pixels, stride) = image.pixels_mut();
            for (row, texels) in pixels.chunks_mut(stride as usize).zip(texture.premultiplied().chunks(texture.width as usize)) {
                row[..texels.len()].copy_from_slice(texels);
            }
            let copy = unsafe { fm::fm3d_texture_create(image.raw(), 0) };
            if copy.is_null() { Err(()) } else { Ok(copy) }
        });
        made.map_or(std::ptr::null_mut(), |index| *self.textures.value(index))
    }

    /// Set the culling and depth states of `style`.
    fn set_state(&mut self, style: &DrawStyle) {
        let state = style.state();
        let cull = match state.cull {
            Cull::None => fm::FM3D_CULL_NONE,
            Cull::Back => fm::FM3D_CULL_BACK,
            Cull::Front => fm::FM3D_CULL_FRONT,
        };
        unsafe {
            fm::fm3d_set_cull(self.ctx, cull, fm::FM3D_FRONT_CCW);
            fm::fm3d_set_depth_test(self.ctx, if state.depth_test { fm::FM3D_LEQUAL } else { fm::FM3D_ALWAYS }, state.depth_write as i32);
        }
    }

    fn bind(&mut self) {
        unsafe { fm::fm3d_set_target(self.ctx, self.color.raw(), self.depth) };
    }

    pub fn size(&self) -> (u32, u32) {
        (self.color.width(), self.color.height())
    }

    /// New buffers when the size changes (no work when it does not).
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.size() == (width.max(1), height.max(1)) {
            return;
        }
        // The order matters. `fm3d_set_target` first finishes the work for
        // the old buffers: with MSAA it copies the samples into the old
        // color and depth buffers. So the old buffers must live until the
        // context has the new ones. Freeing them first made fatmap write
        // into freed memory (a crash on Windows when a 3D view changed size).
        let old_color = std::mem::replace(&mut self.color, Surface::new(width.max(1), height.max(1)));
        let old_depth = self.depth;
        self.depth = unsafe { fm::fm_surface_create(width.max(1) as i32, height.max(1) as i32, fm::FM_FORMAT_D32F) };
        assert!(!self.depth.is_null(), "out of memory");
        self.bind();
        drop(old_color);
        unsafe { fm::fm_surface_destroy(old_depth) };
    }

    /// Anti-aliasing: 1 (off), 4 or 8 samples per pixel (MSAA). A scene
    /// with `samples: 1` is drawn without it all the same.
    pub fn set_msaa(&mut self, samples: u32) {
        self.msaa = samples;
        unsafe { fm::fm3d_set_msaa(self.ctx, samples as i32) };
    }

    /// Clear color (straight 0xAARRGGBB) and depth, and set the camera.
    pub fn begin(&mut self, clear: u32, view: &Mat4, projection: &Mat4) {
        (self.camera.clear, self.camera.view, self.camera.projection) = (clear, *view, *projection);
        unsafe {
            fm::fm3d_clear_color(self.ctx, clear);
            fm::fm3d_clear_depth(self.ctx, 1.0);
        }
    }

    /// Draw a mesh lit by one directional light (`light` points from the
    /// light into the scene) plus some ambient light.
    pub fn draw(&mut self, mesh: &Mesh, model: &Mat4, color: u32, light: [f32; 3]) {
        self.camera.light = light;
        self.draw_styled(mesh, model, color, &DrawStyle::default());
    }

    /// Draw a mesh in one flat color, both sides (grids, axes).
    pub fn draw_unlit(&mut self, mesh: &Mesh, model: &Mat4, color: u32) {
        self.draw_styled(mesh, model, color, &DrawStyle::flat());
    }

    /// Draw a mesh with any style. The lights are the ones of the last
    /// [`Soft3d::render`] or [`Soft3d::draw`].
    pub fn draw_styled(&mut self, mesh: &Mesh, model: &Mat4, color: u32, style: &DrawStyle) {
        self.draw_textured(mesh, model, color, style, None);
    }

    /// [`Soft3d::draw_styled`] with a base color texture (`Draw3d::texture`).
    pub fn draw_textured(&mut self, mesh: &Mesh, model: &Mat4, color: u32, style: &DrawStyle, texture: Option<&Arc<Texture3d>>) {
        // fatmap's copy of the texture, read as the texture says (like the GPU)
        let (texture, sampler) = match style.base_texture(texture) {
            Some(texture) => (self.texture(texture), sampler_of(texture)),
            None => (std::ptr::null_mut(), fm::fm3d_sampler::default()),
        };
        self.use_program(Program::Plain);
        unsafe { fm::fm3d_set_texture(self.ctx, texture, &sampler) };
        let push = MeshPush::with(&self.camera, model, color, style, self.size());
        let kind = style.primitive.kind();
        self.vertices.clear();
        expand_vertices(mesh, kind, |v| self.vertices.push(vertex_stage(&push, &v)));
        let indices = expand_indices(mesh, kind);
        self.set_state(style);
        // an index past the vertices: fatmap skips the draw
        unsafe {
            fm::fm3d_draw_vertices(self.ctx, self.vertices.as_ptr().cast(), size_of::<ClipVertex>() as i32, self.vertices.len() as i32, indices.as_ptr(), indices.len() as i32);
        }
    }

    /// Draw a mesh with a material lit per pixel (`Draw3d::material`).
    /// Lines, points and inflated outlines ignore the material: they are
    /// drawn in its `Material3d::plain_color`.
    pub fn draw_material(&mut self, mesh: &Mesh, model: &Mat4, style: &DrawStyle, material: &Material3d) {
        if style.primitive != Primitive::Triangles || style.inflate != 0.0 {
            self.draw_styled(mesh, model, material.plain_color(), style);
            return;
        }
        // the maps, one texture unit each
        let maps = material.maps();
        for (unit, map) in maps.into_iter().enumerate() {
            let (texture, sampler) = match map {
                Some(map) => (self.texture(map), sampler_of(map)),
                None => (std::ptr::null_mut(), fm::fm3d_sampler::default()),
            };
            unsafe { fm::fm3d_set_texture_unit(self.ctx, unit as i32, texture, &sampler) };
        }
        let uniforms = MaterialUniforms::new(material);
        self.use_program(Program::Material { discards: uniforms.flags & MAT_ALPHA_MASK != 0 });
        let push = MeshPush::with(&self.camera, model, 0xFFFF_FFFF, &DrawStyle { shade: Shade::Studio, ..*style }, self.size());
        let draw = MaterialDraw { lights: MaterialLights::new(&push), material: uniforms };
        unsafe { fm::fm3d_set_uniforms(self.ctx, (&raw const draw).cast(), size_of::<MaterialDraw>()) };
        self.material_vertices.clear();
        expand_vertices(mesh, PrimitiveKind::Triangles, |v| {
            let clip = vertex_stage(&push, &v);
            self.material_vertices.push(MaterialVertex { position: clip.position, uv: v.uv, mesh_position: v.position, mesh_normal: v.normal });
        });
        self.set_state(style);
        let (vertices, indices) = (&self.material_vertices, &mesh.indices);
        unsafe {
            fm::fm3d_draw_vertices(self.ctx, vertices.as_ptr().cast(), size_of::<MaterialVertex>() as i32, vertices.len() as i32, indices.as_ptr(), indices.len() as i32);
        }
    }

    /// Clear, then draw every mesh of `scene`.
    pub fn render(&mut self, scene: &Scene3d) {
        rf_trace::zone!("soft3d.render");
        // a scene of exact colors (ids) is never smoothed
        unsafe { fm::fm3d_set_msaa(self.ctx, if scene.samples == 1 { 1 } else { self.msaa as i32 }) };
        self.begin(scene.clear, &scene.view, &scene.projection);
        (self.camera.light, self.camera.light_in_view, self.camera.ambient) = (scene.light, scene.light_in_view, scene.ambient);
        self.textures.begin_frame(0, |texture| unsafe { fm::fm3d_texture_release(*texture) });
        for d in &scene.draws {
            match d.material() {
                Some(material) => self.draw_material(&d.mesh, &d.model, &d.style, material),
                None => self.draw_textured(&d.mesh, &d.model, d.color, &d.style, d.base_texture()),
            }
        }
    }

    /// The rendered pixels (premultiplied 0xAARRGGBB), tightly packed rows.
    pub fn pixels(&mut self) -> Vec<u32> {
        // finish drawing (and resolve MSAA samples)
        unsafe { fm::fm3d_flush(self.ctx) };
        let (w, h) = self.size();
        let mut out = Vec::with_capacity((w * h) as usize);
        for row in self.color.rows() {
            out.extend_from_slice(&row[..w as usize]);
        }
        out
    }

    pub fn surface(&mut self) -> &Surface {
        unsafe { fm::fm3d_flush(self.ctx) };
        &self.color
    }
}

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
impl Drop for Soft3d {
    fn drop(&mut self) {
        unsafe {
            fm::fm3d_destroy(self.ctx);
            fm::fm_surface_destroy(self.depth);
            for texture in self.textures.drain() {
                fm::fm3d_texture_release(texture);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lighting_is_right_when_one_axis_is_stretched() {
        // a face at 45 degrees between +x and +y, in a model four times as wide
        let n = norm([1.0, 1.0, 0.0]);
        let mut model = IDENTITY4;
        model[0] = 4.0;
        // stretched along x, the face turns towards +y: its true normal is (1/4, 1, 0)
        let world = norm([0.25, 1.0, 0.0]);
        let light = unit_light([-2.0, 0.0, 0.0]);
        let want = AMBIENT + (1.0 - AMBIENT) * -dot(world, light);
        let got = brightness(n, &normal_matrix(&model), light);
        assert!((got - want).abs() < 1e-5, "{got} vs {want}");
        // the old way (the light moved into model space) was wrong here
        let old = AMBIENT + (1.0 - AMBIENT) * -dot(n, norm([4.0 * light[0], light[1], light[2]]));
        assert!((old - want).abs() > 0.05, "the test would not see the difference");
        // turning and scaling all axes alike changes nothing
        let turned = mat_mul(&rotate_yx(0.7, -0.3), &[3.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 5.0, 6.0, 7.0, 1.0]);
        let rotation = rotate_yx(0.7, -0.3);
        let turned_n = [dot([rotation[0], rotation[4], rotation[8]], n), dot([rotation[1], rotation[5], rotation[9]], n), dot([rotation[2], rotation[6], rotation[10]], n)];
        let want = AMBIENT + (1.0 - AMBIENT) * (-dot(turned_n, light)).max(0.0);
        assert!((brightness(n, &normal_matrix(&turned), light) - want).abs() < 1e-5);
        // a mirrored model keeps its normals pointing out
        let mut mirrored = IDENTITY4;
        mirrored[0] = -1.0;
        let m = normal_matrix(&mirrored);
        assert_eq!([dot(m[0], [1.0, 0.0, 0.0]), dot(m[1], [0.0, 1.0, 0.0])], [-1.0, 1.0]);
    }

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
        // MSAA: edges get in-between shades
        r.set_msaa(4);
        r.begin(0xFF10_1010, &view, &proj);
        r.draw(&Mesh::cube(1.0), &IDENTITY4, 0xFFCC_8844, [-0.4, -1.0, -0.6]);
        let mut aa: Vec<u32> = r.pixels();
        aa.sort();
        aa.dedup();
        assert!(aa.len() > shades.len() + 10, "antialiased edges: {} shades vs {}", aa.len(), shades.len());
        // resizing keeps working
        r.resize(32, 16);
        r.begin(0xFF00_0000, &view, &perspective(0.9, 2.0, 0.1, 50.0));
        r.draw(&Mesh::cube(1.0), &rotate_yx(0.5, 0.2), 0xFFFF_FFFF, [0.0, -1.0, 0.0]);
        assert_eq!(r.pixels().len(), 32 * 16);
    }

    // ---- draw styles ----------------------------------------------------------

    use crate::scene3d::{Draw3d, Primitive, Shade};
    use std::sync::Arc;

    const BLACK: u32 = 0xFF00_0000;
    const SIZE: u32 = 64;

    /// A camera on the z axis that looks at the origin: with perspective
    /// from 5 units away, or orthographic (20 pixels per unit).
    fn camera(ortho: bool) -> Scene3d {
        let view = look_at([0.0, 0.0, 5.0], [0.0; 3], [0.0, 1.0, 0.0]);
        Scene3d::new(BLACK, view, if ortho { orthographic(1.6, 1.0, 0.1, 50.0) } else { perspective(0.9, 1.0, 0.1, 50.0) })
    }

    /// The picture of `scene`, 64 x 64 pixels, without anti-aliasing.
    fn picture(scene: &Scene3d) -> Vec<u32> {
        let mut r = Soft3d::new(SIZE, SIZE);
        r.render(scene);
        r.pixels()
    }

    fn at(px: &[u32], x: u32, y: u32) -> u32 {
        px[(y * SIZE + x) as usize]
    }

    /// The pixels of row `y` (or column `x`) that are not the background.
    fn drawn_in_row(px: &[u32], y: u32) -> Vec<u32> {
        (0..SIZE).filter(|&x| at(px, x, y) != BLACK).collect()
    }
    fn drawn_in_column(px: &[u32], x: u32) -> Vec<u32> {
        (0..SIZE).filter(|&y| at(px, x, y) != BLACK).collect()
    }

    fn segment(a: [f32; 3], b: [f32; 3]) -> Arc<Mesh> {
        Arc::new(Mesh { positions: vec![a, b], indices: vec![0, 1], ..Mesh::default() })
    }

    /// A square in the plane z = `z`, from -s to s, facing +z.
    fn square(s: f32, z: f32) -> Arc<Mesh> {
        Arc::new(Mesh { positions: vec![[-s, -s, z], [s, -s, z], [s, s, z], [-s, s, z]], normals: vec![[0.0, 0.0, 1.0]; 4], indices: vec![0, 1, 2, 0, 2, 3], ..Mesh::default() })
    }

    #[test]
    fn a_line_has_its_width_in_pixels() {
        for ortho in [false, true] {
            // level, through the middle; the right end is much farther away
            let mut scene = camera(ortho);
            scene.draw(&segment([-1.0, 0.0, 2.0], [1.0, 0.0, -3.0]), IDENTITY4, 0xFFFF_FFFF, DrawStyle::lines(4.0));
            let px = picture(&scene);
            for x in [14, 24, 36] {
                assert_eq!(drawn_in_column(&px, x), [30, 31, 32, 33], "ortho {ortho}, column {x}");
            }
            // the ends are cut straight: nothing left of the near end
            let first = drawn_in_row(&px, 32)[0];
            assert!(drawn_in_row(&px, 31)[0] == first && first > 0, "ortho {ortho}");
            // upright, 6 pixels wide
            let mut scene = camera(ortho);
            scene.draw(&segment([0.0, -1.0, 0.0], [0.0, 1.0, 0.0]), IDENTITY4, 0xFFFF_FFFF, DrawStyle::lines(6.0));
            assert_eq!(drawn_in_row(&picture(&scene), 32), [29, 30, 31, 32, 33, 34], "ortho {ortho}");
            // at 45 degrees the line is 4 pixels across: 4 * sqrt(2) along a row
            let mut scene = camera(ortho);
            scene.draw(&segment([-1.0, -1.0, 0.0], [1.0, 1.0, 0.0]), IDENTITY4, 0xFFFF_FFFF, DrawStyle::lines(4.0));
            let across = drawn_in_row(&picture(&scene), 28).len();
            assert!((5..=6).contains(&across), "ortho {ortho}: {across}");
        }
    }

    #[test]
    fn a_line_that_passes_behind_the_camera_draws_right() {
        // A line on the ground under the camera, from far in front to far
        // behind it: it runs from near the middle of the picture down to
        // the lower edge.
        let line = |end: f32| {
            let mut scene = camera(false);
            scene.draw(&segment([0.0, -1.0, -40.0], [0.0, -1.0, end]), IDENTITY4, 0xFFFF_FFFF, DrawStyle::lines(4.0));
            picture(&scene)
        };
        let px = line(30.0);
        for y in [40, 50, 63] {
            assert_eq!(drawn_in_row(&px, y), [30, 31, 32, 33], "row {y}");
        }
        assert!(drawn_in_row(&px, 20).is_empty(), "nothing above the horizon");
        // the same picture as the line that ends just in front of the camera
        assert!(px == line(4.8), "the part behind the camera changes nothing");
        // the other way round too
        let mut scene = camera(false);
        scene.draw(&segment([0.0, -1.0, 30.0], [0.0, -1.0, -40.0]), IDENTITY4, 0xFFFF_FFFF, DrawStyle::lines(4.0));
        assert!(px == picture(&scene));
        // all of it behind the camera: nothing
        let mut scene = camera(false);
        scene.draw(&segment([0.0, -1.0, 30.0], [1.0, -1.0, 6.0]), IDENTITY4, 0xFFFF_FFFF, DrawStyle::lines(4.0));
        assert!(picture(&scene).iter().all(|&p| p == BLACK));
    }

    #[test]
    fn a_point_is_a_square_of_its_size() {
        for ortho in [false, true] {
            let mut scene = camera(ortho);
            // one in the middle, one far away to the upper left: the same size
            let dots = Arc::new(Mesh { positions: vec![[0.0; 3], [-3.0, 3.0, -10.0]], colors: vec![0xFFFF_FFFF, 0xFF00_FF00], indices: vec![0, 1], ..Mesh::default() });
            scene.draw(&dots, IDENTITY4, 0xFFFF_FFFF, DrawStyle::points(6.0));
            let px = picture(&scene);
            assert_eq!(drawn_in_row(&px, 32).iter().filter(|&&x| x >= 29).copied().collect::<Vec<_>>(), [29, 30, 31, 32, 33, 34], "ortho {ortho}");
            assert_eq!(drawn_in_column(&px, 32), [29, 30, 31, 32, 33, 34], "ortho {ortho}");
            assert_eq!(px.iter().filter(|&&p| p == 0xFFFF_FFFF).count(), 36, "ortho {ortho}");
            // the second dot has the color of its vertex
            if !ortho {
                assert_eq!(px.iter().filter(|&&p| p == 0xFF00_FF00).count(), 36);
            }
        }
    }

    #[test]
    fn depth_states_and_bias() {
        let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
        let middle = |scene: &Scene3d| at(&picture(scene), 32, 32);
        // two squares in the same plane: the later one wins
        let plane = square(1.0, 0.0);
        let mut scene = camera(false);
        scene.draw(&plane, IDENTITY4, red, DrawStyle::flat());
        scene.draw(&plane, IDENTITY4, blue, DrawStyle::flat());
        assert_eq!(middle(&scene), blue);
        // a bias pulls the first one in front
        scene.draws[0].style.depth_bias = 0.001;
        assert_eq!(middle(&scene), red);
        // and a negative one pushes the later one back
        scene.draws[0].style.depth_bias = 0.0;
        scene.draws[1].style.depth_bias = -0.001;
        assert_eq!(middle(&scene), red);

        // near (red) drawn first, then far (blue): hidden
        let (near, far) = (square(0.5, 1.0), square(1.0, 0.0));
        let mut scene = camera(false);
        scene.draw(&near, IDENTITY4, red, DrawStyle::flat());
        scene.draw(&far, IDENTITY4, blue, DrawStyle::flat());
        assert_eq!(middle(&scene), red);
        // the near one does not write depth: the far one covers it
        scene.draws[0].style.depth_write = false;
        assert_eq!(middle(&scene), blue);
        // the far one is not depth tested: it shows through
        scene.draws[0].style.depth_write = true;
        scene.draws[1].style.depth_test = false;
        assert_eq!(middle(&scene), blue);
        // half transparent over what is there (x-ray)
        scene.draws[1].color = 0x8000_00FF;
        let mixed = middle(&scene);
        assert!(((mixed >> 16) & 0xFF).abs_diff(0x7F) <= 1 && (mixed & 0xFF).abs_diff(0x80) <= 1, "{mixed:#x}");
    }

    #[test]
    fn culling_the_front_shows_the_inside() {
        // The light shines along the view: the face towards the camera is
        // fully lit, the inside of the face behind it gets only ambient light.
        let cube = Arc::new(Mesh::cube(1.0));
        let middle = |cull: Cull| {
            let mut scene = camera(false);
            scene.light = [0.0, 0.0, -1.0];
            scene.draw(&cube, IDENTITY4, 0xFFFF_FFFF, DrawStyle { cull, ..DrawStyle::default() });
            at(&picture(&scene), 32, 32)
        };
        assert_eq!(middle(Cull::Back), 0xFFFF_FFFF);
        assert_eq!(middle(Cull::None), 0xFFFF_FFFF, "the near face hides the far one");
        assert_eq!(middle(Cull::Front), 0xFF40_4040);
    }

    #[test]
    fn inflate_draws_an_outline_of_its_width() {
        let ball = Arc::new(Mesh::sphere(1.0, 48));
        let (red, white) = (0xFFFF_0000, 0xFFFF_FFFF);
        let outlined = |ortho: bool, pixels: f32| {
            let mut scene = camera(ortho);
            scene.draw(&ball, IDENTITY4, red, DrawStyle { cull: Cull::Front, inflate: pixels, ..DrawStyle::flat() });
            scene.draw(&ball, IDENTITY4, white, DrawStyle::flat());
            picture(&scene)
        };
        // orthographic: the ball is 40 pixels wide, the ring 3 pixels
        let px = outlined(true, 3.0);
        let row: Vec<u32> = (0..SIZE).map(|x| at(&px, x, 32)).collect();
        assert!(row[..9].iter().all(|&p| p == BLACK) && row[9..12].iter().all(|&p| p == red) && row[12..52].iter().all(|&p| p == white), "{row:x?}");
        assert!(row[52..55].iter().all(|&p| p == red) && row[55..].iter().all(|&p| p == BLACK), "{row:x?}");
        let column: Vec<u32> = (0..SIZE).map(|y| at(&px, 32, y)).collect();
        assert_eq!(column.iter().filter(|&&p| p == red).count(), 6);
        // the ring is as wide all around: count its pixels (pi * (23^2 - 20^2))
        let ring = px.iter().filter(|&&p| p == red).count() as f32;
        assert!((ring - 405.0).abs() < 16.0, "{ring}");
        // perspective: the same width
        for pixels in [2.0, 5.0] {
            let px = outlined(false, pixels);
            let reds = drawn_in_row(&px, 32).iter().filter(|&&x| at(&px, x, 32) == red).count() as f32;
            assert!((reds - 2.0 * pixels).abs() <= 1.0, "{pixels}: {reds}");
        }
        // no outline without inflate
        assert!(outlined(false, 0.0).iter().all(|&p| p != red));
    }

    #[test]
    fn studio_and_matcap_are_their_own_looks() {
        let ball = Arc::new(Mesh::sphere(1.0, 24));
        let ambient = std::cell::Cell::new(0x0030_2010);
        let shaded = |shade: Shade, specular: f32, light: [f32; 3], light_in_view: bool, eye: [f32; 3]| {
            let mut scene = Scene3d::new(BLACK, look_at(eye, [0.0; 3], [0.0, 1.0, 0.0]), perspective(0.9, 1.0, 0.1, 50.0));
            (scene.light, scene.light_in_view, scene.ambient) = (light, light_in_view, ambient.get());
            scene.draw(&ball, IDENTITY4, 0xFFC0_A080, DrawStyle { shade, specular, ..DrawStyle::default() });
            picture(&scene)
        };
        let (light, front, side) = ([-0.5, -0.7, -0.5], [0.0, 0.0, 5.0], [5.0, 0.0, 0.0]);
        let lit = shaded(Shade::Lit, 0.0, light, false, front);
        let studio = shaded(Shade::Studio, 0.0, light, false, front);
        let shiny = shaded(Shade::Studio, 1.0, light, false, front);
        let matcap = shaded(Shade::Matcap, 0.0, light, false, front);
        let flat = shaded(Shade::Flat, 0.0, light, false, front);
        // all different, and the same every time
        let looks = [&lit, &studio, &shiny, &matcap, &flat];
        for (i, a) in looks.iter().enumerate() {
            for b in &looks[i + 1..] {
                assert!(a != b);
            }
        }
        assert!(studio == shaded(Shade::Studio, 0.0, light, false, front));
        assert!(matcap == shaded(Shade::Matcap, 0.0, light, false, front));
        // flat: one color
        assert!(flat.iter().all(|&p| p == BLACK || p == 0xFFC0_A080));
        // the highlight makes the brightest pixel brighter, and nothing darker
        let brightest = |px: &[u32]| px.iter().map(|p| p & 0xFF).max().unwrap();
        assert!(brightest(&shiny) > brightest(&studio) + 20, "{} vs {}", brightest(&shiny), brightest(&studio));
        assert!(shiny.iter().zip(&studio).all(|(a, b)| (a & 0xFF) >= (b & 0xFF)));
        // matcap does not use the light
        assert!(matcap == shaded(Shade::Matcap, 0.0, [1.0, 0.0, 0.0], true, front));
        // A light in the world: the ball looks different from another side.
        // A light in the view turns with the camera: the same picture.
        assert!(shaded(Shade::Studio, 0.5, light, false, front) != shaded(Shade::Studio, 0.5, light, false, side));
        let (a, b) = (shaded(Shade::Studio, 0.5, light, true, front), shaded(Shade::Studio, 0.5, light, true, side));
        let differ = a.iter().zip(&b).filter(|(p, q)| (0..3).any(|c| ((*p >> (c * 8)) & 0xFF).abs_diff((*q >> (c * 8)) & 0xFF) > 2)).count();
        assert!(differ < 40, "{differ} pixels differ");
        // a light given in the view is the same light as one in the world
        // for a camera that is not turned
        assert!(shaded(Shade::Lit, 0.0, light, true, front) == lit);
        // The ambient color lights the shadow side (lower left) of the
        // studio look, red more than blue; the lit look does not use it.
        ambient.set(0);
        let (with, without) = (at(&studio, 26, 38), at(&shaded(Shade::Studio, 0.0, light, false, front), 26, 38));
        let gain = |shift: u32| ((with >> shift) & 0xFF) as i32 - ((without >> shift) & 0xFF) as i32;
        assert!(without != BLACK && gain(16) > gain(0) + 10 && gain(0) > 0, "{with:#x} {without:#x}");
        assert!(shaded(Shade::Lit, 0.0, light, false, front) == lit);
    }

    #[test]
    fn vertex_colors_multiply_the_color_of_the_draw() {
        let mut quad = (*square(1.0, 0.0)).clone();
        quad.colors = vec![0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FFFF];
        let mut scene = camera(true);
        scene.draw(&Arc::new(quad), IDENTITY4, 0xFFFF_FFFF, DrawStyle::flat());
        let px = picture(&scene);
        // the square is 40 pixels wide: its corners are near (12, 51) ... (51, 12)
        let near = |p: u32, want: u32| (0..3).all(|c| ((p >> (c * 8)) & 0xFF).abs_diff((want >> (c * 8)) & 0xFF) < 16);
        assert!(near(at(&px, 12, 51), 0xFFFF_0000) && near(at(&px, 51, 51), 0xFF00_FF00), "{:#x} {:#x}", at(&px, 12, 51), at(&px, 51, 51));
        assert!(near(at(&px, 51, 12), 0xFF00_00FF) && near(at(&px, 12, 12), 0xFFFF_FFFF));
        // the color of the draw takes the green away
        scene.draws[0].color = 0xFFFF_00FF;
        let px = picture(&scene);
        assert!(near(at(&px, 51, 51), BLACK) && near(at(&px, 12, 12), 0xFFFF_00FF));
        assert!(matches!(scene.draws[0].style.primitive, Primitive::Triangles));
    }

    #[test]
    fn a_texture_colors_a_mesh_and_repeats() {
        // 2 x 2 texels: red, green / blue, half transparent white
        let (red, green, blue) = (0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF);
        let texture = Arc::new(Texture3d::new(2, 2, vec![red, green, blue, 0x80FF_FFFF]));
        // A square, 40 pixels wide from pixel 12. The texture is on it twice
        // each way: one texel is 10 pixels. 0, 0 is at the top left.
        let mut quad = (*square(1.0, 0.0)).clone();
        quad.uvs = vec![[0.0, 2.0], [2.0, 2.0], [2.0, 0.0], [0.0, 0.0]];
        let quad = Arc::new(quad);
        let mut scene = camera(true);
        scene.clear = 0xFF00_0000;
        scene.draw_textured(&quad, IDENTITY4, 0xFFFF_FFFF, DrawStyle::flat(), &texture);
        let px = picture(&scene);
        // Near the middle of a texel is the texel's color. (Not exactly:
        // the middle of a texel is between two pixels here, so a little of
        // the texels next to it is mixed in.)
        let near = |p: u32, want: u32| (0..4).all(|c| ((p >> (c * 8)) & 0xFF).abs_diff((want >> (c * 8)) & 0xFF) < 0x28);
        let is = |pixels: &[u32], x: u32, y: u32, want: u32| assert!(near(at(pixels, x, y), want), "{x},{y}: {:#x}, not {want:#x}", at(pixels, x, y));
        is(&px, 17, 17, red);
        is(&px, 27, 17, green);
        is(&px, 17, 27, blue);
        // half transparent white over the black background
        is(&px, 27, 27, 0xFF80_8080);
        // it repeats to the right and down
        is(&px, 37, 17, red);
        is(&px, 47, 17, green);
        is(&px, 17, 37, red);
        is(&px, 47, 37, green);
        // between two texels the colors mix (red and green: both there)
        let mixed = at(&px, 22, 17);
        assert!((mixed >> 16) & 0xFF > 0x40 && (mixed >> 8) & 0xFF > 0x40, "{mixed:#x}");
        // outside the square: nothing
        assert_eq!(at(&px, 5, 5), 0xFF00_0000);

        // the color of the draw and of the vertices multiply the texel
        scene.draws[0].color = 0xFF80_FFFF;
        is(&picture(&scene), 17, 17, 0xFF80_0000);
        // shading too: lit from the front, then turned away from the light
        scene.draws[0] = Draw3d { color: 0xFFFF_FFFF, style: DrawStyle::default(), ..scene.draws[0].clone() };
        scene.light = [0.0, 0.0, -1.0];
        is(&picture(&scene), 17, 17, red);
        scene.light = [0.0, 0.0, 1.0];
        is(&picture(&scene), 17, 17, 0xFF40_0000);

        // lines and points do not use the texture, and a texture without texels is none
        let mut lines = camera(true);
        lines.draw_textured(&segment([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]), IDENTITY4, 0xFFFF_FFFF, DrawStyle::lines(4.0), &texture);
        assert_eq!(at(&picture(&lines), 32, 32), 0xFFFF_FFFF);
        drop(lines);
        let broken = Arc::new(Texture3d::new(2, 2, vec![red]));
        let mut plain = camera(true);
        plain.draw_textured(&quad, IDENTITY4, 0xFF12_3456, DrawStyle::flat(), &broken);
        assert_eq!(at(&picture(&plain), 17, 17), 0xFF12_3456);

        // A renderer keeps its copy while the app holds the texture, and
        // drops it when the app dropped it and a later frame does not use it.
        let mut r = Soft3d::new(SIZE, SIZE);
        r.render(&scene);
        r.render(&scene);
        assert_eq!(Arc::strong_count(&texture), 3, "the test, the scene and the renderer");
        scene.draws.clear();
        for _ in 0..3 {
            r.render(&scene);
        }
        assert_eq!(Arc::strong_count(&texture), 2, "the app still has it: the copy stays");
        let held = Arc::downgrade(&texture);
        drop(texture);
        assert!(held.upgrade().is_some(), "only a frame frees it");
        r.render(&scene);
        assert!(held.upgrade().is_none(), "the renderer let go of it");
    }

    // ---- materials ----------------------------------------------------------------

    use crate::mesh3d::{MaterialLights, MaterialPixel, MaterialUniforms, shade_material};
    use crate::scene3d::{AlphaMode3d, Material3d, Wrap, srgb_to_linear};

    /// The square of `square(1.0, 0.0)` with texture coordinates: u from
    /// left to right, v from top to bottom, both from `from` to `to`. With
    /// the orthographic camera it covers the pixels 12..52 each way.
    fn uv_square(from: f32, to: f32) -> Arc<Mesh> {
        let mut quad = (*square(1.0, 0.0)).clone();
        quad.uvs = vec![[from, to], [to, to], [to, from], [from, from]];
        Arc::new(quad)
    }

    /// A texture of `width x height` texels, read without smoothing.
    fn nearest(width: u32, height: u32, pixels: Vec<u32>) -> Arc<Texture3d> {
        Arc::new(Texture3d { nearest: true, ..Texture3d::new(width, height, pixels) })
    }

    /// The orthographic camera with the light along `light` (in the world,
    /// which is also the view here) and the ambient color `ambient`.
    fn lit_scene(light: [f32; 3], ambient: u32) -> Scene3d {
        let mut scene = camera(true);
        (scene.light, scene.ambient) = (light, ambient);
        scene
    }

    /// The picture of `material` on the square, in `scene`.
    fn material_picture(mut scene: Scene3d, mesh: &Arc<Mesh>, material: Material3d) -> Vec<u32> {
        scene.draw_material(mesh, IDENTITY4, DrawStyle::default(), &Arc::new(material));
        picture(&scene)
    }

    fn channels(p: u32) -> [u32; 4] {
        [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF, p >> 24]
    }

    /// The sum of r g b: how bright a pixel is.
    fn brightness_of(p: u32) -> u32 {
        let [r, g, b, _] = channels(p);
        r + g + b
    }

    /// `p` and `want` differ by at most `most` in every channel.
    fn assert_near(p: u32, want: u32, most: u32, what: &str) {
        let (a, b) = (channels(p), channels(want));
        assert!((0..4).all(|c| a[c].abs_diff(b[c]) <= most), "{what}: {p:#010x}, not {want:#010x}");
    }

    /// A material that only glows: black metal (it reflects nothing), so
    /// the pixel is exactly the emissive light.
    fn glowing() -> Material3d {
        Material3d { base_color: [0.0, 0.0, 0.0, 1.0], metallic: 1.0, emissive: [1.0; 3], ..Material3d::default() }
    }

    /// The pixel a glowing material (see [`glowing`]) shows for the sRGB
    /// color `texel` of its emissive map: the texel in linear light after
    /// the tone mapping.
    fn glow(texel: u32) -> u32 {
        let [r, g, b, _] = channels(texel).map(|c| srgb_to_linear(c as f32 / 255.0));
        let [r, g, b] = crate::mesh3d::tone_map([r, g, b]).map(|c| (crate::scene3d::linear_to_srgb(c.clamp(0.0, 1.0)) * 255.0).round() as u32);
        0xFF00_0000 | r << 16 | g << 8 | b
    }

    #[test]
    fn srgb_curves_are_exact_and_inverse() {
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
        assert!((srgb_to_linear(0.5) - 0.214_041).abs() < 1e-5);
        for i in 0..=255 {
            let c = i as f32 / 255.0;
            assert!((crate::scene3d::linear_to_srgb(srgb_to_linear(c)) - c).abs() < 1e-5, "{i}");
        }
        // the tables of the CPU renderer are as good as exact
        let tables = TableCurves::get();
        for i in 0..=100_000 {
            let c = i as f32 / 100_000.0;
            assert!((tables.decode(c) - srgb_to_linear(c)).abs() < 2e-5, "decode {c}");
            assert!((tables.encode(c) - crate::scene3d::linear_to_srgb(c)).abs() < 2e-5, "encode {c}");
        }
    }

    #[test]
    fn emissive_light_in_a_dark_scene_gives_back_the_texel() {
        // no ambient light, the key light from behind: only the glow is seen
        let dark = lit_scene([0.0, 0.0, 1.0], 0);
        let texels = vec![0xFF80_4020, 0xFF10_C0F0, 0xFFFF_FFFF, 0xFF03_0201];
        let map = nearest(2, 2, texels.clone());
        let px = material_picture(dark.clone(), &uv_square(0.0, 1.0), Material3d { emissive_map: Some(map), ..glowing() });
        // sRGB to linear, the tone mapping, and back
        for (x, y, texel) in [(20, 20, texels[0]), (44, 20, texels[1]), (20, 44, texels[2]), (44, 44, texels[3])] {
            assert_near(at(&px, x, y), glow(texel), 1, &format!("{x},{y}"));
        }
        // the factor scales the light (in linear light); a dim pure color
        // stays as it is
        let px = material_picture(dark.clone(), &uv_square(0.0, 1.0), Material3d { emissive: [0.214_041, 0.0, 0.0], ..glowing() });
        assert_near(at(&px, 32, 32), 0xFF80_0000, 1, "half red");
        // without emissive light the black metal is black
        let px = material_picture(dark, &uv_square(0.0, 1.0), Material3d { emissive: [0.0; 3], ..glowing() });
        assert_eq!(at(&px, 32, 32), BLACK);
    }

    #[test]
    fn a_base_map_is_lit_by_the_formula() {
        // the key light along the view, some ambient light
        let scene = lit_scene([0.0, 0.0, -1.0], 0x0030_2010);
        let texel = 0xFF80_40C0;
        let map = Arc::new(Texture3d::new(1, 1, vec![texel]));
        let material = Material3d { base_color: [0.9, 1.0, 0.8, 1.0], base_map: Some(map), roughness: 0.6, ..Material3d::default() };
        let px = material_picture(scene.clone(), &uv_square(0.0, 1.0), material.clone());
        // the formula, for a normal towards the viewer
        let push = MeshPush::with(&scene, &IDENTITY4, 0xFFFF_FFFF, &DrawStyle { shade: Shade::Studio, ..DrawStyle::default() }, (SIZE, SIZE));
        let t = channels(texel).map(|c| c as f32 / 255.0);
        let mut pixel = MaterialPixel { normal: [0.0, 0.0, 1.0], ..MaterialPixel::default() };
        pixel.texels[0] = [t[0], t[1], t[2], 1.0];
        let want = shade_material(&MaterialLights::new(&push), &MaterialUniforms::new(&material), &pixel).unwrap();
        let byte = |c: f32| (c * 255.0).round() as u32;
        let want = 0xFF00_0000 | byte(want[0]) << 16 | byte(want[1]) << 8 | byte(want[2]);
        assert_near(at(&px, 32, 32), want, 1, "the formula");
        // the light turned away: only the ambient and the fill light are left
        let px_away = material_picture(lit_scene([0.0, 0.0, 1.0], 0x0030_2010), &uv_square(0.0, 1.0), material);
        assert!(brightness_of(at(&px_away, 32, 32)) + 100 < brightness_of(at(&px, 32, 32)));
    }

    #[test]
    fn a_metallic_roughness_map_changes_the_highlight() {
        let scene = lit_scene([0.0, 0.0, -1.0], 0);
        // left: rough; right: smooth (green is the roughness)
        let map = nearest(2, 1, vec![0xFF00_FF00, 0xFF00_3000]);
        let material = Material3d { base_color: [0.2, 0.2, 0.2, 1.0], metallic_roughness_map: Some(map), ..Material3d::default() };
        let px = material_picture(scene.clone(), &uv_square(0.0, 1.0), material.clone());
        let (rough, smooth) = (at(&px, 20, 32), at(&px, 44, 32));
        assert!(brightness_of(smooth) > brightness_of(rough) + 150, "{rough:#x} {smooth:#x}");
        // blue is the metallic part: a red metal reflects red, not white
        let red = |blue: u32| {
            let map = Arc::new(Texture3d::new(1, 1, vec![0xFF00_FF00 | blue]));
            let material = Material3d { base_color: [0.8, 0.05, 0.05, 1.0], metallic: 1.0, metallic_roughness_map: Some(map), ..Material3d::default() };
            at(&material_picture(scene.clone(), &uv_square(0.0, 1.0), material), 32, 32)
        };
        let (plastic, metal) = (channels(red(0)), channels(red(255)));
        assert!(plastic[1] > metal[1] + 20, "the green of the white highlight: {plastic:?} {metal:?}");
        assert!(metal[0] > metal[1] * 3, "{metal:?}");
    }

    #[test]
    fn a_normal_map_tilts_the_lighting() {
        // the light comes from the left, then from above
        let from_left = lit_scene([1.0, 0.0, -1.0], 0);
        let from_above = lit_scene([0.0, -1.0, -1.0], 0);
        let flat = nearest(1, 1, vec![0xFF80_80FF]);
        // left half: the normal leans left (x < 0); right half: right
        let sideways = nearest(2, 1, vec![0xFF33_80E6, 0xFFCC_80E6]);
        // top half: the normal leans up (y > 0, glTF: green is up); bottom half: down
        let upwards = nearest(1, 2, vec![0xFF80_CCE6, 0xFF80_33E6]);
        let mesh = uv_square(0.0, 1.0);
        let lit = |scene: &Scene3d, map: &Arc<Texture3d>| material_picture(scene.clone(), &mesh, Material3d { normal_map: Some(map.clone()), ..Material3d::default() });
        let px = lit(&from_left, &sideways);
        let (left, right) = (brightness_of(at(&px, 20, 32)), brightness_of(at(&px, 44, 32)));
        assert!(left > right + 60, "{left} {right}");
        let px = lit(&from_above, &upwards);
        let (top, bottom) = (brightness_of(at(&px, 32, 20)), brightness_of(at(&px, 32, 44)));
        assert!(top > bottom + 60, "{top} {bottom}");
        // a flat normal map (0.5, 0.5, 1) changes nothing
        let plain = material_picture(from_left.clone(), &mesh, Material3d::default());
        let px = lit(&from_left, &flat);
        assert_near(at(&px, 32, 32), at(&plain, 32, 32), 2, "flat normal map");
        // the scale 0 takes the bend away
        let px = material_picture(from_left.clone(), &mesh, Material3d { normal_map: Some(sideways.clone()), normal_scale: 0.0, ..Material3d::default() });
        assert_near(at(&px, 20, 32), at(&px, 44, 32), 1, "normal scale 0");
        // Mirrored texture coordinates (u from right to left) turn the
        // tangent around: the texel that leans to -u is on the right half
        // now and leans right, away from the light.
        let mut mirrored = (*mesh).clone();
        mirrored.uvs = vec![[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]];
        let px = material_picture(from_left, &Arc::new(mirrored), Material3d { normal_map: Some(sideways), ..Material3d::default() });
        assert!(brightness_of(at(&px, 20, 32)) > brightness_of(at(&px, 44, 32)) + 60);
    }

    #[test]
    fn occlusion_darkens_the_ambient_light() {
        // white ambient light, the key light from behind
        let scene = lit_scene([0.0, 0.0, 1.0], 0x00FF_FFFF);
        // left: occluded; right: open
        let map = nearest(2, 1, vec![0xFF00_0000, 0xFFFF_FFFF]);
        let occluded = |strength: f32| material_picture(scene.clone(), &uv_square(0.0, 1.0), Material3d { occlusion_map: Some(map.clone()), occlusion_strength: strength, ..Material3d::default() });
        let px = occluded(1.0);
        let (dark, open) = (brightness_of(at(&px, 20, 32)), brightness_of(at(&px, 44, 32)));
        assert!(open > dark + 200, "{dark} {open}");
        // the occlusion does not take the fill light away
        assert!(dark > 0);
        // strength 0: no occlusion
        let px = occluded(0.0);
        assert_eq!(at(&px, 20, 32), at(&px, 44, 32));
        // the key light is not occluded
        let px = material_picture(lit_scene([0.0, 0.0, -1.0], 0), &uv_square(0.0, 1.0), Material3d { occlusion_map: Some(map), ..Material3d::default() });
        assert_eq!(at(&px, 20, 32), at(&px, 44, 32));
    }

    #[test]
    fn alpha_modes_mask_blend_and_ignore() {
        let scene = lit_scene([0.0, 0.0, -1.0], 0);
        // left: alpha 0.25; right: alpha 1
        let map = nearest(2, 1, vec![0x40FF_FFFF, 0xFFFF_FFFF]);
        let with = |alpha: AlphaMode3d| material_picture(scene.clone(), &uv_square(0.0, 1.0), Material3d { base_map: Some(map.clone()), alpha, ..Material3d::default() });
        // mask: the left half is not drawn, the right half is opaque
        let px = with(AlphaMode3d::Mask(0.5));
        assert_eq!(at(&px, 20, 32), BLACK);
        assert!(brightness_of(at(&px, 44, 32)) > 600 && at(&px, 44, 32) >> 24 == 0xFF);
        // a lower cutoff keeps it
        assert_ne!(at(&with(AlphaMode3d::Mask(0.2)), 20, 32), BLACK);
        // opaque: alpha does not matter
        let px = with(AlphaMode3d::Opaque);
        assert_eq!(at(&px, 20, 32), at(&px, 44, 32));
        // blend: a quarter of the color over black
        let px = with(AlphaMode3d::Blend);
        let (quarter, full) = (channels(at(&px, 20, 32))[0], channels(at(&px, 44, 32))[0]);
        assert!(quarter.abs_diff(full / 4) <= 2, "{quarter} {full}");
        // a masked pixel writes no depth: what is drawn later behind it shows
        let mut scene = scene.clone();
        let material = Arc::new(Material3d { base_map: Some(map.clone()), alpha: AlphaMode3d::Mask(0.5), ..Material3d::default() });
        scene.draw_material(&uv_square(0.0, 1.0), IDENTITY4, DrawStyle::default(), &material);
        scene.draw(&square(1.5, -1.0), IDENTITY4, 0xFF00_00FF, DrawStyle::flat());
        let px = picture(&scene);
        assert_eq!(at(&px, 20, 32), 0xFF00_00FF);
        assert_ne!(at(&px, 44, 32), 0xFF00_00FF);
    }

    #[test]
    fn double_sided_materials_light_the_back() {
        let scene = lit_scene([0.0, 0.0, -1.0], 0x0020_2020);
        // the square turned around: the camera sees its back
        let back = rotate_yx(std::f32::consts::PI, 0.0);
        let draw = |double_sided: bool| {
            let mut scene = scene.clone();
            let material = Arc::new(Material3d { double_sided, ..Material3d::default() });
            scene.draw_material(&uv_square(0.0, 1.0), back, DrawStyle { cull: Cull::None, ..DrawStyle::default() }, &material);
            at(&picture(&scene), 32, 32)
        };
        let (one, two) = (draw(false), draw(true));
        assert_ne!(one, BLACK, "the back is drawn (Cull::None)");
        assert!(brightness_of(two) > brightness_of(one) + 300, "{one:#x} {two:#x}");
    }

    #[test]
    fn wraps_and_nearest_are_honored() {
        // two texels: red | green; the square has u from -1 to 2 (three copies)
        let (red, green) = (0xFFFF_0000, 0xFF00_FF00);
        let mesh = uv_square(-1.0, 2.0);
        let texture = |wrap: Wrap, nearest: bool| Arc::new(Texture3d { wrap: [wrap; 2], nearest, ..Texture3d::new(2, 1, vec![red, green]) });
        // The square is 40 pixels wide; one copy is 13.3 pixels, one texel
        // 6.7. Pixels at the middle of the six texels across:
        let xs = [15, 22, 28, 35, 42, 48];
        let plain = |t: &Arc<Texture3d>| {
            let mut scene = camera(true);
            scene.draw_textured(&mesh, IDENTITY4, 0xFFFF_FFFF, DrawStyle::flat(), t);
            picture(&scene)
        };
        let glowing_map = |t: &Arc<Texture3d>| material_picture(lit_scene([0.0, 0.0, 1.0], 0), &mesh, Material3d { emissive_map: Some(t.clone()), ..glowing() });
        let cases = [
            (Wrap::Repeat, [red, green, red, green, red, green]),
            (Wrap::Clamp, [red, red, red, green, green, green]),
            (Wrap::Mirror, [green, red, red, green, green, red]),
        ];
        for (wrap, want) in cases {
            for (path, px) in [("plain", plain(&texture(wrap, true))), ("material", glowing_map(&texture(wrap, true)))] {
                for (x, want) in xs.iter().zip(want) {
                    // the material's light is tone mapped
                    let want = if path == "material" { glow(want) } else { want };
                    assert_near(at(&px, *x, 32), want, 1, &format!("{wrap:?} {path} at {x}"));
                }
            }
        }
        // nearest: no colors in between; bilinear: red and green mix between texels
        let mixed = |px: &[u32]| (12..52).map(|x| at(px, x, 32)).filter(|&p| (p >> 16) & 0xFF > 0x30 && (p >> 8) & 0xFF > 0x30).count();
        for (path, sharp, smooth) in [("plain", plain(&texture(Wrap::Repeat, true)), plain(&texture(Wrap::Repeat, false))), ("material", glowing_map(&texture(Wrap::Repeat, true)), glowing_map(&texture(Wrap::Repeat, false)))] {
            assert_eq!(mixed(&sharp), 0, "{path}: nearest");
            assert!(mixed(&smooth) > 10, "{path}: bilinear: {}", mixed(&smooth));
        }
    }

    #[test]
    fn lines_ignore_the_material_and_other_draws_stay_the_same() {
        let material = Arc::new(Material3d { base_color: [srgb_to_linear(128.0 / 255.0), 0.0, 0.0, 1.0], emissive: [1.0; 3], ..Material3d::default() });
        assert_eq!(material.plain_color(), 0xFF80_0000);
        let mut scene = camera(true);
        scene.draw_material(&segment([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]), IDENTITY4, DrawStyle::lines(4.0), &material);
        assert_eq!(at(&picture(&scene), 32, 32), 0xFF80_0000);
        // a draw after a material draw is drawn as before (the plain program again)
        let mut plain = camera(true);
        plain.draw(&square(1.0, 0.0), IDENTITY4, 0xFF12_3456, DrawStyle::flat());
        let want = picture(&plain);
        plain.draws.insert(0, Draw3d { material: Some(material), ..plain.draws[0].clone() });
        plain.draws[0].style.depth_write = false;
        let px = picture(&plain);
        assert!(px == want);
    }

    #[test]
    fn a_scene_with_one_sample_has_exact_colors() {
        let ball = Arc::new(Mesh::sphere(1.0, 16));
        let mut scene = camera(false);
        scene.draw(&ball, IDENTITY4, 0xFF01_0203, DrawStyle::flat());
        scene.draw(&segment([-1.5, -1.5, 0.0], [1.5, 1.5, 1.0]), IDENTITY4, 0xFFFE_FDFC, DrawStyle::lines(3.0));
        let mut r = Soft3d::new(SIZE, SIZE);
        r.set_msaa(4);
        // smooth: colors between the ids on the edges
        r.render(&scene);
        let ids = [BLACK, 0xFF01_0203, 0xFFFE_FDFC];
        assert!(r.pixels().iter().any(|p| !ids.contains(p)));
        // one sample: only the ids, whatever `set_msaa` said
        scene.samples = 1;
        r.render(&scene);
        let px = r.pixels();
        assert!(px.iter().all(|p| ids.contains(p)));
        assert!(ids.iter().all(|id| px.contains(id)));
        // and smooth again for the next scene
        scene.samples = 4;
        r.render(&scene);
        assert!(r.pixels().iter().any(|p| !ids.contains(p)));
    }

    /// A 3D view that changes size every frame (a splitter drag), with MSAA
    /// on. The old buffers were freed before fatmap copied the last samples
    /// into them: it wrote into freed memory. That is silent on most Linux
    /// runs and a crash on Windows; an address sanitizer build of fatmap
    /// shows it at the first resize.
    #[test]
    fn a_view_that_changes_size_every_frame() {
        let mut r = Soft3d::new(1, 1);
        r.set_msaa(4);
        let view = look_at([2.5, 2.0, 3.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let mut seed = 0x2545_F491u32;
        let mut next = |most: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            1 + seed % most
        };
        for frame in 0..400 {
            // sizes that grow, shrink and jump, like a drag does
            let (w, h) = if frame % 7 == 0 { (next(900), next(700)) } else { (200 + frame % 31, 150 + frame % 17) };
            r.resize(w, h);
            r.begin(0xFF10_1010, &view, &perspective(0.9, w as f32 / h as f32, 0.1, 50.0));
            r.draw(&Mesh::cube(1.0), &rotate_yx(frame as f32 * 0.1, 0.2), 0xFFCC_8844, [-0.4, -1.0, -0.6]);
            let px = r.pixels();
            assert_eq!(px.len(), (w * h) as usize);
            assert_eq!(px[0], 0xFF10_1010, "frame {frame}: the corner shows the clear color");
        }
    }
}
