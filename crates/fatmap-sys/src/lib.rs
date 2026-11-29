//! Raw FFI to fatmap's core + 2D canvas API (vendored at third_party/fatmap).
//!
//! Hand-written for milestone 1 and limited to what rf-render uses. Once
//! fatmap's Vulkan-style API exists, these declarations will be generated
//! from its spec like the rest of the project's bindings.
#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void};

pub type fm_color = u32;

pub const FM_FORMAT_ARGB32: c_int = 0;
pub const FM_FORMAT_A8: c_int = 1;

pub const FM_FILL_NONZERO: c_int = 0;
pub const FM_FILL_EVENODD: c_int = 1;

pub const FM_AA_NONE: c_int = 0;
pub const FM_AA_ANALYTIC: c_int = 1;

pub const FM_EXTEND_PAD: c_int = 0;
pub const FM_EXTEND_REPEAT: c_int = 1;
pub const FM_EXTEND_REFLECT: c_int = 2;

pub const FM_FORMAT_D32F: c_int = 2;

pub const FM3D_CULL_NONE: c_int = 0;
pub const FM3D_CULL_BACK: c_int = 1;
pub const FM3D_CULL_FRONT: c_int = 2;
pub const FM3D_FRONT_CCW: c_int = 0;
pub const FM3D_LESS: c_int = 1;
pub const FM3D_LEQUAL: c_int = 3;
pub const FM3D_ALWAYS: c_int = 7;
pub const FM3D_DEPTH_ZERO_ONE: c_int = 1;

/// `fm2d_repetition`: the pattern is shown once.
pub const FM2D_NO_REPEAT: c_int = 3;
pub const FM_OP_SRC_OVER: c_int = 0;
pub const FM_OP_SRC_IN: c_int = 1;
pub const FM_OP_SRC_OUT: c_int = 2;
pub const FM_OP_LIGHTER: c_int = 8;
pub const FM_OP_COPY: c_int = 9;
pub const FM_OP_XOR: c_int = 10;
pub const FM_OP_MULTIPLY: c_int = 12;
pub const FM_OP_SCREEN: c_int = 13;
pub const FM_OP_OVERLAY: c_int = 14;
pub const FM_OP_DARKEN: c_int = 15;
pub const FM_OP_LIGHTEN: c_int = 16;
pub const FM_OP_COLOR_DODGE: c_int = 17;
pub const FM_OP_COLOR_BURN: c_int = 18;
pub const FM_OP_HARD_LIGHT: c_int = 19;
pub const FM_OP_SOFT_LIGHT: c_int = 20;
pub const FM_OP_DIFFERENCE: c_int = 21;
pub const FM_OP_EXCLUSION: c_int = 22;
pub const FM_OP_HUE: c_int = 23;
pub const FM_OP_SATURATION: c_int = 24;
pub const FM_OP_COLOR: c_int = 25;
pub const FM_OP_LUMINOSITY: c_int = 26;

#[repr(C)]
#[derive(Debug)]
pub struct fm_surface {
    pub data: *mut c_void,
    pub width: c_int,
    pub height: c_int,
    pub stride: c_int,
    pub format: c_int,
    pub owns_data: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct fm_affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

/// fatmap's fixed-function vertex (fm3d.h).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct fm3d_vertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub nx: f32,
    pub ny: f32,
    pub nz: f32,
    pub u: f32,
    pub v: f32,
    /// straight alpha 0xAARRGGBB
    pub color: fm_color,
}

#[repr(C)]
pub struct fm3d_ctx {
    _private: [u8; 0],
}

/// A texture of fm3d: a copy of an image, shared by reference count.
#[repr(C)]
pub struct fm3d_texture {
    _private: [u8; 0],
}

pub const FM3D_FILTER_NEAREST: c_int = 0;
pub const FM3D_FILTER_BILINEAR: c_int = 1;
pub const FM_WRAP_REPEAT: c_int = 0;
pub const FM_WRAP_CLAMP: c_int = 1;
pub const FM_WRAP_MIRROR: c_int = 2;

/// How a texture is read (fm3d.h).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct fm3d_sampler {
    pub filter: c_int,
    pub wrap_u: c_int,
    pub wrap_v: c_int,
    pub lod_bias: f32,
    pub wrap_w: c_int,
    pub max_aniso: f32,
}

