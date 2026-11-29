//! The vertex stage of the built-in 3D pipeline, shared by every path.
//!
//! A [`Scene3d`] is drawn by four renderers: the CPU (`soft3d`) and the
//! Vulkan, Direct3D 12 and Metal backends. They must give the same picture,
//! so the maths lives here once:
//!
//! - [`MeshVertex`]: one vertex as the GPU reads it (36 bytes).
//! - [`expand_vertices`], [`expand_indices`]: a mesh as the pipeline draws
//!   it. Lines and points become quads here, once per mesh: four vertices
//!   per line segment or dot. The vertex stage then moves the corners on
//!   the screen. So 100 000 dots or lines are one draw call, and a frame
//!   does no work per dot on the CPU.
//! - [`MeshPush`]: what changes per draw call (128 bytes).
//! - [`vertex_stage`]: the vertex shader, in Rust. The CPU renderer runs it;
//!   `shaders/mesh3d.vert` (GLSL), `shaders/hlsl/mesh3d.vs.hlsl` and
//!   `shaders/msl/mesh3d.metal` are the same functions with the same names
//!   and constants. Change them together.
//! - [`MeshState`]: the culling and depth states of a draw.

use crate::scene3d::{AMBIENT, AlphaMode3d, Cull, Draw3d, DrawStyle, MATERIAL_MAPS, Material3d, Primitive, Scene3d, Shade, Texture3d, linear_to_srgb, srgb_to_linear};
use std::sync::Arc;
use crate::soft3d::{Mat4, Mesh, dot, mat_mul, normal_matrix, unit_light};
use std::borrow::Cow;

/// Bytes of one vertex of the 3D pipeline.
pub const MESH_VERTEX_SIZE: usize = 36;

/// One vertex as the 3D shaders read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshVertex {
    pub position: [f32; 3],
    /// Triangles: the normal. Lines: the position of the other end.
    pub normal: [f32; 3],
    /// Triangles: texture coordinates. Lines: x is the side of the line
    /// this corner is on, 1 or -1. Points: the corner of the dot, 1 or -1
    /// each.
    pub uv: [f32; 2],
    /// Straight alpha r g b a, 0..255.
    pub color: [u8; 4],
}

const _: () = assert!(size_of::<MeshVertex>() == MESH_VERTEX_SIZE);

/// How the indices of a mesh are read ([`Primitive`] without its size).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimitiveKind {
    Triangles,
    Lines,
    Points,
}

impl Primitive {
    pub fn kind(&self) -> PrimitiveKind {
        match self {
            Primitive::Triangles => PrimitiveKind::Triangles,
            Primitive::Lines { .. } => PrimitiveKind::Lines,
            Primitive::Points { .. } => PrimitiveKind::Points,
        }
    }
}

impl PrimitiveKind {
    /// How many indices the pipeline draws for a mesh with `indices` indices.
    pub fn index_count(self, indices: usize) -> usize {
        match self {
            PrimitiveKind::Triangles => indices,
            PrimitiveKind::Lines => indices / 2 * 6,
            PrimitiveKind::Points => indices * 6,
        }
    }
}

impl Draw3d {
    /// How many indices the pipeline draws for this draw call (0: nothing).
    pub fn index_count(&self) -> usize {
        self.style.primitive.kind().index_count(self.mesh.indices.len())
    }

    /// The texture this draw call is drawn with, if any. None for a draw
    /// that uses its material.
    pub fn base_texture(&self) -> Option<&Arc<Texture3d>> {
        if self.material().is_some() {
            return None;
        }
        self.style.base_texture(self.texture.as_ref())
    }

    /// The material this draw call is lit with per pixel, if any: only
    /// triangles that are not inflated use it.
    pub fn material(&self) -> Option<&Arc<Material3d>> {
        self.material.as_ref().filter(|_| self.style.primitive == Primitive::Triangles && self.style.inflate == 0.0)
    }
}

impl DrawStyle {
    /// `texture` if a draw with this style uses a texture: triangles that
    /// are not inflated. Lines and points have other things where the
    /// texture coordinates are. A texture without texels is no texture.
    pub fn base_texture<'a>(&self, texture: Option<&'a Arc<Texture3d>>) -> Option<&'a Arc<Texture3d>> {
        texture.filter(|t| self.primitive == Primitive::Triangles && self.inflate == 0.0 && t.is_valid())
    }
}

