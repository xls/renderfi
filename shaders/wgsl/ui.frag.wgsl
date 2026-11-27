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
// (`rf_webgpu::shaders::variant`). There are three, as in the GLSL:
//   - plain: nearly every batch.
//   - TRANSFORMS: batches with an instance inside a transform. The lines
//     between `// #ifdef TRANSFORMS` and `// #endif` are only in this
//     variant and the next. The transform code is never run for other
//     instances, but its mere presence makes every pixel slower.
//   - EFFECTS: batches of effect instances (layers, filters:
//     rf-render/src/gpu/layers.rs; styled boxes and box shadows: boxes.rs).
//     The lines between `// #ifdef EFFECTS` and `// #endif` are only in
//     this variant. It has the TRANSFORMS lines too.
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
//   - `from` (a variable)      is `seen_from` (from is a reserved word)
//   - comparing vectors        `any(a != b)` (GLSL compares whole vectors)
//   - min, max, clamp          a vector and a number: the number is made a
//                              vector (WGSL does not do it by itself)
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
    rest: vec4f,        // w: i of the transform (1 in 2D)
    round_space: vec4f,
    round_rest: vec4f,  // z w: g h of the transform (perspective, 0 in 2D)
}

@group(0) @binding(0) var<storage, read> clips: array<Clip>;
// #endif

const KIND_RECT: u32 = 0u;
const KIND_MASK: u32 = 1u;
const KIND_COLOR: u32 = 2u;
const KIND_SHADOW: u32 = 3u;
const KIND_TARGET: u32 = 4u; // a render target: u_color is its texture
const KIND_LCD: u32 = 5u;    // LCD text: u_color holds a coverage per channel
const KIND_LAYER: u32 = 6u;  // the picture of a layer: u_color is a pool texture (EFFECTS only)
const KIND_BLUR: u32 = 7u;   // one pass of a Gaussian blur over a pool texture (EFFECTS only)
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

// Device to local pixels at this pixel (a b c d): how the local position
// changes from one pixel to the next. Set by `to_local`.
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

// The same for a transform with perspective (a 3D transform). The matrix is
//   x' = a x + c y + e,  y' = b x + d y + f,  w = g x + h y + i
// and the pixel is (x', y') / w. Its inverse (the rows `r0 r1 r2`, up to a
// factor that the division removes) gives the local position. `inverse` is
// how that position changes around this pixel, so edges are as sharp here
// as anywhere, and textures are read with correct perspective.
fn perspective_to_local(p: vec2f, clip: Clip) -> vec2f {
    let c0 = vec3f(clip.transform.xy, clip.round_rest.z);
    let c1 = vec3f(clip.transform.zw, clip.round_rest.w);
    let c2 = vec3f(clip.rest.xy, clip.rest.w);
    let r0 = cross(c1, c2);
    let r1 = cross(c2, c0);
    let r2 = cross(c0, c1);
    let at = vec3f(p, 1.0);
    let w = dot(r2, at);
    let q = vec2f(dot(r0, at), dot(r1, at)) / w;
    inverse = vec4f(r0.x - q.x * r2.x, r1.x - q.y * r2.x, r0.y - q.x * r2.y, r1.y - q.y * r2.y) / w;
    return q;
}

// The pixel center `p` in the local pixels of the group `clip`. Sets `inverse`.
fn to_local(p: vec2f, clip: Clip) -> vec2f {
    if (any(clip.round_rest.zw != vec2f(0.0))) {
        return perspective_to_local(p, clip);
    }
    let ax = clip.transform.xy; // where the local x and y axes go
    let ay = clip.transform.zw;
    inverse = vec4f(ay.y, -ax.y, -ay.x, ax.x) / (ax.x * ay.y - ax.y * ay.x);
    let d = p - clip.rest.xy;
    return inverse.xy * d.x + inverse.zw * d.y;
}

