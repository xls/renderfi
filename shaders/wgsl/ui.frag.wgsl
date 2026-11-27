// The UI fragment shader for WebGPU (rf-webgpu): rectangles from analytic
// coverage (no geometry for corners or borders), sprites from the atlas, all
// cut by the clip. The output is premultiplied alpha.
//
// This is shaders/ui.frag, translated by hand. Keep the two in sync: a
// change in one must be made in the other. `cargo test -p rf-d3d12`
// (tests/shader_sync.rs) checks that both files have the same functions
// and constants.
//
// Variants: WGSL has no preprocessor, so rf-webgpu cuts the source itself
// (`rf_webgpu::shaders::variant`). The lines between `// #ifdef TRANSFORMS`
// and `// #endif` are only in the shader for batches with an instance
// inside a transform. The transform code is never run for other instances,
// but its mere presence makes every pixel slower.
//
// What differs from the GLSL, and why:
//   - `v_*` inputs             the struct `Varyings`; `main` copies it into
//                              private globals of the same names, so the
//                              functions read alike
//   - texelFetch               textureLoad
//   - textureLod, textureGrad  textureSampleLevel and textureSampleGrad with
//                              a linear sampler (binding 1 of group 2). In
//                              Vulkan the sampler comes with the texture.
//   - gl_FragCoord             the builtin `position` (the pixel center)
//   - `step` (a variable)      is `row_step` (step is a WGSL function)
//   - `box` (a variable)       is `whole` or `shadow_box`
//   - `a ? b : c`              select(c, b, a)
//   - lcd_text, out_blend      not here: LCD text needs dual-source
//                              blending, which is an optional feature of
//                              WebGPU, and a browser does not tell the
//                              layout of the screen's stripes. rf-webgpu
//                              never asks the builder for LCD text.

@group(1) @binding(0) var u_mask: texture_2d<f32>;  // R8: coverage
@group(2) @binding(0) var u_color: texture_2d<f32>; // BGRA8: premultiplied color
@group(2) @binding(1) var u_sampler: sampler;       // linear: render targets

struct Varyings {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) rect: vec4f,
    @location(1) @interpolate(flat) shape: vec2f, // corner radius, border width
    @location(2) @interpolate(flat) color0: vec4f,
    @location(3) @interpolate(flat) color1: vec4f,
    @location(4) @interpolate(flat) border: vec4f,
    @location(5) @interpolate(flat) clip_bounds: vec4f,
    @location(6) @interpolate(flat) clip_round: vec4f,
    @location(7) @interpolate(flat) clip_radius: f32,
    @location(8) @interpolate(flat) kind: u32,
    @location(9) @interpolate(flat) texel: vec2i,
}

var<private> v_rect: vec4f;
var<private> v_shape: vec2f;
var<private> v_color0: vec4f;
var<private> v_color1: vec4f;
var<private> v_border: vec4f;
var<private> v_clip_bounds: vec4f;
var<private> v_clip_round: vec4f;
var<private> v_clip_radius: f32;
var<private> v_kind: u32;
var<private> v_texel: vec2i;

// #ifdef TRANSFORMS
// The clip table (see ui.vert.wgsl). Only read for instances with a transform.
struct Clip {
    bounds: vec4f,
    round: vec4f,
    local: vec4f,
    transform: vec4f,
    rest: vec4f,
    round_space: vec4f,
    round_rest: vec4f,
}

@group(0) @binding(0) var<storage, read> clips: array<Clip>;
// #endif

const KIND_RECT: u32 = 0u;
const KIND_MASK: u32 = 1u;
const KIND_COLOR: u32 = 2u;
const KIND_SHADOW: u32 = 3u;
const KIND_TARGET: u32 = 4u; // a render target: u_color is its texture
const KIND_LCD: u32 = 5u;    // LCD text: u_color holds a coverage per channel
const KIND_LOCAL: u32 = 0x100u;       // the instance is in local pixels
const KIND_TRANSFORMED: u32 = 0x200u; // the group has a transform
const CLIP_SHIFT: u32 = 16u;          // with a transform, the clip index sits above the kind
const KIND_JOIN_SHIFT: u32 = 10u;     // four bits from here: a tile shares its left, top, right, bottom edge