/// Vertex `i` of `mesh`. Missing normals, texture coordinates and colors
/// are zero, zero and white.
fn mesh_vertex(mesh: &Mesh, i: usize) -> MeshVertex {
    let c = mesh.colors.get(i).copied().unwrap_or(0xFFFF_FFFF);
    MeshVertex {
        position: mesh.positions.get(i).copied().unwrap_or_default(),
        normal: mesh.normals.get(i).copied().unwrap_or_default(),
        uv: mesh.uvs.get(i).copied().unwrap_or_default(),
        color: [(c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8],
    }
}

/// The corners of a dot, counter-clockwise.
const CORNERS: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
/// The two triangles of a quad with the corners 0 1 2 3.
const QUAD: [u32; 6] = [0, 1, 2, 0, 2, 3];

/// The vertices the pipeline draws for `mesh`, in order.
///
/// - Triangles: the vertices of the mesh.
/// - Lines: four per segment (two indices). Two at each end, one for each
///   side of the line. Each knows the other end, so the vertex stage can
///   find the direction of the line on the screen.
/// - Points: four per index, the corners of the dot.
pub fn expand_vertices(mesh: &Mesh, kind: PrimitiveKind, mut emit: impl FnMut(MeshVertex)) {
    match kind {
        PrimitiveKind::Triangles => (0..mesh.positions.len()).for_each(|i| emit(mesh_vertex(mesh, i))),
        PrimitiveKind::Lines => {
            for &[a, b] in mesh.indices.as_chunks::<2>().0 {
                let (a, b) = (mesh_vertex(mesh, a as usize), mesh_vertex(mesh, b as usize));
                // Seen from the other end the line runs the other way: the
                // sides swap, so that corners 0 and 3 are on the same side.
                for (this, other, side) in [(a, b, 1.0), (a, b, -1.0), (b, a, 1.0), (b, a, -1.0)] {
                    emit(MeshVertex { normal: other.position, uv: [side, 0.0], ..this });
                }
            }
        }
        PrimitiveKind::Points => {
            for &i in &mesh.indices {
                let v = mesh_vertex(mesh, i as usize);
                CORNERS.iter().for_each(|&uv| emit(MeshVertex { uv, ..v }));
            }
        }
    }
}

/// The indices that go with [`expand_vertices`]: always triangles.
pub fn expand_indices(mesh: &Mesh, kind: PrimitiveKind) -> Cow<'_, [u32]> {
    let quads = match kind {
        PrimitiveKind::Triangles => return Cow::Borrowed(&mesh.indices),
        PrimitiveKind::Lines => mesh.indices.len() / 2,
        PrimitiveKind::Points => mesh.indices.len(),
    };
    Cow::Owned((0..quads as u32).flat_map(|q| QUAD.map(|k| q * 4 + k)).collect())
}

// ---- states -----------------------------------------------------------------------

/// The fixed states of a draw call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshState {
    pub cull: Cull,
    /// On: a pixel is drawn where its depth is less than or equal to the
    /// depth buffer. Off: everywhere.
    pub depth_test: bool,
    pub depth_write: bool,
}

impl MeshState {
    /// How many different states there are.
    pub const COUNT: usize = 12;

    /// A number below [`MeshState::COUNT`], for tables of pipeline states.
    pub fn index(self) -> usize {
        self.cull as usize * 4 + self.depth_index()
    }

    /// A number below 4 for the two depth switches.
    pub fn depth_index(self) -> usize {
        self.depth_test as usize * 2 + self.depth_write as usize
    }

    /// Every state, in the order of [`MeshState::index`].
    pub fn all() -> [MeshState; MeshState::COUNT] {
        std::array::from_fn(|i| MeshState { cull: [Cull::None, Cull::Back, Cull::Front][i / 4], depth_test: i & 2 != 0, depth_write: i & 1 != 0 })
    }
}

impl DrawStyle {
    /// The fixed states of a draw with this style. Lines and points are
    /// never culled: they have no front.
    pub fn state(&self) -> MeshState {
        let cull = if self.primitive == Primitive::Triangles { self.cull } else { Cull::None };
        MeshState { cull, depth_test: self.depth_test, depth_write: self.depth_write }
    }
}

// ---- per draw call ----------------------------------------------------------------

// The bits of `MeshPush::mode`. The shaders have the same constants.
pub const SHADE_FLAT: u32 = 0;
pub const SHADE_LIT: u32 = 1;
pub const SHADE_STUDIO: u32 = 2;
pub const SHADE_MATCAP: u32 = 3;
pub const SHADE_MASK: u32 = 3;
pub const EXPAND_LINE: u32 = 4;
pub const EXPAND_POINT: u32 = 8;
pub const EXPAND_INFLATE: u32 = 12;
pub const EXPAND_MASK: u32 = 12;

/// What changes per draw call of the 3D pipeline (the push constants of
/// shaders/mesh3d.vert, the uniforms of the other shader languages).
/// 128 bytes: the most push constants every Vulkan GPU has.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshPush {
    /// Model to clip space: y up, depth 0..1.
    pub mvp: Mat4,
    /// Three rows of four numbers. What they hold depends on `mode`:
    ///
    /// - Shaded triangles: xyz is a row of the normal matrix (mesh normals
    ///   to view space). The three w are the unit direction of the light in
    ///   view space (zero when the shading uses no light).
    /// - Inflated triangles: xyz is a row of the matrix that turns a mesh
    ///   normal into a direction in clip space (its x, y and w). The three
    ///   w are the target's width and height and the pixels to move.
    /// - Lines and points: xyz is not used. The three w are the target's
    ///   width and height and the width of the line or the size of the dot,
    ///   in pixels.
    pub normal: [[f32; 4]; 3],
    /// Straight alpha, r in the lowest byte, then g, b, a.
    pub color: u32,
    /// The scene's ambient color (r in the lowest byte, then g, b). The
    /// top byte is the strength of the highlight, 0..255.
    pub ambient: u32,
    /// `SHADE_*` for shaded triangles, or one of `EXPAND_*`.
    pub mode: u32,
    /// `z -= depth_bias * w` in clip space.
    pub depth_bias: f32,
}

const _: () = assert!(size_of::<MeshPush>() == 128);

/// 0xAARRGGBB as r g b a bytes, r lowest (what `unpack_color` reads).
fn rgba8(color: u32) -> u32 {
    (color & 0xFF00_FF00) | ((color >> 16) & 0xFF) | ((color & 0xFF) << 16)
}

impl MeshPush {
    /// The data of one draw call of `scene` into a target of `viewport`
    /// device pixels.
    ///
    /// A draw with a material is a `Shade::Studio` draw here: the rows are
    /// the normal matrix and the light, which the material's pixel shader
    /// reads. A renderer that does not draw materials draws it like that,
    /// in the draw's color.
    pub fn new(scene: &Scene3d, draw: &Draw3d, viewport: (u32, u32)) -> MeshPush {
        if draw.material().is_some() {
            let style = DrawStyle { shade: Shade::Studio, ..draw.style };
            return MeshPush::with(scene, &draw.model, draw.color, &style, viewport);
        }
        MeshPush::with(scene, &draw.model, draw.color, &draw.style, viewport)
    }