// The part of the pixel that the clips of a group with a transform leave.
// `q` is the pixel center in local pixels (`to_local`). Changes `inverse`.
fn transformed_clip(p: vec2f, q: vec2f, clip: Clip) -> f32 {
    var inside = local_round_coverage(q, clip.local, 0.0);
    // The rounded clip is in the pixels it was pushed in. A transform pushed
    // after it does not change them: look at the clip from there, so its
    // corners stay round at any angle.
    let space = clip.round_space;
    var seen_from = p;
    var radius = v_clip_radius;
    if (radius < 0.0) {
        // The clip was pushed inside a transform with perspective: its
        // pixels are reached from the local ones (see `Clip::radius`).
        seen_from = q;
        radius = -radius;
        inverse = vec4f(space.xy * inverse.x + space.zw * inverse.y, space.xy * inverse.z + space.zw * inverse.w);
    } else {
        inverse = space;
    }
    let in_round = space.xy * seen_from.x + space.zw * seen_from.y + clip.round_rest.xy;
    inside = min(inside, local_round_coverage(in_round, v_clip_round, radius));
    return min(inside, box_coverage(p, v_clip_bounds));
}

fn transformed(p: vec2f) -> vec4f {
    let kind = v_kind & 0xFFu;
    let clip = clips[v_kind >> CLIP_SHIFT];
    let q = to_local(p, clip); // the pixel center in local pixels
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
    return color * transformed_clip(p, q, clip);
}

// #endif

// #ifdef EFFECTS
// ---- effect instances ---------------------------------------------------------
// The steps of rf-render/src/effect_cpu.rs, one pass each. A pool texture is
// read texel by texel (textureLoad), so the sampler does not matter.

const FLAG_BLEND_MASK: u32 = 0xFu; // the blend mode (with FLAG_BACKDROP)
const FLAG_MATRIX: u32 = 0x10u;    // the next clip table entry is a colour matrix
const FLAG_MASK: u32 = 0x20u;      // the alpha of u_mask multiplies the result
const FLAG_BACKDROP: u32 = 0x40u;  // u_mask is a copy of what is below: blend onto it
const FLAG_REPLACE: u32 = 0x80u;   // u_mask is a copy of what is below: replace it under the shape
const FLAG_CLAMP: u32 = 0x100u;    // outside the texels that count: the nearest one (else transparent)
const FLAG_DEVICE: u32 = 0x200u;   // read u_color by device pixel, also inside a transform
const FLAG_RADII: u32 = 0x400u;    // the shape has a radius per corner: across in rest, down in round_space
const FLAG_DOWN: u32 = 1u;         // KIND_BLUR: down (else across)

// The texel `t` of a pool texture. `texels` (x0 y0 x1 y1) are the ones that count.
fn pool_texel(page: texture_2d<f32>, t: vec2i, texels: vec4i, clamp_edge: bool) -> vec4f {
    let inside = clamp(t, texels.xy, texels.zw - 1);
    if (!clamp_edge && any(inside != t)) {
        return vec4f(0.0);
    }
    return textureLoad(page, inside, 0);
}

// A pool texture at `at` (texels; whole numbers are texel corners) with
// bilinear filtering.
fn pool_color(page: texture_2d<f32>, at: vec2f, texels: vec4f, clamp_edge: bool) -> vec4f {
    let f = at - 0.5;
    let base = vec2i(floor(f));
    let w = f - floor(f);
    let count = vec4i(texels);
    let top = mix(pool_texel(page, base, count, clamp_edge), pool_texel(page, base + vec2i(1, 0), count, clamp_edge), w.x);
    let bottom = mix(pool_texel(page, base + vec2i(0, 1), count, clamp_edge), pool_texel(page, base + vec2i(1, 1), count, clamp_edge), w.x);
    return mix(top, bottom, w.y);
}

// One pass of the Gaussian: taps at whole texels, weights that sum to 1.
fn blur_pass(texel: vec2i, flags: u32) -> vec4f {
    let sigma = v_shape.x;
    let reach = i32(ceil(3.0 * sigma));
    let dir = select(vec2i(1, 0), vec2i(0, 1), (flags & FLAG_DOWN) != 0u);
    let texels = vec4i(v_rect);
    let clamp_edge = (flags & FLAG_CLAMP) != 0u;
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var i = -reach; i <= reach; i++) {
        let weight = exp(-f32(i * i) / (2.0 * sigma * sigma));
        sum += pool_texel(u_color, texel + dir * i, texels, clamp_edge) * weight;
        total += weight;
    }
    return sum / total;
}