// Text coverage with its contrast exponent (see rf-render/src/glyph.rs).
// `gamma` is 0 for none: path masks, and text whose color needs none.
fn text_coverage(coverage: f32, gamma: f32) -> f32 {
    if (gamma > 0.0) {
        return pow(coverage, gamma);
    }
    return coverage;
}

// Part of the pixel at center `p` that is inside the rectangle `r`. Exact.
fn box_coverage(p: vec2f, r: vec4f) -> f32 {
    let c = clamp(min(p + 0.5, r.zw) - max(p - 0.5, r.xy), vec2f(0.0), vec2f(1.0));
    return c.x * c.y;
}

// Part of a pixel that is inside a half plane. `n` is the unit normal of the
// edge (both parts >= 0) and `inside` the distance from the pixel center to
// the edge, positive inside. Exact: the area is a triangle near the ends
// and a trapezoid in between.
fn half_plane_coverage(n: vec2f, inside: f32) -> f32 {
    let a = max(n.x, n.y);
    let b = min(n.x, n.y);
    let d = abs(inside);
    if (d <= 0.5 * (a - b)) {
        return 0.5 + inside / a;
    }
    let t = max(0.5 * (a + b) - d, 0.0);
    let corner = t * t / (2.0 * a * max(b, 1e-6));
    return select(corner, 1.0 - corner, inside > 0.0);
}

// The same for a rounded rectangle. Exact on straight edges. In a corner the
// arc is treated as a straight edge through the pixel, which is very close.
fn round_coverage(p: vec2f, r: vec4f, radius: f32) -> f32 {
    let whole = box_coverage(p, r);
    // position relative to the center of the nearest corner circle
    let q = abs(p - (r.xy + r.zw) * 0.5) - (r.zw - r.xy) * 0.5 + radius;
    if (radius <= 0.0 || q.x <= 0.0 || q.y <= 0.0) {
        return whole;
    }
    let dist = length(q);
    return min(whole, half_plane_coverage(q / dist, radius - dist));
}

// Blurred rounded box (CSS box-shadow), the same formula as rf-render/src/shadow.rs.
fn erf1(x: f32) -> f32 {
    let s = sign(x);
    let a = abs(x);
    var t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    t *= t;
    return s - s / (t * t);
}
fn gaussian(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}
fn shadow_row(x: f32, y: f32, sigma: f32, corner: f32, half_size: vec2f) -> f32 {
    let delta = min(half_size.y - corner - abs(y), 0.0);
    let curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let k = 0.70710678 / sigma;
    return (0.5 + 0.5 * erf1((x + curved) * k)) - (0.5 + 0.5 * erf1((x - curved) * k));
}
fn shadow_alpha(p: vec2f, r: vec4f, radius: f32, sigma: f32) -> f32 {
    let half_size = (r.zw - r.xy) * 0.5;
    let corner = max(min(radius, min(half_size.x, half_size.y)), 0.0);
    let q = p - (r.xy + r.zw) * 0.5;
    if (sigma < 0.01) {
        return round_coverage(p, r, corner);
    }
    let low = q.y - half_size.y;
    let high = q.y + half_size.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let row_step = (end - start) / 4.0;
    var t = start + row_step * 0.5;
    var value = 0.0;
    for (var i = 0; i < 4; i++) {
        value += shadow_row(q.x, q.y - t, sigma, corner, half_size) * gaussian(t, sigma) * row_step;
        t += row_step;
    }
    return clamp(value, 0.0, 1.0);
}

// A render target, stretched over the rectangle: its color at the position
// `at`, times the tint. Texel for pixel when the sizes are equal. A target
// shown smaller than it is (v_shape.x is 1) is read from its mipmaps
// (trilinear): `dx` and `dy` say how far `at` moves from one pixel to the
// next, across and down.
fn target_color(at: vec2f, dx: vec2f, dy: vec2f) -> vec4f {
    let size = v_rect.zw - v_rect.xy;
    let uv = (at - v_rect.xy) / size;
    var color: vec4f;
    if (v_shape.x > 0.0) {
        color = textureSampleGrad(u_color, u_sampler, uv, dx / size, dy / size);
    } else {
        color = textureSampleLevel(u_color, u_sampler, uv, 0.0);
    }
    return color * v_color0;
}

// #ifdef TRANSFORMS
// ---- with a transform -------------------------------------------------------
// Shapes are given in local pixels (before the transform). The pixel is
// mapped back to local pixels, and each edge of the shape is seen from the
// pixel as a half plane, so edges are as sharp as without a transform.