    /// [`MeshPush::new`] without a `Draw3d`. Only the camera and the lights
    /// of `scene` are read.
    pub fn with(scene: &Scene3d, model: &Mat4, color: u32, style: &DrawStyle, viewport: (u32, u32)) -> MeshPush {
        let model_view = mat_mul(&scene.view, model);
        let pixels = |p: f32| [viewport.0 as f32, viewport.1 as f32, p];
        let (mode, rows, w) = match style.primitive {
            Primitive::Lines { width } => (EXPAND_LINE, [[0.0; 3]; 3], pixels(width)),
            Primitive::Points { size } => (EXPAND_POINT, [[0.0; 3]; 3], pixels(size)),
            Primitive::Triangles if style.inflate != 0.0 => {
                // a direction in view space to clip space: the x, y and w rows of the projection
                let (normal, p) = (normal_matrix(&model_view), &scene.projection);
                let row = |r: usize| -> [f32; 3] { std::array::from_fn(|c| (0..3).map(|k| p[k * 4 + r] * normal[k][c]).sum::<f32>()) };
                (EXPAND_INFLATE, [row(0), row(1), row(3)], pixels(style.inflate))
            }
            Primitive::Triangles => {
                let (mode, light) = match style.shade {
                    Shade::Flat => (SHADE_FLAT, [0.0; 3]),
                    Shade::Lit => (SHADE_LIT, view_light(scene)),
                    Shade::Studio => (SHADE_STUDIO, view_light(scene)),
                    Shade::Matcap => (SHADE_MATCAP, [0.0; 3]),
                };
                (mode, normal_matrix(&model_view), light)
            }
        };
        let specular = (style.specular.clamp(0.0, 1.0) * 255.0).round() as u32;
        MeshPush {
            mvp: mat_mul(&scene.projection, &model_view),
            normal: std::array::from_fn(|i| [rows[i][0], rows[i][1], rows[i][2], w[i]]),
            color: rgba8(color),
            ambient: (rgba8(scene.ambient) & 0x00FF_FFFF) | (specular << 24),
            mode,
            depth_bias: style.depth_bias,
        }
    }
}

/// The unit direction of the scene's light in view space.
fn view_light(scene: &Scene3d) -> [f32; 3] {
    let l = unit_light(scene.light);
    if scene.light_in_view {
        return l;
    }
    let v = &scene.view;
    unit_light(std::array::from_fn(|r| v[r] * l[0] + v[4 + r] * l[1] + v[8 + r] * l[2]))
}

// ---- the vertex shader, in Rust -------------------------------------------------
//
// Keep the functions and constants below the same as in shaders/mesh3d.vert.

// Shade::Studio: how strong the key and the fill light are, and where the
// fill light is (a unit vector in view space, towards the light).
const STUDIO_KEY: f32 = 0.75;
const STUDIO_FILL: f32 = 0.25;
const FILL_X: f32 = -0.48;
const FILL_Y: f32 = -0.36;
const FILL_Z: f32 = 0.8;
// Shade::Matcap: the brightness at the bottom and at the top, at the rim,
// and the highlight (strength, and a unit vector towards it in view space).
const MATCAP_LOW: f32 = 0.45;
const MATCAP_HIGH: f32 = 1.0;
const MATCAP_RIM: f32 = 0.5;
const MATCAP_SHINE: f32 = 0.25;
const MATCAP_X: f32 = -0.36;
const MATCAP_Y: f32 = 0.48;
const MATCAP_Z: f32 = 0.8;

type Vec3 = [f32; 3];
type Vec4 = [f32; 4];

fn length2(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// What a vertex stage gives the rasterizer.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClipVertex {
    /// Clip space: y up, depth 0..1.
    pub position: Vec4,
    /// Texture coordinates (they mean something for triangles only).
    pub uv: [f32; 2],
    /// Straight alpha r g b a, 0..1.
    pub color: Vec4,
}