// A colour matrix on a premultiplied color: `m` holds four rows of factors
// (bounds, round, local, transform) and the four constants (rest).
fn color_matrix(c: vec4f, m: Clip) -> vec4f {
    let s = vec4f(select(vec3f(0.0), min(c.rgb / c.a, vec3f(1.0)), c.a > 0.0), c.a);
    let o = clamp(vec4f(dot(m.bounds, s), dot(m.round, s), dot(m.local, s), dot(m.transform, s)) + m.rest, vec4f(0.0), vec4f(1.0));
    return vec4f(o.rgb * o.a, o.a);
}

// The blend function B(cb, cs) of the separable blend modes (W3C
// Compositing and Blending). `cb` is the color below.
fn hard_light(cb: vec3f, cs: vec3f) -> vec3f {
    let screen = cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0);
    return mix(screen, cb * 2.0 * cs, step(cs, vec3f(0.5)));
}
fn blend_function(mode: u32, cb: vec3f, cs: vec3f) -> vec3f {
    if (mode == 1u) { // multiply
        return cb * cs;
    } else if (mode == 2u) { // screen
        return cb + cs - cb * cs;
    } else if (mode == 3u) { // overlay
        return hard_light(cs, cb);
    } else if (mode == 4u) { // darken
        return min(cb, cs);
    } else if (mode == 5u) { // lighten
        return max(cb, cs);
    } else if (mode == 6u) { // color-dodge
        let dodge = min(cb / max(1.0 - cs, vec3f(1e-6)), vec3f(1.0));
        return mix(mix(dodge, vec3f(1.0), step(vec3f(1.0), cs)), vec3f(0.0), step(cb, vec3f(0.0)));
    } else if (mode == 7u) { // color-burn
        let burn = 1.0 - min((1.0 - cb) / max(cs, vec3f(1e-6)), vec3f(1.0));
        return mix(mix(burn, vec3f(0.0), step(cs, vec3f(0.0))), vec3f(1.0), step(vec3f(1.0), cb));
    } else if (mode == 8u) { // hard-light
        return hard_light(cb, cs);
    } else if (mode == 9u) { // soft-light
        let d = mix(sqrt(cb), ((16.0 * cb - 12.0) * cb + 4.0) * cb, step(cb, vec3f(0.25)));
        return mix(cb + (2.0 * cs - 1.0) * (d - cb), cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb), step(cs, vec3f(0.5)));
    } else if (mode == 10u) { // difference
        return abs(cb - cs);
    } else if (mode == 11u) { // exclusion
        return cb + cs - 2.0 * cb * cs;
    }
    return cs;
}

// Premultiplied `src` blended onto premultiplied `dst`:
// co = cs (1 - ab) + cb (1 - as) + as ab B(Cb, Cs), ao = as + ab - as ab.
fn blend_onto(mode: u32, src: vec4f, dst: vec4f) -> vec4f {
    let cs = select(vec3f(0.0), min(src.rgb / src.a, vec3f(1.0)), src.a > 0.0);
    let cb = select(vec3f(0.0), min(dst.rgb / dst.a, vec3f(1.0)), dst.a > 0.0);
    let color = src.rgb * (1.0 - dst.a) + dst.rgb * (1.0 - src.a) + src.a * dst.a * blend_function(mode, cb, cs);
    return vec4f(color, src.a + dst.a - src.a * dst.a);
}

// ---- styled boxes and box shadows ---------------------------------------------
// A box with a radius per corner (quarter ellipses), a gradient fill and a
// border per side, and a box shadow with such corners. The numbers are in
// the clip table (see rf-render/src/gpu/boxes.rs); the shapes are the ones
// of rf-render/src/styled.rs.