// Device to local pixels (a b c d), set by `transformed`.
var<private> inverse: vec4f;

// Part of the pixel inside a half plane given in local pixels: `n` is its
// unit normal there and `inside` the distance to the edge, positive inside.
fn local_half_plane(n: vec2f, inside: f32) -> f32 {
    // the same half plane in device pixels
    let g = vec2f(dot(inverse.xy, n), dot(inverse.zw, n));
    let len = length(g);
    return half_plane_coverage(abs(g) / len, inside / len);
}

// Part of the pixel between two parallel edges `half_size` away from the
// center line. `d` is the signed distance from the center line along `n`.
fn local_slab(n: vec2f, half_size: f32, d: f32) -> f32 {
    return max(local_half_plane(n, half_size - d) + local_half_plane(n, half_size + d) - 1.0, 0.0);
}

// Part of the pixel inside a rounded rectangle. `q` is the pixel center in
// local pixels. Exact on edges, very close in corners.
fn local_round_coverage(q: vec2f, r: vec4f, radius: f32) -> f32 {
    let half_size = (r.zw - r.xy) * 0.5;
    let d = q - (r.xy + r.zw) * 0.5;
    let whole = local_slab(vec2f(1.0, 0.0), half_size.x, d.x) * local_slab(vec2f(0.0, 1.0), half_size.y, d.y);
    let c = abs(d) - half_size + radius; // relative to the center of the nearest corner circle
    if (radius <= 0.0 || c.x <= 0.0 || c.y <= 0.0) {
        return whole;
    }
    let dist = length(c);
    return min(whole, local_half_plane(c / dist * sign(d), radius - dist));
}

// A sprite read at a local position with bilinear filtering. Texels outside
// the sprite count as empty, so neighbors in the atlas never show.
//
// A tile of a large image shares edges with other tiles (KIND_JOIN_SHIFT).
// Past such an edge the atlas holds one more texel, the next tile's, and
// the filter reads it. A pixel on the edge is drawn by the one tile its
// center is in. So the tiles join with no seam.
fn filtered(page: texture_2d<f32>, q: vec2f) -> vec4f {
    let join = v_kind >> KIND_JOIN_SHIFT;
    let joined = vec4i(vec4u(join & 1u, (join >> 1u) & 1u, (join >> 2u) & 1u, (join >> 3u) & 1u)); // left top right bottom
    if ((joined.x != 0 && q.x < v_rect.x) || (joined.y != 0 && q.y < v_rect.y) || (joined.z != 0 && q.x >= v_rect.z) || (joined.w != 0 && q.y >= v_rect.w)) {
        return vec4f(0.0);
    }
    let f = q - v_rect.xy - 0.5; // in texels from the sprite's first texel center
    let base = vec2i(floor(f));
    let w = f - floor(f);
    let size = vec2i(v_rect.zw - v_rect.xy);
    let origin = v_texel + vec2i(v_rect.xy);
    var sum = vec4f(0.0);
    for (var i = 0; i < 4; i++) {
        let o = vec2i(i & 1, i >> 1u);
        let t = base + o;
        if (all(t >= -joined.xy) && all(t < size + joined.zw)) {
            let k = mix(1.0 - w, w, vec2f(o));
            sum += textureLoad(page, origin + t, 0) * (k.x * k.y);
        }
    }
    return sum;
}