/// A color packed as r g b a bytes (r lowest) as four numbers 0..1.
fn unpack_color(c: u32) -> Vec4 {
    [(c & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, ((c >> 16) & 255) as f32 / 255.0, (c >> 24) as f32 / 255.0]
}

/// The three w of the push constant's rows: the light, or the target's
/// size and a number of pixels.
fn push_w(push: &MeshPush) -> Vec3 {
    [push.normal[0][3], push.normal[1][3], push.normal[2][3]]
}

/// The push constant's 3x3 matrix times `v`.
fn normal_rows(push: &MeshPush, v: Vec3) -> Vec3 {
    let row = |i: usize| [push.normal[i][0], push.normal[i][1], push.normal[i][2]];
    [dot(row(0), v), dot(row(1), v), dot(row(2), v)]
}

/// The lit color of a vertex with the color `albedo` and the mesh normal
/// `mesh_normal`. All in view space: the viewer looks along -z.
fn shade_vertex(push: &MeshPush, albedo: Vec3, mesh_normal: Vec3) -> Vec3 {
    let shade = push.mode & SHADE_MASK;
    if shade == SHADE_FLAT {
        return albedo;
    }
    let mut n = normal_rows(push, mesh_normal);
    let len = dot(n, n).sqrt().max(1e-12);
    n = [n[0] / len, n[1] / len, n[2] / len];
    if shade == SHADE_MATCAP {
        let top = n[1] * 0.5 + 0.5;
        let facing = n[2].max(0.0);
        let body = (MATCAP_LOW + (MATCAP_HIGH - MATCAP_LOW) * top) * (MATCAP_RIM + (1.0 - MATCAP_RIM) * facing);
        let mut s = dot(n, [MATCAP_X, MATCAP_Y, MATCAP_Z]).max(0.0);
        s *= s;
        s *= s;
        s *= s;
        let shine = MATCAP_SHINE * s;
        return [clamp01(albedo[0] * body + shine), clamp01(albedo[1] * body + shine), clamp01(albedo[2] * body + shine)];
    }
    let light = push_w(push);
    let key = (-dot(n, light)).max(0.0);
    if shade == SHADE_LIT {
        let k = AMBIENT + (1.0 - AMBIENT) * key;
        return [albedo[0] * k, albedo[1] * k, albedo[2] * k];
    }
    // SHADE_STUDIO
    let ambient = unpack_color(push.ambient);
    let fill = dot(n, [FILL_X, FILL_Y, FILL_Z]).max(0.0);
    // the direction half way between the light and the viewer (0, 0, 1)
    let mut half_way = [-light[0], -light[1], 1.0 - light[2]];
    let len = dot(half_way, half_way).sqrt().max(1e-12);
    half_way = [half_way[0] / len, half_way[1] / len, half_way[2] / len];
    let mut s = dot(n, half_way).max(0.0);
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    let shine = if key > 0.0 { ambient[3] * s } else { 0.0 };
    let lights = STUDIO_KEY * key + STUDIO_FILL * fill;
    [clamp01(albedo[0] * (ambient[0] + lights) + shine), clamp01(albedo[1] * (ambient[1] + lights) + shine), clamp01(albedo[2] * (ambient[2] + lights) + shine)]
}

/// A corner of the quad of a line segment. `here` is this end and `there`
/// the other end, in clip space; `side` is 1 or -1.
fn expand_line(push: &MeshPush, mut here: Vec4, mut there: Vec4, side: f32) -> Vec4 {
    let view = push_w(push);
    // The part of the line behind the near plane has no place on the
    // screen: cut the line there first.
    if here[2] < 0.0 && there[2] < 0.0 {
        return here; // all of it is behind: the rasterizer drops it
    }
    if here[2] < 0.0 {
        let t = here[2] / (here[2] - there[2]);
        here = std::array::from_fn(|i| here[i] + (there[i] - here[i]) * t);
    } else if there[2] < 0.0 {
        let t = there[2] / (there[2] - here[2]);
        there = std::array::from_fn(|i| there[i] + (here[i] - there[i]) * t);
    }
    // both ends in pixels
    let (half_x, half_y) = (view[0] * 0.5, view[1] * 0.5);
    let (w0, w1) = (here[3].max(1e-6), there[3].max(1e-6));
    let (mut dx, mut dy) = (there[0] / w1 * half_x - here[0] / w0 * half_x, there[1] / w1 * half_y - here[1] / w0 * half_y);
    let len = length2(dx, dy);
    if len > 1e-6 {
        (dx, dy) = (dx / len, dy / len);
    } else {
        (dx, dy) = (1.0, 0.0);
    }
    // half the width across the line
    let across = side * view[2] * 0.5;
    here[0] += -dy * across / half_x * here[3];
    here[1] += dx * across / half_y * here[3];
    here
}

/// A corner of the square of a dot. `corner` is 1 or -1 each way.
fn expand_point(push: &MeshPush, mut here: Vec4, corner: [f32; 2]) -> Vec4 {
    let view = push_w(push);
    here[0] += corner[0] * view[2] / view[0] * here[3];
    here[1] += corner[1] * view[2] / view[1] * here[3];
    here
}

/// Move a vertex along its normal as it shows on the screen.
fn inflate_vertex(push: &MeshPush, mut here: Vec4, mesh_normal: Vec3) -> Vec4 {
    let view = push_w(push);
    // the normal in clip space: x, y and w
    let d = normal_rows(push, mesh_normal);
    // where the vertex moves on the screen (in pixels) when it moves along the normal
    let (half_x, half_y) = (view[0] * 0.5, view[1] * 0.5);
    let (dx, dy) = ((d[0] * here[3] - here[0] * d[2]) * half_x, (d[1] * here[3] - here[1] * d[2]) * half_y);
    let len = length2(dx, dy);
    if len > 1e-12 && here[3] > 0.0 {
        here[0] += dx / len * view[2] / half_x * here[3];
        here[1] += dy / len * view[2] / half_y * here[3];
    }
    here
}

/// The vertex shader: where a vertex is in clip space, and its color.
pub fn vertex_stage(push: &MeshPush, v: &MeshVertex) -> ClipVertex {
    let own = v.color.map(|c| c as f32 / 255.0);
    let base = unpack_color(push.color);
    let base = [base[0] * own[0], base[1] * own[1], base[2] * own[2], base[3] * own[3]];
    let to_clip = |p: Vec3| -> Vec4 { std::array::from_fn(|r| push.mvp[r] * p[0] + push.mvp[4 + r] * p[1] + push.mvp[8 + r] * p[2] + push.mvp[12 + r]) };
    let mut position = to_clip(v.position);
    let mut rgb = [base[0], base[1], base[2]];
    let expand = push.mode & EXPAND_MASK;
    if expand == EXPAND_LINE {
        position = expand_line(push, position, to_clip(v.normal), v.uv[0]);
    } else if expand == EXPAND_POINT {
        position = expand_point(push, position, v.uv);
    } else if expand == EXPAND_INFLATE {
        position = inflate_vertex(push, position, v.normal);
    } else {
        rgb = shade_vertex(push, rgb, v.normal);
    }
    position[2] -= push.depth_bias * position[3];
    ClipVertex { position, uv: v.uv, color: [rgb[0], rgb[1], rgb[2], base[3]] }
}

// ---- the material pixel shader, in Rust -------------------------------------------
//
// A draw with a `Material3d` is lit per pixel. The vertex stage is the one
// above (shaders/mesh3d.vert compiled with MATERIAL); it also hands the
// mesh's position and normal to the pixel stage. The CPU renderer runs the
// functions below for every pixel; shaders/mesh3d.material.frag has the
// same functions and constants. Change them together.

// The bits of `MaterialUniforms::flags`.
pub const MAT_BASE_MAP: u32 = 1;
pub const MAT_MR_MAP: u32 = 2;
pub const MAT_NORMAL_MAP: u32 = 4;
pub const MAT_OCCLUSION_MAP: u32 = 8;
pub const MAT_EMISSIVE_MAP: u32 = 16;
pub const MAT_DOUBLE_SIDED: u32 = 32;
pub const MAT_ALPHA_MASK: u32 = 64;
pub const MAT_ALPHA_BLEND: u32 = 128;
// How light a surface that is not metal reflects straight back, and the
// smallest roughness (a smaller one makes a highlight thinner than a pixel).
const DIELECTRIC_F0: f32 = 0.04;
const MIN_ROUGHNESS: f32 = 0.045;
// Specular anti-aliasing: where the normal turns fast from pixel to pixel,
// the highlight gets wider, so it does not break into hard bright spots.
const AA_VARIANCE: f32 = 0.15;
const AA_THRESHOLD: f32 = 0.2;
// A soft light from above in the view, like the big soft box of a studio:
// it only shows in reflections, so metal has something to reflect.
const STUDIO_SKY: f32 = 0.6;
// Khronos PBR Neutral tone mapping: colors up to TONE_START stay as they
// are, brighter ones roll off towards white.
const TONE_START: f32 = 0.76;
const TONE_DESATURATION: f32 = 0.15;

/// What a material gives the pixel shader: the uniform buffer of
/// shaders/mesh3d.material.frag (std140), 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialUniforms {
    /// Linear r g b and alpha.
    pub base_color: [f32; 4],
    /// Linear r g b.
    pub emissive: [f32; 3],
    /// `AlphaMode3d::Mask`: pixels with less alpha are not drawn.
    pub alpha_cutoff: f32,
    pub metallic: f32,
    pub roughness: f32,
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    /// `MAT_*` bits: which maps there are, double sided, the alpha mode.
    pub flags: u32,
    pub pad: [u32; 3],
}