const KIND_BOX: u32 = 8u;         // a box with a radius per corner, a gradient, a border per side
const KIND_BOX_SHADOW: u32 = 9u;  // a box shadow with a radius per corner, outside or inside
const BOX_FILL_MASK: u32 = 3u;    // 0: v_color0, 1: linear gradient, 2: radial gradient
const BOX_REPEAT: u32 = 4u;       // the gradient repeats
const BOX_SIDE_COLORS: u32 = 8u;  // the next entry has a color per side (else v_border)
const BOX_PATTERN: u32 = 16u;     // a side is dashed or dotted
const BOX_BORDER: u32 = 32u;      // there is a border
const SHADOW_INSIDE: u32 = 1u;    // an inset shadow: only inside the cut box
const SHADOW_OUTSIDE: u32 = 2u;   // nothing under the cut box

// The pixel center in the pixels of the instance's shape. Sets `inverse`.
fn box_space(p: vec2f) -> vec2f {
    if ((v_kind & KIND_LOCAL) != 0u) {
        return to_local(p, clips[v_kind >> CLIP_SHIFT]);
    }
    inverse = vec4f(1.0, 0.0, 0.0, 1.0);
    return p;
}

// The part of the pixel the clips leave. Call it last: it changes `inverse`.
fn box_clip(p: vec2f, q: vec2f) -> f32 {
    if ((v_kind & KIND_LOCAL) != 0u) {
        return transformed_clip(p, q, clips[v_kind >> CLIP_SHIFT]);
    }
    return min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
}

// Part of the pixel inside a box whose corners are quarter ellipses. `rx`
// and `ry` are the radii across and down: top left, top right, bottom
// right, bottom left. Exact on the straight edges, very close on the curves.
fn radii_coverage(q: vec2f, r: vec4f, rx: vec4f, ry: vec4f) -> f32 {
    let half_size = (r.zw - r.xy) * 0.5;
    if (half_size.x <= 0.0 || half_size.y <= 0.0) {
        return 0.0;
    }
    let d = q - (r.xy + r.zw) * 0.5;
    let whole = local_slab(vec2f(1.0, 0.0), half_size.x, d.x) * local_slab(vec2f(0.0, 1.0), half_size.y, d.y);
    for (var i = 0; i < 4; i++) {
        let rad = vec2f(rx[i], ry[i]);
        // which way the corner points, and the pixel seen from the center of its ellipse
        let dir = vec2f(select(-1.0, 1.0, i == 1 || i == 2), select(-1.0, 1.0, i >= 2));
        let corner = vec2f(select(r.x, r.z, dir.x > 0.0), select(r.y, r.w, dir.y > 0.0));
        let c = (q - corner) * dir + rad;
        if (rad.x > 0.0 && rad.y > 0.0 && c.x > 0.0 && c.y > 0.0) {
            let k = c / rad; // on the unit circle when the pixel is on the ellipse
            let g = k / rad;
            let len = length(k);
            let dist = (len - 1.0) * len / length(g); // to the ellipse, positive outside
            return min(whole, local_half_plane(normalize(g) * dir, -dist));
        }
    }
    return whole;
}

// The premultiplied color of stop `i` of a gradient. Five stops sit in
// each clip table entry from `base` on.
fn box_stop(base: u32, i: i32) -> vec4f {
    let s = clips[base + u32(i / 5)];
    let k = i - (i / 5) * 5;
    if (k == 0) {
        return s.bounds;
    } else if (k == 1) {
        return s.round;
    } else if (k == 2) {
        return s.local;
    } else if (k == 3) {
        return s.transform;
    }
    return s.round_space;
}

// The position of stop `i` of a gradient.
fn box_stop_at(base: u32, i: i32) -> f32 {
    let s = clips[base + u32(i / 5)];
    let k = i - (i / 5) * 5;
    if (k == 4) {
        return s.round_rest.x;
    }
    return s.rest[k];
}