/// What a vertex shader gets (fm3d.h): `count` vertices of `stride` bytes.
/// It writes the clip space position of vertex i to `pos[i * out_stride..]`
/// (4 floats) and its varyings to `varyings[i * out_stride..]`.
#[repr(C)]
pub struct fm3d_vs_io {
    pub vertices: *const c_void,
    pub stride: c_int,
    pub count: c_int,
    pub uniforms: *const c_void,
    pub pos: *mut f32,
    pub varyings: *mut f32,
    /// Floats from one vertex's output to the next.
    pub out_stride: c_int,
    pub user: *mut c_void,
    pub textures: *const c_void,
    pub samplers: *const c_void,
    pub uniform_size: usize,
    pub blocks: *const c_void,
    pub block_sizes: *const usize,
    pub first_vertex: c_int,
    pub instance: c_int,
}

pub type fm3d_vertex_shader = Option<unsafe extern "C" fn(io: *const fm3d_vs_io)>;

/// Pixels in a fragment batch: two rows of 32.
pub const FM3D_BATCH_PIXELS: usize = 64;
/// Texture units of the programmable stages.
pub const FM3D_MAX_TEXTURE_UNITS: usize = 8;

/// What a fragment shader gets (fm3d.h): one batch of two rows of 32
/// pixels. Pixel i = row * 32 + col is at (x + col, y + row). Covered
/// pixels have `mask[i] = 255`. The shader writes straight alpha r g b a
/// (0..1) to `out[0..4][i]`, or sets `mask[i] = 0` to drop the pixel.
#[repr(C)]
pub struct fm3d_fs_io {
    pub x: c_int,
    pub y: c_int,
    pub cols: c_int,
    /// `nvaryings` arrays of 64.
    pub varyings: *const *const f32,
    pub z: *const f32,
    pub mask: *mut u8,
    pub out: [*mut f32; 4],
    pub uniforms: *const c_void,
    pub texture: *const fm3d_texture,
    pub sampler: *const fm3d_sampler,
    pub user: *mut c_void,
    /// `FM3D_MAX_TEXTURE_UNITS` textures (entries may be null).
    pub textures: *const *const fm3d_texture,
    /// `FM3D_MAX_TEXTURE_UNITS` samplers.
    pub samplers: *const fm3d_sampler,
    pub uniform_size: usize,
    pub blocks: *const *const c_void,
    pub block_sizes: *const usize,
    /// The batch's triangle is a back face.
    pub back_facing: c_int,
    pub depth_out: *mut f32,
    pub planes: *const f32,
    pub dx: *const f32,
    pub dy: *const f32,
    pub w: *const f32,
    pub color: *mut u32,
}

/// A fragment shader: one batch of pixels.
pub type fm3d_fragment_shader = Option<unsafe extern "C" fn(io: *const fm3d_fs_io)>;

/// Programmable stages (fm3d.h). `None` is the fixed function stage. The
/// fixed fragment stage reads the varyings 0..5 as u, v, r, g, b, a
/// (straight alpha, 0..1).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct fm3d_program {
    pub vs: fm3d_vertex_shader,
    pub fs: fm3d_fragment_shader,
    pub nvaryings: c_int,
    pub discards: c_int,
    pub user: *mut c_void,
    pub point_size_var: c_int,
    pub point_coord_var: c_int,
    pub writes_depth: c_int,
    pub interpolates: c_int,
    pub packs_color: c_int,
}

impl Default for fm3d_program {
    fn default() -> Self {
        fm3d_program {
            vs: None,
            fs: None,
            nvaryings: 0,
            discards: 0,
            user: std::ptr::null_mut(),
            point_size_var: 0,
            point_coord_var: 0,
            writes_depth: 0,
            interpolates: 0,
            packs_color: 0,
        }
    }
}

#[repr(C)]
pub struct fm2d_ctx {
    _private: [u8; 0],
}
#[repr(C)]
pub struct fm2d_path {
    _private: [u8; 0],
}
#[repr(C)]
pub struct fm2d_paint {
    _private: [u8; 0],
}

/// fatmap's executor: a struct with a function pointer, so only used opaquely here.
#[repr(C)]
pub struct fm_executor {
    _private: [u8; 0],
}