const _: () = assert!(size_of::<MaterialUniforms>() == 64);

impl MaterialUniforms {
    pub fn new(m: &Material3d) -> MaterialUniforms {
        let maps = m.maps();
        let mut flags = [MAT_BASE_MAP, MAT_MR_MAP, MAT_NORMAL_MAP, MAT_OCCLUSION_MAP, MAT_EMISSIVE_MAP].iter().zip(maps).filter(|(_, map)| map.is_some()).fold(0, |f, (bit, _)| f | bit);
        if m.double_sided {
            flags |= MAT_DOUBLE_SIDED;
        }
        let alpha_cutoff = match m.alpha {
            AlphaMode3d::Opaque => 0.0,
            AlphaMode3d::Mask(cutoff) => {
                flags |= MAT_ALPHA_MASK;
                cutoff
            }
            AlphaMode3d::Blend => {
                flags |= MAT_ALPHA_BLEND;
                0.0
            }
        };
        MaterialUniforms {
            base_color: m.base_color,
            emissive: m.emissive,
            alpha_cutoff,
            metallic: m.metallic.clamp(0.0, 1.0),
            roughness: m.roughness.clamp(0.0, 1.0),
            normal_scale: m.normal_scale,
            occlusion_strength: m.occlusion_strength.clamp(0.0, 1.0),
            flags,
            pad: [0; 3],
        }
    }
}

/// The lights of a draw with a material, from its [`MeshPush`]: made once
/// per draw call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialLights {
    /// Mesh normals to view space (the normal matrix).
    pub rows: [Vec3; 3],
    /// The unit direction of the key light in view space.
    pub light: Vec3,
    /// The scene's ambient color, linear.
    pub ambient: Vec3,
}

impl MaterialLights {
    pub fn new(push: &MeshPush) -> MaterialLights {
        let ambient = unpack_color(push.ambient);
        MaterialLights {
            rows: std::array::from_fn(|i| [push.normal[i][0], push.normal[i][1], push.normal[i][2]]),
            light: push_w(push),
            ambient: [srgb_to_linear(ambient[0]), srgb_to_linear(ambient[1]), srgb_to_linear(ambient[2])],
        }
    }
}

/// What the pixel shader of a material reads at one pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialPixel {
    /// The mesh's normal (model space), between the vertices.
    pub normal: Vec3,
    /// How the mesh's position (model space) and the texture coordinates
    /// change one pixel to the right and one pixel down.
    pub dp_dx: Vec3,
    pub dp_dy: Vec3,
    pub duv_dx: [f32; 2],
    pub duv_dy: [f32; 2],
    /// How the mesh's unit normal changes one pixel to the right and one
    /// pixel down (for specular anti-aliasing).
    pub dn_dx: Vec3,
    pub dn_dy: Vec3,
    /// The pixel is on the back of its triangle.
    pub back_facing: bool,
    /// The texels of the maps (straight alpha r g b a, 0..1) in the order
    /// of `Material3d::maps`. Only those whose `MAT_*` bit is set are read.
    pub texels: [Vec4; MATERIAL_MAPS],
}

fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize3(v: Vec3) -> Vec3 {
    let len = dot(v, v).sqrt().max(1e-12);
    [v[0] / len, v[1] / len, v[2] / len]
}

/// The unit normal `n` bent by the texel `t` of a normal map (tangent
/// space, 0..1, glTF: x along u, y up in the picture). The tangent frame is
/// a cotangent frame: x follows u, y goes against v (v grows down the
/// picture), from the changes `dp_*` of the position and `duv_*` of the
/// texture coordinates between pixels. It does not depend on which way the
/// screen's y axis points: when `dp_dy` and `duv_dy` change sign, `side`
/// does too. Where the texture coordinates do not span an area (a seam, a
/// triangle whose UVs lie on a line) the frame is not known, and `n` stays
/// as it is.
fn bend_normal(n: Vec3, dp_dx: Vec3, dp_dy: Vec3, duv_dx: [f32; 2], duv_dy: [f32; 2], t: Vec3, scale: f32) -> Vec3 {
    let uv_area = duv_dx[0] * duv_dy[1] - duv_dx[1] * duv_dy[0];
    let uv_size = duv_dx[0] * duv_dx[0] + duv_dx[1] * duv_dx[1] + (duv_dy[0] * duv_dy[0] + duv_dy[1] * duv_dy[1]);
    if uv_area.abs() <= 0.001 * uv_size || uv_size <= 0.0 {
        return n;
    }
    let c1 = cross3(n, dp_dx);
    let c2 = cross3(dp_dy, n);
    // its sign: whether the pixels run with or against the surface
    let det = dot(dp_dx, c2);
    let side = if det < 0.0 { -1.0 } else { 1.0 };
    let tangent: Vec3 = std::array::from_fn(|i| (c2[i] * duv_dx[0] + c1[i] * duv_dy[0]) * side);
    let bitangent: Vec3 = std::array::from_fn(|i| -(c2[i] * duv_dx[1] + c1[i] * duv_dy[1]) * side);
    let len = dot(tangent, tangent).max(dot(bitangent, bitangent));
    if len <= 1e-30 {
        return n;
    }
    let inv = 1.0 / len.sqrt();
    let (x, y, z) = ((t[0] * 2.0 - 1.0) * scale * inv, (t[1] * 2.0 - 1.0) * scale * inv, t[2] * 2.0 - 1.0);
    let bent: Vec3 = std::array::from_fn(|i| tangent[i] * x + bitangent[i] * y + n[i] * z);
    let bent_len = dot(bent, bent).sqrt();
    if bent_len <= 1e-6 {
        return n;
    }
    bent.map(|c| c / bent_len)
}

/// The roughness made wider where the normal changes fast between pixels
/// (`dn_dx` and `dn_dy`, the changes of the unit normal): specular
/// anti-aliasing after Kaplanyan and Tokuyoshi, as in Filament.
fn filter_roughness(roughness: f32, dn_dx: Vec3, dn_dy: Vec3) -> f32 {
    let variance = AA_VARIANCE * (dot(dn_dx, dn_dx) + dot(dn_dy, dn_dy));
    let a2 = roughness * roughness * roughness * roughness;
    let wider = (a2 + (2.0 * variance).min(AA_THRESHOLD)).clamp(0.0, 1.0);
    wider.sqrt().sqrt()
}

/// The light (linear) one light from the unit direction `l` (towards the
/// light) sends to the viewer: the glTF BRDF (Lambert diffuse, GGX
/// distribution, height-correlated Smith visibility, Schlick Fresnel), as
/// in the Khronos glTF Sample Viewer, times `dot(n, l)` and times pi (so a
/// light of strength 1 lights a white surface that faces it to 1).
/// `nv` = `dot(n, v)` > 0.
fn brdf(n: Vec3, l: Vec3, nv: f32, diffuse: Vec3, f0: Vec3, a2: f32) -> Vec3 {
    let nl = dot(n, l);
    if nl <= 0.0 {
        return [0.0; 3];
    }
    // the viewer looks along -z: v = (0, 0, 1)
    let h = normalize3([l[0], l[1], l[2] + 1.0]);
    let nh = dot(n, h).max(0.0);
    let vh = h[2].max(0.0);
    let k = 1.0 - vh;
    let k2 = k * k;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    let distribution = a2 / (d * d);
    let gv = nl * (nv * nv * (1.0 - a2) + a2).sqrt();
    let gl = nv * (nl * nl * (1.0 - a2) + a2).sqrt();
    let visibility = 0.5 / (gv + gl).max(1e-12);
    std::array::from_fn(|i| {
        let fresnel = f0[i] + (1.0 - f0[i]) * (k2 * k2 * k);
        ((1.0 - fresnel) * diffuse[i] + fresnel * (distribution * visibility)) * nl
    })
}