// The fill of a box at `q`: premultiplied. `e` is the box's first entry
// and `base` the entry of its first stops.
fn box_fill(q: vec2f, e: Clip, base: u32, flags: u32) -> vec4f {
    let kind = flags & BOX_FILL_MASK;
    if (kind == 0u) {
        return v_color0;
    }
    var t: f32;
    if (kind == 1u) {
        let along = e.rest.zw - e.rest.xy; // from the first point to the second
        t = dot(q - e.rest.xy, along) / max(dot(along, along), 1e-12);
    } else {
        t = length((q - e.rest.xy) / max(e.rest.zw, vec2f(1e-6)));
    }
    let count = i32(e.round_rest.x);
    var o0 = box_stop_at(base, 0);
    var c0 = box_stop(base, 0);
    if ((flags & BOX_REPEAT) != 0u) {
        let span = box_stop_at(base, count - 1) - o0;
        if (span > 0.0) {
            t = o0 + (t - o0) - span * floor((t - o0) / span);
        }
    }
    if (t <= o0) {
        return c0;
    }
    for (var i = 1; i < 20; i++) {
        if (i >= count) {
            break;
        }
        let o1 = box_stop_at(base, i);
        let c1 = box_stop(base, i);
        if (t <= o1) {
            return mix(c0, c1, (t - o0) / max(o1 - o0, 1e-6));
        }
        c0 = c1;
        o0 = o1;
    }
    return c0;
}

// How much of a dashed (style 1) or dotted (style 2) side shows at `q`:
// 0 to 1. `side`: 0 top, 1 right, 2 bottom, 3 left; `width` is its width.
fn side_pattern(side: i32, style: f32, q: vec2f, r: vec4f, width: f32) -> f32 {
    let across = side == 0 || side == 2;
    let along = select(q.y - r.y, q.x - r.x, across);
    let len = select(r.w - r.y, r.z - r.x, across);
    var deep = q.x - r.x;
    if (side == 0) {
        deep = q.y - r.y;
    } else if (side == 1) {
        deep = r.z - q.x;
    } else if (side == 2) {
        deep = r.w - q.y;
    }
    // local pixels per device pixel along the side
    let unit = max(select(length(inverse.yw), length(inverse.xz), across), 1e-6);
    if (style < 1.5) {
        let count = max(floor((len / max(width, 1e-6) + 1.0) / 3.0 + 0.51), 1.0);
        let period = len / (count - 1.0 / 3.0);
        let dash = period * 2.0 / 3.0;
        let m = along - period * floor(along / period);
        return clamp(min(m, dash - m) / unit + 0.5, 0.0, 1.0);
    }
    let count = max(floor(len / (2.0 * max(width, 1e-6)) + 0.51), 1.0);
    let first = select(width * 0.5, len * 0.5, count < 2.0);
    let dot_step = select((len - width) / (count - 1.0), max(len, 1.0), count < 2.0);
    let i = clamp(floor((along - first) / dot_step + 0.5), 0.0, count - 1.0);
    let dist = length(vec2f(along - (first + i * dot_step), deep - width * 0.5));
    return clamp((width * 0.5 - dist) / unit + 0.5, 0.0, 1.0);
}

// The border of a box at `q`, before the ring's shape cuts it:
// premultiplied. The side a pixel belongs to is the one it is least deep
// in, counted in widths of each side, so two sides meet on the line from
// the outer corner to the inner corner. `w`: the widths, top right bottom left.
fn box_border(q: vec2f, r: vec4f, w: vec4f, e: Clip, index: u32, flags: u32) -> vec4f {
    if ((flags & (BOX_SIDE_COLORS | BOX_PATTERN)) == 0u) {
        return v_border;
    }
    let depth = vec4f(q.y - r.y, r.z - q.x, r.w - q.y, q.x - r.x);
    var first = 0;
    var second = 0;
    var s1 = 1e9;
    var s2 = 1e9;
    for (var i = 0; i < 4; i++) {
        let s = select(1e9, depth[i] / w[i], w[i] > 0.0);
        if (s < s1) {
            s2 = s1;
            second = first;
            s1 = s;
            first = i;
        } else if (s < s2) {
            s2 = s;
            second = i;
        }
    }
    var result = vec4f(0.0);
    // the nearest side, and a little of the next one on the pixels of the join
    let unit = max(0.5 * (length(inverse.xz) + length(inverse.yw)), 1e-6);
    var share = 1.0;
    if (s2 < 1e8) {
        let slope = sqrt(1.0 / (w[first] * w[first]) + 1.0 / (w[second] * w[second]));
        share = clamp(0.5 + (s2 - s1) / slope / unit, 0.0, 1.0);
    }
    for (var n = 0; n < 2; n++) {
        let side = select(second, first, n == 0);
        let part = select(1.0 - share, share, n == 0);
        if (part <= 0.0) {
            continue;
        }
        var color = v_border;
        if ((flags & BOX_SIDE_COLORS) != 0u) {
            let colors = clips[index + 1u];
            if (side == 0) {
                color = colors.bounds;
            } else if (side == 1) {
                color = colors.round;
            } else if (side == 2) {
                color = colors.local;
            } else {
                color = colors.transform;
            }
        }
        let style = e.round_space[side];
        if (style > 0.5) {
            color *= side_pattern(side, style, q, r, w[side]);
        }
        result += color * part;
    }
    return result;
}