unsafe extern "C" {
    pub fn fm_version_string() -> *const c_char;
    pub fn fm_init();
    pub fn fm_simd_current() -> c_int;
    pub fn fm_simd_best() -> c_int;
    pub fn fm_cpu_count() -> c_int;
    pub fn fm_threads_supported() -> c_int;
    pub fn fm_simd_name(level: c_int) -> *const c_char;

    pub fn fm_surface_create(width: c_int, height: c_int, format: c_int) -> *mut fm_surface;
    pub fn fm_surface_wrap(data: *mut c_void, width: c_int, height: c_int, stride: c_int, format: c_int)
    -> *mut fm_surface;
    pub fn fm_surface_destroy(s: *mut fm_surface);
    pub fn fm_surface_clear(s: *mut fm_surface, c: fm_color);
    pub fn fm_surface_get_pixel(s: *const fm_surface, x: c_int, y: c_int) -> fm_color;
    pub fn fm_surface_write_png(s: *const fm_surface, path: *const c_char) -> c_int;

    pub fn fm_executor_create(threads: c_int) -> *mut fm_executor;
    pub fn fm_executor_destroy(ex: *mut fm_executor);

    pub fn fm3d_create() -> *mut fm3d_ctx;
    pub fn fm3d_destroy(ctx: *mut fm3d_ctx);
    pub fn fm3d_set_target(ctx: *mut fm3d_ctx, color: *mut fm_surface, depth: *mut fm_surface);
    /// Column-major 4x4 matrices (glm layout).
    pub fn fm3d_set_model(ctx: *mut fm3d_ctx, m: *const [f32; 16]);
    pub fn fm3d_set_view(ctx: *mut fm3d_ctx, m: *const [f32; 16]);
    pub fn fm3d_set_projection(ctx: *mut fm3d_ctx, m: *const [f32; 16]);
    pub fn fm3d_set_clip_depth(ctx: *mut fm3d_ctx, mode: c_int);
    pub fn fm3d_set_cull(ctx: *mut fm3d_ctx, cull: c_int, front: c_int);
    pub fn fm3d_set_depth_test(ctx: *mut fm3d_ctx, func: c_int, write: c_int);
    pub fn fm3d_clear_color(ctx: *mut fm3d_ctx, c: fm_color);
    pub fn fm3d_clear_depth(ctx: *mut fm3d_ctx, depth: f32);
    /// 1 (off), 4 or 8 samples per pixel.
    pub fn fm3d_set_msaa(ctx: *mut fm3d_ctx, samples: c_int);
    /// Finish drawing; resolves MSAA samples into the color target.
    pub fn fm3d_flush(ctx: *mut fm3d_ctx);
    pub fn fm3d_draw_indexed(ctx: *mut fm3d_ctx, v: *const fm3d_vertex, vertex_count: c_int, indices: *const u32, index_count: c_int);
    /// Copies the ARGB32 image (premultiplied alpha). `mipmaps` != 0 also
    /// makes the smaller levels.
    pub fn fm3d_texture_create(image: *const fm_surface, mipmaps: c_int) -> *mut fm3d_texture;
    pub fn fm3d_texture_release(t: *mut fm3d_texture);
    /// The texture of the fixed fragment stage: its color is the texel
    /// times the vertex color. `NULL`: none.
    pub fn fm3d_set_texture(ctx: *mut fm3d_ctx, tex: *mut fm3d_texture, sampler: *const fm3d_sampler);
    /// `NULL`: the fixed function pipeline. The program is copied.
    pub fn fm3d_set_program(ctx: *mut fm3d_ctx, program: *const fm3d_program);
    /// A texture of the programmable stages: unit 0 is `fm3d_set_texture`'s,
    /// 1 .. 7 are extra. The texture is retained. `NULL`: none.
    pub fn fm3d_set_texture_unit(ctx: *mut fm3d_ctx, unit: c_int, tex: *mut fm3d_texture, sampler: *const fm3d_sampler);
    /// The uniform block both stages get (`io.uniforms`). It is copied.
    pub fn fm3d_set_uniforms(ctx: *mut fm3d_ctx, data: *const c_void, bytes: usize);
    /// Read `n` texels at (u, v) (0..1 spans the texture) with the
    /// sampler's filter and wraps. Straight alpha r g b a out.
    pub fn fm3d_sample(t: *const fm3d_texture, s: *const fm3d_sampler, u: *const f32, v: *const f32, n: c_int, r: *mut f32, g: *mut f32, b: *mut f32, a: *mut f32);
    /// Draw vertices of any layout through the program's vertex shader.
    pub fn fm3d_draw_vertices(ctx: *mut fm3d_ctx, vertices: *const c_void, stride: c_int, vertex_count: c_int, indices: *const u32, index_count: c_int);

    pub fn fm2d_create(target: *mut fm_surface) -> *mut fm2d_ctx;
    pub fn fm2d_destroy(ctx: *mut fm2d_ctx);
    pub fn fm2d_set_target(ctx: *mut fm2d_ctx, target: *mut fm_surface);
    /// Draws write only the pixels of this rectangle. The pixels inside
    /// are the same, bit for bit, as without a scissor.
    pub fn fm2d_set_scissor(ctx: *mut fm2d_ctx, x: c_int, y: c_int, w: c_int, h: c_int);
    pub fn fm2d_clear_scissor(ctx: *mut fm2d_ctx);
    /// The most bytes of unused clip masks the canvas keeps for the next frames.
    pub fn fm2d_set_cache_limit(ctx: *mut fm2d_ctx, bytes: usize);
    /// Give the memory the canvas keeps for the next frames back to the heap.
    pub fn fm2d_trim(ctx: *mut fm2d_ctx);
    pub fn fm2d_set_antialias(ctx: *mut fm2d_ctx, aa: c_int);
    pub fn fm2d_set_deferred(ctx: *mut fm2d_ctx, on: c_int);
    pub fn fm2d_set_executor(ctx: *mut fm2d_ctx, ex: *mut fm_executor);
    pub fn fm2d_flush(ctx: *mut fm2d_ctx);
    pub fn fm2d_clear(ctx: *mut fm2d_ctx, c: fm_color);

    pub fn fm2d_save(ctx: *mut fm2d_ctx);
    pub fn fm2d_restore(ctx: *mut fm2d_ctx);
    pub fn fm2d_reset(ctx: *mut fm2d_ctx);
    pub fn fm2d_translate(ctx: *mut fm2d_ctx, x: f32, y: f32);
    pub fn fm2d_scale(ctx: *mut fm2d_ctx, x: f32, y: f32);
    pub fn fm2d_transform(ctx: *mut fm2d_ctx, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32);
    pub fn fm2d_set_transform(ctx: *mut fm2d_ctx, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32);
    pub fn fm2d_reset_transform(ctx: *mut fm2d_ctx);
    pub fn fm2d_set_global_alpha(ctx: *mut fm2d_ctx, alpha: f32);
    pub fn fm2d_set_composite_op(ctx: *mut fm2d_ctx, op: c_int);

    pub fn fm2d_set_fill_color(ctx: *mut fm2d_ctx, c: fm_color);
    pub fn fm2d_set_stroke_color(ctx: *mut fm2d_ctx, c: fm_color);
    pub fn fm2d_set_fill_paint(ctx: *mut fm2d_ctx, paint: *mut fm2d_paint);
    pub fn fm2d_set_line_width(ctx: *mut fm2d_ctx, w: f32);

    pub fn fm2d_set_line_cap(ctx: *mut fm2d_ctx, cap: c_int);
    pub fn fm2d_set_line_join(ctx: *mut fm2d_ctx, join: c_int);
    pub fn fm2d_set_miter_limit(ctx: *mut fm2d_ctx, limit: f32);
    pub fn fm2d_set_line_dash(ctx: *mut fm2d_ctx, segments: *const f32, count: c_int);
    pub fn fm2d_set_line_dash_offset(ctx: *mut fm2d_ctx, offset: f32);
    pub fn fm2d_set_stroke_paint(ctx: *mut fm2d_ctx, paint: *mut fm2d_paint);
    pub fn fm2d_paint_conic(start_angle: f32, cx: f32, cy: f32) -> *mut fm2d_paint;
    pub fn fm2d_paint_radial(x0: f32, y0: f32, r0: f32, x1: f32, y1: f32, r1: f32) -> *mut fm2d_paint;
    pub fn fm2d_paint_set_extend(p: *mut fm2d_paint, e: c_int);
    pub fn fm2d_paint_set_transform(p: *mut fm2d_paint, m: *const fm_affine);
    pub fn fm2d_paint_linear(x0: f32, y0: f32, x1: f32, y1: f32) -> *mut fm2d_paint;
    /// A paint that shows `image` (fatmap copies the pixels). `repetition`: `FM2D_NO_REPEAT`.
    pub fn fm2d_paint_pattern(image: *const fm_surface, repetition: c_int) -> *mut fm2d_paint;
    pub fn fm2d_paint_add_stop(p: *mut fm2d_paint, offset: f32, c: fm_color);
    pub fn fm2d_paint_release(p: *mut fm2d_paint);

    pub fn fm2d_begin_path(ctx: *mut fm2d_ctx);
    pub fn fm2d_round_rect(ctx: *mut fm2d_ctx, x: f32, y: f32, w: f32, h: f32, radii: *const f32, count: c_int);
    pub fn fm2d_rect(ctx: *mut fm2d_ctx, x: f32, y: f32, w: f32, h: f32);
    pub fn fm2d_fill(ctx: *mut fm2d_ctx, rule: c_int);
    pub fn fm2d_stroke(ctx: *mut fm2d_ctx);
    pub fn fm2d_clip(ctx: *mut fm2d_ctx, rule: c_int);
    pub fn fm2d_fill_rect(ctx: *mut fm2d_ctx, x: f32, y: f32, w: f32, h: f32);
    pub fn fm2d_fill_path(ctx: *mut fm2d_ctx, path: *const fm2d_path, rule: c_int);
    pub fn fm2d_stroke_path(ctx: *mut fm2d_ctx, path: *const fm2d_path);
    pub fn fm2d_clip_path(ctx: *mut fm2d_ctx, path: *const fm2d_path, rule: c_int);
    pub fn fm2d_draw_image(ctx: *mut fm2d_ctx, img: *const fm_surface, dx: f32, dy: f32);
    pub fn fm2d_draw_image_scaled(ctx: *mut fm2d_ctx, img: *const fm_surface, dx: f32, dy: f32, dw: f32, dh: f32);
    /// 0: images and patterns are read with the nearest pixel; else filtered (the default).
    pub fn fm2d_set_image_smoothing(ctx: *mut fm2d_ctx, enabled: c_int);

    pub fn fm2d_path_create() -> *mut fm2d_path;
    pub fn fm2d_path_destroy(p: *mut fm2d_path);
    pub fn fm2d_path_add_path(p: *mut fm2d_path, other: *const fm2d_path, m: *const fm_affine);
    pub fn fm2d_path_close(p: *mut fm2d_path);
    pub fn fm2d_path_move_to(p: *mut fm2d_path, x: f32, y: f32);
    pub fn fm2d_path_line_to(p: *mut fm2d_path, x: f32, y: f32);
    pub fn fm2d_path_quad_to(p: *mut fm2d_path, cx: f32, cy: f32, x: f32, y: f32);
    pub fn fm2d_path_bezier_to(p: *mut fm2d_path, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32);
    pub fn fm2d_path_rect(p: *mut fm2d_path, x: f32, y: f32, w: f32, h: f32);
    pub fn fm2d_path_round_rect(p: *mut fm2d_path, x: f32, y: f32, w: f32, h: f32, radii: *const f32, count: c_int);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn draws_a_rect() {
        unsafe {
            fm_init();
            let v = CStr::from_ptr(fm_version_string()).to_str().unwrap();
            assert!(!v.is_empty());
            let s = fm_surface_create(64, 64, FM_FORMAT_ARGB32);
            assert!(!s.is_null());
            let ctx = fm2d_create(s);
            fm2d_clear(ctx, 0xFF00_0000);
            fm2d_set_fill_color(ctx, 0xFFFF_0000);
            fm2d_fill_rect(ctx, 8.0, 8.0, 16.0, 16.0);
            assert_eq!(fm_surface_get_pixel(s, 10, 10), 0xFFFF_0000);
            assert_eq!(fm_surface_get_pixel(s, 40, 40), 0xFF00_0000);
            fm2d_destroy(ctx);
            fm_surface_destroy(s);
        }
    }
}