/// The light (linear, before the tone mapping) a surface with the unit
/// view space normal `n` sends to the viewer. `ambient` is the ambient
/// light after the occlusion; it lights the surface from all around (the
/// diffuse part, and the specular part with the split-sum approximation of
/// Karis). The specular part also reflects the soft light from above
/// (`STUDIO_SKY`, after the occlusion too).
fn light_material(n: Vec3, base: Vec3, metallic: f32, roughness: f32, ambient: Vec3, occlusion: f32, light: Vec3) -> Vec3 {
    let diffuse = base.map(|c| c * (1.0 - metallic));
    let f0 = base.map(|c| DIELECTRIC_F0 + (c - DIELECTRIC_F0) * metallic);
    let a = roughness * roughness;
    let a2 = a * a;
    let nv = n[2].clamp(0.0001, 1.0);
    let key = brdf(n, [-light[0], -light[1], -light[2]], nv, diffuse, f0, a2);
    let fill = brdf(n, [FILL_X, FILL_Y, FILL_Z], nv, diffuse, f0, a2);
    // the light from all around: how much of it the specular lobe reflects
    let r = [1.0 - roughness, -0.0275 * roughness + 0.0425, -0.572 * roughness + 1.04, 0.022 * roughness - 0.04];
    let a004 = (r[0] * r[0]).min((-9.28 * nv).exp2()) * r[0] + r[1];
    let ab = [-1.04 * a004 + r[2], 1.04 * a004 + r[3]];
    // the reflected direction r = reflect(-v, n) points up as far as
    // r.y = 2 n.y n.z; a rough surface sees the mean of the sky (0.5)
    let up = (n[1] * n[2] + 0.5).clamp(0.0, 1.0);
    let sky = STUDIO_SKY * occlusion * (up + (0.5 - up) * roughness);
    std::array::from_fn(|i| key[i] * STUDIO_KEY + fill[i] * STUDIO_FILL + (diffuse[i] * ambient[i] + (f0[i] * ab[0] + ab[1]) * (ambient[i] + sky)))
}

/// Linear light (any brightness) as linear light 0..1: the Khronos PBR
/// Neutral tone mapping. Base colors stay as they are; highlights roll off
/// to white instead of clipping.
pub(crate) fn tone_map(c: Vec3) -> Vec3 {
    let low = c[0].min(c[1].min(c[2]));
    let offset = if low < 0.08 { low - 6.25 * low * low } else { 0.04 };
    let x = c.map(|v| v - offset);
    let peak = x[0].max(x[1].max(x[2]));
    if peak < TONE_START {
        return x;
    }
    let d = 1.0 - TONE_START;
    let new_peak = 1.0 - d * d / (peak + d - TONE_START);
    let g = 1.0 - 1.0 / (TONE_DESATURATION * (peak - new_peak) + 1.0);
    x.map(|v| v * (new_peak / peak) + (new_peak - v * (new_peak / peak)) * g)
}

/// The sRGB curves the pixel shader of a material uses: the exact ones
/// ([`ExactCurves`]), or a faster way to get the same numbers (the CPU
/// renderer uses tables).
pub trait SrgbCurves {
    /// sRGB 0..1 to linear light (`srgb_to_linear`).
    fn decode(&self, c: f32) -> f32;
    /// Linear light 0..1 to sRGB (`linear_to_srgb`).
    fn encode(&self, c: f32) -> f32;
}

/// The exact sRGB curves, as the GPU shader computes them.
pub struct ExactCurves;

impl SrgbCurves for ExactCurves {
    fn decode(&self, c: f32) -> f32 {
        srgb_to_linear(c)
    }
    fn encode(&self, c: f32) -> f32 {
        linear_to_srgb(c)
    }
}

/// The pixel shader of a material: the color of one pixel (straight alpha
/// r g b a, sRGB, 0..1), or None when the pixel is not drawn
/// (`AlphaMode3d::Mask`).
pub fn shade_material(lights: &MaterialLights, m: &MaterialUniforms, p: &MaterialPixel) -> Option<Vec4> {
    shade_material_with(&ExactCurves, lights, m, p)
}