// A styled box (KIND_BOX): the fill, and the border over it.
fn styled_box(p: vec2f, flags: u32) -> vec4f {
    let index = u32(v_texel.x);
    let e = clips[index];
    let q = box_space(p);
    let r = e.bounds;
    let outer = radii_coverage(q, r, e.round, e.local);
    let base = index + select(1u, 2u, (flags & BOX_SIDE_COLORS) != 0u);
    var color = box_fill(q, e, base, flags) * outer;
    if ((flags & BOX_BORDER) != 0u) {
        let w = e.transform;
        let inside = vec4f(r.xy + w.wx, r.zw - w.yz);
        let inner = min(outer, radii_coverage(q, inside, max(e.round - w.wyyw, vec4f(0.0)), max(e.local - w.xxzz, vec4f(0.0))));
        let border = box_border(q, r, w, e, index, flags) * (outer - inner);
        color = border + color * (1.0 - border.a); // border over fill
    }
    return color * box_clip(p, q);
}

// How far a blurred box reaches to one side in the row `top` below its top
// edge and `bottom` above its bottom edge. `above` and `below` are the
// radii (across, down) of that side's upper and lower corner.
fn radii_reach(top: f32, bottom: f32, half_width: f32, above: vec2f, below: vec2f) -> f32 {
    var rad = vec2f(0.0);
    var into = 0.0;
    if (above.x > 0.0 && above.y > 0.0 && top < above.y) {
        rad = above;
        into = top;
    } else if (below.x > 0.0 && below.y > 0.0 && bottom < below.y) {
        rad = below;
        into = bottom;
    } else {
        return half_width;
    }
    let delta = (rad.y - into) / rad.y;
    return half_width - rad.x + rad.x * sqrt(max(1.0 - delta * delta, 0.0));
}

// One row of a blurred box with a radius per corner: `y` is the row's
// height from the middle, `x` where it is seen from.
fn radii_shadow_row(x: f32, y: f32, sigma: f32, half_size: vec2f, rx: vec4f, ry: vec4f) -> f32 {
    let top = half_size.y + y;
    let bottom = half_size.y - y;
    let left = radii_reach(top, bottom, half_size.x, vec2f(rx.x, ry.x), vec2f(rx.w, ry.w));
    let right = radii_reach(top, bottom, half_size.x, vec2f(rx.y, ry.y), vec2f(rx.z, ry.z));
    let k = 0.70710678 / sigma;
    return 0.5 * erf1((x + left) * k) - 0.5 * erf1((x - right) * k);
}