fn transformed(p: vec2f) -> vec4f {
    let kind = v_kind & 0xFFu;
    let clip = clips[v_kind >> CLIP_SHIFT];
    let ax = clip.transform.xy; // where the local x and y axes go
    let ay = clip.transform.zw;
    inverse = vec4f(ay.y, -ax.y, -ay.x, ax.x) / (ax.x * ay.y - ax.y * ay.x);
    let d = p - clip.rest.xy;
    let q = inverse.xy * d.x + inverse.zw * d.y; // the pixel center in local pixels
    var color: vec4f;
    if ((v_kind & KIND_LOCAL) == 0u) {
        // a sprite drawn for this transform: device pixels, as without one
        if (kind == KIND_MASK) {
            color = v_color0 * text_coverage(textureLoad(u_mask, vec2i(p) + v_texel, 0).r, v_shape.x);
        } else if (kind == KIND_TARGET) {
            color = target_color(p, vec2f(1.0, 0.0), vec2f(0.0, 1.0));
        } else {
            color = textureLoad(u_color, vec2i(p) + v_texel, 0) * v_color0;
        }
    } else if (kind == KIND_RECT) {
        let radius = v_shape.x;
        let width = v_shape.y;
        let outer = local_round_coverage(q, v_rect, radius);
        var inner = outer;
        if (width > 0.0) {
            inner = local_round_coverage(q, vec4f(v_rect.xy + width, v_rect.zw - width), max(radius - width, 0.0));
        }
        let t = clamp((q.y - v_rect.y) / (v_rect.w - v_rect.y), 0.0, 1.0);
        let fill = mix(v_color0, v_color1, t) * outer;
        let border = v_border * (outer - inner);
        color = border + fill * (1.0 - border.a);
    } else if (kind == KIND_MASK) {
        color = v_color0 * text_coverage(filtered(u_mask, q).r, v_shape.x);
    } else if (kind == KIND_SHADOW) {
        let sigma = v_shape.y;
        let reach = 3.0 * sigma + 1.0;
        let shadow_box = v_rect + vec4f(reach, reach, -reach, -reach);
        if (sigma < 0.01) {
            color = v_color0 * local_round_coverage(q, shadow_box, v_shape.x);
        } else {
            color = v_color0 * shadow_alpha(q, shadow_box, v_shape.x, sigma);
        }
    } else if (kind == KIND_TARGET) {
        color = target_color(q, inverse.xy, inverse.zw) * local_round_coverage(q, v_rect, 0.0);
    } else {
        color = filtered(u_color, q) * v_color0;
    }
    var inside = local_round_coverage(q, clip.local, 0.0);
    // The rounded clip is in the pixels it was pushed in. A transform pushed
    // after it does not change them: look at the clip from there, so its
    // corners stay round at any angle.
    inverse = clip.round_space;
    let in_round = inverse.xy * p.x + inverse.zw * p.y + clip.round_rest.xy;
    inside = min(inside, local_round_coverage(in_round, v_clip_round, v_clip_radius));
    return color * min(inside, box_coverage(p, v_clip_bounds));
}

// #endif

@fragment
fn main(in: Varyings) -> @location(0) vec4f {
    v_rect = in.rect;
    v_shape = in.shape;
    v_color0 = in.color0;
    v_color1 = in.color1;
    v_border = in.border;
    v_clip_bounds = in.clip_bounds;
    v_clip_round = in.clip_round;
    v_clip_radius = in.clip_radius;
    v_kind = in.kind;
    v_texel = in.texel;
    let p = in.position.xy; // the pixel center
// #ifdef TRANSFORMS
    if (v_kind >= KIND_LOCAL) {
        return transformed(p);
    }
// #endif
    var color: vec4f;
    if (v_kind == KIND_RECT) {
        let radius = v_shape.x;
        let width = v_shape.y;
        let outer = round_coverage(p, v_rect, radius);
        // The border is the outer shape minus the inner shape.
        var inner = outer;
        if (width > 0.0) {
            inner = round_coverage(p, vec4f(v_rect.xy + width, v_rect.zw - width), max(radius - width, 0.0));
        }
        let t = clamp((p.y - v_rect.y) / (v_rect.w - v_rect.y), 0.0, 1.0);
        let fill = mix(v_color0, v_color1, t) * outer;
        let border = v_border * (outer - inner);
        color = border + fill * (1.0 - border.a); // border over fill
    } else if (v_kind == KIND_MASK) {
        color = v_color0 * text_coverage(textureLoad(u_mask, vec2i(p) + v_texel, 0).r, v_shape.x);
    } else if (v_kind == KIND_SHADOW) {
        let sigma = v_shape.y;
        let reach = 3.0 * sigma + 1.0;
        color = v_color0 * shadow_alpha(p, v_rect + vec4f(reach, reach, -reach, -reach), v_shape.x, sigma);
    } else if (v_kind == KIND_TARGET) {
        color = target_color(p, vec2f(1.0, 0.0), vec2f(0.0, 1.0));
    } else {
        color = textureLoad(u_color, vec2i(p) + v_texel, 0) * v_color0; // the tint: white with the opacity
    }
    let clip = min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    return color * clip;
}