/// [`shade_material`] with other sRGB curves.
pub fn shade_material_with(curves: &impl SrgbCurves, lights: &MaterialLights, m: &MaterialUniforms, p: &MaterialPixel) -> Option<Vec4> {
    let has = |bit: u32| m.flags & bit != 0;
    let mut base = m.base_color;
    if has(MAT_BASE_MAP) {
        let t = p.texels[0];
        base = [base[0] * curves.decode(t[0]), base[1] * curves.decode(t[1]), base[2] * curves.decode(t[2]), base[3] * t[3]];
    }
    let alpha = if has(MAT_ALPHA_MASK) {
        if base[3] < m.alpha_cutoff {
            return None;
        }
        1.0
    } else if has(MAT_ALPHA_BLEND) {
        clamp01(base[3])
    } else {
        1.0
    };
    let (mut metallic, mut roughness) = (m.metallic, m.roughness);
    if has(MAT_MR_MAP) {
        roughness *= p.texels[1][1];
        metallic *= p.texels[1][2];
    }
    let normal_len = dot(p.normal, p.normal).sqrt().max(1e-12);
    let mut n = p.normal.map(|c| c / normal_len);
    if p.back_facing && has(MAT_DOUBLE_SIDED) {
        n = [-n[0], -n[1], -n[2]];
    }
    let (dn_dx, dn_dy) = (p.dn_dx.map(|c| c / normal_len), p.dn_dy.map(|c| c / normal_len));
    let roughness = filter_roughness(roughness.clamp(MIN_ROUGHNESS, 1.0), dn_dx, dn_dy);
    if has(MAT_NORMAL_MAP) {
        let t = p.texels[2];
        n = bend_normal(n, p.dp_dx, p.dp_dy, p.duv_dx, p.duv_dy, [t[0], t[1], t[2]], m.normal_scale);
    }
    let r = &lights.rows;
    let n = normalize3([dot(r[0], n), dot(r[1], n), dot(r[2], n)]);
    let occlusion = if has(MAT_OCCLUSION_MAP) { 1.0 + (p.texels[3][0] - 1.0) * m.occlusion_strength } else { 1.0 };
    let ambient = lights.ambient.map(|c| c * occlusion);
    let rgb = light_material(n, [base[0], base[1], base[2]], metallic.clamp(0.0, 1.0), roughness, ambient, occlusion, lights.light);
    let mut emissive = m.emissive;
    if has(MAT_EMISSIVE_MAP) {
        let t = p.texels[4];
        emissive = [emissive[0] * curves.decode(t[0]), emissive[1] * curves.decode(t[1]), emissive[2] * curves.decode(t[2])];
    }
    let rgb = tone_map(std::array::from_fn(|i| (rgb[i] + emissive[i]).max(0.0))).map(|c| curves.encode(clamp01(c)));
    Some([rgb[0], rgb[1], rgb[2], alpha])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soft3d::{IDENTITY4, look_at, perspective};
    use std::sync::Arc;

    fn mesh() -> Mesh {
        Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            colors: vec![0x8011_2233, 0xFFFF_FFFF],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        }
    }

    #[test]
    fn lines_and_points_become_quads() {
        let m = mesh();
        let collect = |kind| {
            let mut v = Vec::new();
            expand_vertices(&m, kind, |x| v.push(x));
            (v, expand_indices(&m, kind).into_owned())
        };
        // triangles: as they are; colors are r g b a bytes, white when missing
        let (v, i) = collect(PrimitiveKind::Triangles);
        assert_eq!((v.len(), i), (3, vec![0, 1, 2]));
        assert_eq!((v[0].color, v[2].color), ([0x11, 0x22, 0x33, 0x80], [255; 4]));
        // lines: pairs of indices, the odd last index is dropped
        let (v, i) = collect(PrimitiveKind::Lines);
        assert_eq!((v.len(), i.len()), (4, PrimitiveKind::Lines.index_count(3)));
        assert_eq!(i, vec![0, 1, 2, 0, 2, 3]);
        assert_eq!((v[0].position, v[0].normal, v[0].uv[0]), ([0.0; 3], [1.0, 0.0, 0.0], 1.0));
        assert_eq!((v[3].position, v[3].normal, v[3].uv[0]), ([1.0, 0.0, 0.0], [0.0; 3], -1.0));
        // each end keeps its own color
        assert_eq!((v[1].color, v[2].color), ([0x11, 0x22, 0x33, 0x80], [255; 4]));
        // points: four corners per index
        let (v, i) = collect(PrimitiveKind::Points);
        assert_eq!((v.len(), i.len()), (12, PrimitiveKind::Points.index_count(3)));
        assert_eq!(&i[6..12], &[4, 5, 6, 4, 6, 7]);
        assert_eq!((v[4].position, v[4].uv, v[6].uv), ([1.0, 0.0, 0.0], [-1.0, -1.0], [1.0, 1.0]));
    }

    #[test]
    fn the_push_constants_hold_what_the_mode_needs() {
        let view = look_at([0.0, 0.0, 5.0], [0.0; 3], [0.0, 1.0, 0.0]);
        let mut scene = Scene3d::new(0, view, perspective(0.8, 1.0, 0.1, 50.0));
        scene.light = [0.0, 0.0, -2.0];
        scene.ambient = 0x0010_2030;
        let m = Arc::new(mesh());
        let push = |scene: &Scene3d, style: DrawStyle| MeshPush::with(scene, &IDENTITY4, 0x80FF_8040, &style, (640, 480));
        let lit = push(&scene, DrawStyle::default());
        assert_eq!((lit.mode, lit.color, lit.ambient), (SHADE_LIT, 0x8040_80FF, 0x0030_2010));
        assert_eq!(push_w(&lit), [0.0, 0.0, -1.0], "the light in view space, unit length");
        // a light given in the view does not turn with the camera
        scene.view = look_at([5.0, 0.0, 0.0], [0.0; 3], [0.0, 1.0, 0.0]);
        let turned = push_w(&push(&scene, DrawStyle::default()));
        assert!((turned[0] - 1.0).abs() < 1e-6 && turned[2].abs() < 1e-6, "{turned:?}");
        scene.light_in_view = true;
        assert_eq!(push_w(&push(&scene, DrawStyle::default())), [0.0, 0.0, -1.0]);
        // no light for flat and matcap
        assert_eq!(push_w(&push(&scene, DrawStyle::flat())), [0.0; 3]);
        let studio = push(&scene, DrawStyle { shade: Shade::Studio, specular: 0.5, ..DrawStyle::default() });
        assert_eq!((studio.mode, studio.ambient >> 24), (SHADE_STUDIO, 128));
        // lines, points and inflate carry the target's size and their pixels, and are flat
        let lines = push(&scene, DrawStyle { shade: Shade::Lit, ..DrawStyle::lines(3.0) });
        assert_eq!((lines.mode, push_w(&lines)), (EXPAND_LINE, [640.0, 480.0, 3.0]));
        let points = push(&scene, DrawStyle::points(5.0));
        assert_eq!((points.mode, push_w(&points)), (EXPAND_POINT, [640.0, 480.0, 5.0]));
        let outline = push(&scene, DrawStyle { inflate: 2.0, depth_bias: 0.25, ..DrawStyle::default() });
        assert_eq!((outline.mode, push_w(&outline), outline.depth_bias), (EXPAND_INFLATE, [640.0, 480.0, 2.0], 0.25));
        // the states: lines are never culled; every state has its own index
        assert_eq!(DrawStyle { cull: Cull::Front, ..DrawStyle::lines(1.0) }.state().cull, Cull::None);
        assert_eq!(DrawStyle::default().state(), MeshState { cull: Cull::Back, depth_test: true, depth_write: true });
        for (i, state) in MeshState::all().into_iter().enumerate() {
            assert_eq!(state.index(), i);
        }
        let draw = Draw3d { mesh: m, model: IDENTITY4, color: 0, style: DrawStyle::lines(1.0), texture: None, material: None };
        assert_eq!(draw.index_count(), 6);
    }
}