// How dark the blurred box `r` is at `q` (the method of `shadow_alpha`).
fn radii_shadow(q: vec2f, r: vec4f, rx: vec4f, ry: vec4f, sigma: f32) -> f32 {
    if (sigma < 0.01) {
        return radii_coverage(q, r, rx, ry);
    }
    let half_size = (r.zw - r.xy) * 0.5;
    if (half_size.x <= 0.0 || half_size.y <= 0.0) {
        return 0.0;
    }
    let d = q - (r.xy + r.zw) * 0.5;
    let low = d.y - half_size.y;
    let high = d.y + half_size.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let row_step = (end - start) / 4.0;
    var t = start + row_step * 0.5;
    var value = 0.0;
    for (var i = 0; i < 4; i++) {
        value += radii_shadow_row(d.x, d.y - t, sigma, half_size, rx, ry) * gaussian(t, sigma) * row_step;
        t += row_step;
    }
    return clamp(value, 0.0, 1.0);
}

// A box shadow (KIND_BOX_SHADOW): the blurred shape, or what is not in it
// (an inset shadow), with the cut box left out or kept.
fn box_shadow(p: vec2f, flags: u32) -> vec4f {
    let e = clips[u32(v_texel.x)];
    let q = box_space(p);
    var alpha = radii_shadow(q, e.bounds, e.round, e.local, e.round_rest.x);
    if ((flags & (SHADOW_INSIDE | SHADOW_OUTSIDE)) != 0u) {
        let cut = radii_coverage(q, e.transform, e.rest, e.round_space);
        alpha = select(alpha * (1.0 - cut), (1.0 - alpha) * cut, (flags & SHADOW_INSIDE) != 0u);
    }
    return v_color0 * (alpha * box_clip(p, q));
}

// An effect instance: v_texel.x is the index of its parameters in the clip
// table, v_texel.y its flags.
fn effect(p: vec2f) -> vec4f {
    let flags = u32(v_texel.y);
    let what = v_kind & 0xFFu;
    if (what == KIND_BLUR) {
        return blur_pass(vec2i(p), flags);
    }
    if (what == KIND_BOX) {
        return styled_box(p, flags);
    }
    if (what == KIND_BOX_SHADOW) {
        return box_shadow(p, flags);
    }
    // where the textures are read, and how much of the pixel the shape and the clip cover
    var at = p;
    var cover: f32;
    let index = u32(v_texel.x);
    let e = clips[index];
    let corners = (flags & FLAG_RADII) != 0u;
    if ((v_kind & KIND_LOCAL) != 0u) {
        let clip = clips[v_kind >> CLIP_SHIFT];
        let q = to_local(p, clip);
        if (corners) {
            cover = radii_coverage(q, v_rect, e.rest, e.round_space);
        } else {
            cover = local_round_coverage(q, v_rect, v_shape.x);
        }
        cover *= transformed_clip(p, q, clip);
        at = select(q, p, (flags & FLAG_DEVICE) != 0u);
    } else {
        if (corners) {
            inverse = vec4f(1.0, 0.0, 0.0, 1.0);
            cover = radii_coverage(p, v_rect, e.rest, e.round_space);
        } else {
            cover = round_coverage(p, v_rect, v_shape.x);
        }
        cover *= min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    }
    var color = pool_color(u_color, at * e.bounds.xy + e.bounds.zw, e.round, (flags & FLAG_CLAMP) != 0u);
    if ((flags & FLAG_MATRIX) != 0u) {
        color = color_matrix(color, clips[index + 1u]);
    }
    color *= v_color0; // white with the opacity
    if ((flags & (FLAG_MASK | FLAG_BACKDROP | FLAG_REPLACE)) == 0u) {
        return color * cover;
    }
    if ((flags & FLAG_MASK) != 0u) {
        return color * (cover * pool_color(u_mask, at * e.local.xy + e.local.zw, e.transform, false).a);
    }
    // The blend is off for these: the pixel written is the final one. The
    // copy of what is below has texels only where the shape can be.
    if (cover <= 0.0) {
        discard;
    }
    let below = pool_color(u_mask, p * e.local.xy + e.local.zw, e.transform, true);
    if ((flags & FLAG_REPLACE) != 0u) {
        return mix(below, color, cover);
    }
    return blend_onto(flags & FLAG_BLEND_MASK, color * cover, below);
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
// #ifdef EFFECTS
    if ((v_kind & 0xFFu) >= KIND_LAYER) {
        return effect(p);
    }
// #endif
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
