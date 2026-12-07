#version 450
// The UI fragment shader: rectangles from analytic coverage (no geometry for
// corners or borders), sprites from the atlas, all cut by the clip. The output is premultiplied alpha.
//
// This file is the source of the UI fragment shader in every language: the
// HLSL (shaders/hlsl/ui.ps.hlsl), MSL (shaders/msl/ui.metal) and WGSL
// (shaders/wgsl/ui.frag.wgsl) are made from it by rf-shadergen
// (`cargo run -p rf-shadergen`). It uses only the part of GLSL that
// rf-shadergen knows: see crates/rf-shadergen/src/lib.rs.

layout(set = 1, binding = 0) uniform sampler2D u_mask;  // R8: coverage
layout(set = 2, binding = 0) uniform sampler2D u_color; // BGRA8: premultiplied color

layout(location = 0) flat in vec4 v_rect;
layout(location = 1) flat in vec2 v_shape; // corner radius, border width
layout(location = 2) flat in vec4 v_color0;
layout(location = 3) flat in vec4 v_color1;
layout(location = 4) flat in vec4 v_border;
layout(location = 5) flat in vec4 v_clip_bounds;
layout(location = 6) flat in vec4 v_clip_round;
layout(location = 7) flat in float v_clip_radius;
layout(location = 8) flat in uint v_kind;
layout(location = 9) flat in ivec2 v_texel;
layout(location = 10) flat in vec2 v_origin; // where the group's pixel (0, 0) is in the target (see ui.vert)

// This file is compiled three times: plain, with TRANSFORMS for batches that
// have an instance inside a transform, and with EFFECTS for effect
// instances (layers, filters: rf-render/src/gpu/layers.rs). The transform
// code is never run for other instances, but its mere presence makes every
// pixel slower. EFFECTS includes TRANSFORMS.
//
// A fourth time with FILTERS, for the steps of SVG filter graphs
// (rf-render/src/gpu/graph.rs). Their code is long, so it is not part of
// the EFFECTS shader, which draws every styled box. EFFECTS and FILTERS
// both include TRANSFORMS (for the clip table) and POOL: the code that
// reads pool textures and blends colors, which both use.
//
// LCD adds the LCD text code and the second output for dual-source
// blending. scripts/compile_shaders.sh always defines it: rf-vulkan uses
// the same shader for batches with and without LCD text. The other
// languages build a variant without it for the pipelines that do not blend
// per channel.
#ifdef EFFECTS
#define POOL
#define TRANSFORMS
#endif
#ifdef FILTERS
#define POOL
#define TRANSFORMS
#endif
#ifdef TRANSFORMS
// The clip table (see ui.vert). Only read for instances with a transform.
struct Clip {
    vec4 bounds;
    vec4 round_rect;
    vec4 local;
    vec4 transform;
    vec4 rest;        // w: i of the transform (1 in 2D)
    vec4 round_space;
    vec4 round_rest;  // z w: g h of the transform (perspective, 0 in 2D)
    vec4 cut;         // x: the entry with the lines that cut the group, 0 for none; z w: see v_origin
};
layout(std430, set = 0, binding = 0) readonly buffer Clips {
    Clip clips[];
};
#endif

// Dual-source blending: target = out_color + target * (1 - out_blend), per
// channel. For everything but LCD text out_blend is the alpha in every
// channel, which is plain premultiplied source-over. Only the pipeline for
// batches with LCD text blends this way; the others ignore out_blend.
layout(location = 0, index = 0) out vec4 out_color;
#ifdef LCD
layout(location = 0, index = 1) out vec4 out_blend;
#endif

const uint KIND_RECT = 0u;
const uint KIND_MASK = 1u;
const uint KIND_COLOR = 2u;
const uint KIND_SHADOW = 3u;
const uint KIND_TARGET = 4u; // a render target: u_color is its texture
const uint KIND_LCD = 5u;    // LCD text: u_color holds a coverage per channel
const uint KIND_LAYER = 6u;  // the picture of a layer: u_color is a pool texture (EFFECTS only)
const uint KIND_BLUR = 7u;   // one pass of a Gaussian blur over a pool texture (EFFECTS only)
const uint KIND_LOCAL = 0x100u;       // the instance is in local pixels
const uint KIND_TRANSFORMED = 0x200u; // the group has a transform
const uint CLIP_SHIFT = 16u;          // with a transform, the clip index sits above the kind
const uint KIND_JOIN_SHIFT = 10u;     // four bits from here: a tile shares its left, top, right, bottom edge


// Text coverage with its contrast exponent (see rf-render/src/glyph.rs).
// `gamma` is 0 for none: path masks, and text whose color needs none.
float text_coverage(float coverage, float gamma) {
    return gamma > 0.0 ? pow(coverage, gamma) : coverage;
}

#ifdef LCD
// LCD text: the color page holds the coverage of each color channel. It is
// never inside a transform (the stripes of the screen do not turn with it).
void lcd_text(ivec2 texel, vec4 tint, float gamma, out vec4 color, out vec4 blend) {
    vec3 coverage = texelFetch(u_color, texel, 0).rgb;
    if (gamma > 0.0) {
        coverage = pow(coverage, vec3(gamma));
    }
    // the alpha channel of the target follows the green (middle) stripe
    color = tint * coverage.rgbg;
    blend = tint.a * coverage.rgbg;
}
#endif

// A box with a border, in one pixel: `outer` is the part of the pixel inside
// the box, `inner` the part inside the border's inner edge, and the colors
// are premultiplied. The fill shows alone on the inner part, and under the
// border on the ring (CSS draws the background under the border). On a
// pixel of the outer edge an opaque border so hides the fill: no fringe of
// the fill's color shows outside the border.
vec4 border_over_fill(vec4 fill, vec4 border, float outer, float inner) {
    return fill * inner + (border + fill * (1.0 - border.a)) * (outer - inner);
}

// Part of the pixel at center `p` that is inside the rectangle `r`. Exact.
float box_coverage(vec2 p, vec4 r) {
    vec2 c = clamp(min(p + 0.5, r.zw) - max(p - 0.5, r.xy), 0.0, 1.0);
    return c.x * c.y;
}

// Part of a pixel that is inside a half plane. `n` is the unit normal of the
// edge (both parts >= 0) and `inside` the distance from the pixel center to
// the edge, positive inside. Exact: the area is a triangle near the ends
// and a trapezoid in between.
float half_plane_coverage(vec2 n, float inside) {
    float a = max(n.x, n.y);
    float b = min(n.x, n.y);
    float d = abs(inside);
    if (d <= 0.5 * (a - b)) {
        return 0.5 + inside / a;
    }
    float t = max(0.5 * (a + b) - d, 0.0);
    float corner = t * t / (2.0 * a * max(b, 1e-6));
    return inside > 0.0 ? 1.0 - corner : corner;
}

// The same for a rounded rectangle. Exact on straight edges. In a corner the
// arc is treated as a straight edge through the pixel, which is very close.
float round_coverage(vec2 p, vec4 r, float radius) {
    float whole = box_coverage(p, r);
    // position relative to the center of the nearest corner circle
    vec2 q = abs(p - (r.xy + r.zw) * 0.5) - (r.zw - r.xy) * 0.5 + radius;
    if (radius <= 0.0 || q.x <= 0.0 || q.y <= 0.0) {
        return whole;
    }
    float dist = length(q);
    return min(whole, half_plane_coverage(q / dist, radius - dist));
}

// Blurred rounded box (CSS box-shadow), the same formula as rf-render/src/shadow.rs.
float erf1(float x) {
    float s = sign(x), a = abs(x);
    float t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    t *= t;
    return s - s / (t * t);
}
float gaussian(float x, float sigma) {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}
float shadow_row(float x, float y, float sigma, float corner, vec2 half_size) {
    float delta = min(half_size.y - corner - abs(y), 0.0);
    float curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    float k = 0.70710678 / sigma;
    return (0.5 + 0.5 * erf1((x + curved) * k)) - (0.5 + 0.5 * erf1((x - curved) * k));
}
float shadow_alpha(vec2 p, vec4 r, float radius, float sigma) {
    vec2 half_size = (r.zw - r.xy) * 0.5;
    float corner = max(min(radius, min(half_size.x, half_size.y)), 0.0);
    vec2 q = p - (r.xy + r.zw) * 0.5;
    if (sigma < 0.01) {
        return round_coverage(p, r, corner);
    }
    float low = q.y - half_size.y, high = q.y + half_size.y;
    float start = clamp(-3.0 * sigma, low, high);
    float end = clamp(3.0 * sigma, low, high);
    float row_step = (end - start) / 4.0;
    float t = start + row_step * 0.5;
    float value = 0.0;
    for (int i = 0; i < 4; i++) {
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
vec4 target_color(vec2 at, vec2 dx, vec2 dy) {
    vec2 size = v_rect.zw - v_rect.xy;
    vec2 uv = (at - v_rect.xy) / size;
    vec4 color;
    if (v_shape.x > 0.0) {
        color = textureGrad(u_color, uv, dx / size, dy / size);
    } else {
        color = textureLod(u_color, uv, 0.0);
    }
    return color * v_color0;
}

#ifdef TRANSFORMS
// ---- with a transform -------------------------------------------------------
// Shapes are given in local pixels (before the transform). The pixel is
// mapped back to local pixels, and each edge of the shape is seen from the
// pixel as a half plane, so edges are as sharp as without a transform.

// Device to local pixels at this pixel (a b c d): how the local position
// changes from one pixel to the next. Set by `to_local`.
vec4 inverse;

// Part of the pixel inside a half plane given in local pixels: `n` is its
// unit normal there and `inside` the distance to the edge, positive inside.
float local_half_plane(vec2 n, float inside) {
    // the same half plane in device pixels
    vec2 g = vec2(dot(inverse.xy, n), dot(inverse.zw, n));
    float len = length(g);
    return half_plane_coverage(abs(g) / len, inside / len);
}

// Part of the pixel between two parallel edges `half_size` away from the
// center line. `d` is the signed distance from the center line along `n`.
float local_slab(vec2 n, float half_size, float d) {
    return max(local_half_plane(n, half_size - d) + local_half_plane(n, half_size + d) - 1.0, 0.0);
}

// Part of the pixel inside a rounded rectangle. `q` is the pixel center in
// local pixels. Exact on edges, very close in corners.
float local_round_coverage(vec2 q, vec4 r, float radius) {
    vec2 half_size = (r.zw - r.xy) * 0.5;
    vec2 d = q - (r.xy + r.zw) * 0.5;
    float whole = local_slab(vec2(1.0, 0.0), half_size.x, d.x) * local_slab(vec2(0.0, 1.0), half_size.y, d.y);
    vec2 c = abs(d) - half_size + radius; // relative to the center of the nearest corner circle
    if (radius <= 0.0 || c.x <= 0.0 || c.y <= 0.0) {
        return whole;
    }
    float dist = length(c);
    return min(whole, local_half_plane(c / dist * sign(d), radius - dist));
}

// A sprite read at a local position with bilinear filtering. Texels outside
// the sprite count as empty, so neighbors in the atlas never show.
//
// A tile of a large image shares edges with other tiles (KIND_JOIN_SHIFT).
// Past such an edge the atlas holds one more texel, the next tile's, and
// the filter reads it. A pixel on the edge is drawn by the one tile its
// center is in. So the tiles join with no seam.
vec4 filtered(sampler2D page, vec2 q) {
    uint join = v_kind >> KIND_JOIN_SHIFT;
    ivec4 joined = ivec4(join & 1u, (join >> 1u) & 1u, (join >> 2u) & 1u, (join >> 3u) & 1u); // left top right bottom
    if ((joined.x != 0 && q.x < v_rect.x) || (joined.y != 0 && q.y < v_rect.y) || (joined.z != 0 && q.x >= v_rect.z) || (joined.w != 0 && q.y >= v_rect.w)) {
        return vec4(0.0);
    }
    vec2 f = q - v_rect.xy - 0.5; // in texels from the sprite's first texel center
    ivec2 base = ivec2(floor(f));
    vec2 w = f - floor(f);
    ivec2 size = ivec2(v_rect.zw - v_rect.xy);
    ivec2 origin = v_texel + ivec2(v_rect.xy);
    vec4 sum = vec4(0.0);
    for (int i = 0; i < 4; i++) {
        ivec2 o = ivec2(i & 1, i >> 1);
        ivec2 t = base + o;
        if (all(greaterThanEqual(t, -joined.xy)) && all(lessThan(t, size + joined.zw))) {
            vec2 k = mix(1.0 - w, w, vec2(o));
            sum += texelFetch(page, origin + t, 0) * (k.x * k.y);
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
vec2 perspective_to_local(vec2 p, Clip clip) {
    vec3 c0 = vec3(clip.transform.xy, clip.round_rest.z);
    vec3 c1 = vec3(clip.transform.zw, clip.round_rest.w);
    vec3 c2 = vec3(clip.rest.xy, clip.rest.w);
    vec3 r0 = cross(c1, c2);
    vec3 r1 = cross(c2, c0);
    vec3 r2 = cross(c0, c1);
    vec3 at = vec3(p, 1.0);
    float w = dot(r2, at);
    vec2 q = vec2(dot(r0, at), dot(r1, at)) / w;
    inverse = vec4(r0.x - q.x * r2.x, r1.x - q.y * r2.x, r0.y - q.x * r2.y, r1.y - q.y * r2.y) / w;
    return q;
}

// The pixel center `p` in the local pixels of the group `clip`. Sets `inverse`.
vec2 to_local(vec2 p, Clip clip) {
    if (clip.round_rest.zw != vec2(0.0)) {
        return perspective_to_local(p, clip);
    }
    vec2 ax = clip.transform.xy; // where the local x and y axes go
    vec2 ay = clip.transform.zw;
    inverse = vec4(ay.y, -ax.y, -ay.x, ax.x) / (ax.x * ay.y - ax.y * ay.x);
    vec2 d = p - clip.rest.xy;
    return inverse.xy * d.x + inverse.zw * d.y;
}

// The part of the pixel that the clips of a group with a transform leave.
// `q` is the pixel center in local pixels (`to_local`). Changes `inverse`.
float transformed_clip(vec2 p, vec2 q, Clip clip) {
    float inside = local_round_coverage(q, clip.local, 0.0);
    // The rounded clip is in the pixels it was pushed in. A transform pushed
    // after it does not change them: look at the clip from there, so its
    // corners stay round at any angle.
    vec4 space = clip.round_space;
    vec2 seen_from = p;
    float radius = v_clip_radius;
    if (radius < 0.0) {
        // The clip was pushed inside a transform with perspective: its
        // pixels are reached from the local ones (see `Clip::radius`).
        seen_from = q;
        radius = -radius;
        inverse = vec4(space.xy * inverse.x + space.zw * inverse.y, space.xy * inverse.z + space.zw * inverse.w);
    } else {
        inverse = space;
    }
    vec2 in_round = space.xy * seen_from.x + space.zw * seen_from.y + clip.round_rest.xy;
    inside = min(inside, local_round_coverage(in_round, v_clip_round, radius));
    return min(inside, box_coverage(p, v_clip_bounds));
}

vec4 transformed(vec2 p) {
    uint kind = v_kind & 0xFFu;
    Clip clip = clips[v_kind >> CLIP_SHIFT];
    vec2 q = to_local(p, clip); // the pixel center in local pixels
    vec4 color;
    if ((v_kind & KIND_LOCAL) == 0u) {
        // a sprite drawn for this transform: device pixels, as without one
        if (kind == KIND_MASK) {
            color = v_color0 * text_coverage(texelFetch(u_mask, ivec2(p) + v_texel, 0).r, v_shape.x);
        } else if (kind == KIND_TARGET) {
            color = target_color(p, vec2(1.0, 0.0), vec2(0.0, 1.0));
        } else {
            color = texelFetch(u_color, ivec2(p) + v_texel, 0) * v_color0;
        }
    } else if (kind == KIND_RECT) {
        float radius = v_shape.x;
        float width = v_shape.y;
        float outer = local_round_coverage(q, v_rect, radius);
        float inner = outer;
        if (width > 0.0) {
            inner = local_round_coverage(q, vec4(v_rect.xy + width, v_rect.zw - width), max(radius - width, 0.0));
        }
        float t = clamp((q.y - v_rect.y) / (v_rect.w - v_rect.y), 0.0, 1.0);
        color = border_over_fill(mix(v_color0, v_color1, t), v_border, outer, inner);
    } else if (kind == KIND_MASK) {
        color = v_color0 * text_coverage(filtered(u_mask, q).r, v_shape.x);
    } else if (kind == KIND_SHADOW) {
        float sigma = v_shape.y;
        float reach = 3.0 * sigma + 1.0;
        vec4 shadow_box = v_rect + vec4(reach, reach, -reach, -reach);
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

// 1 when the pixel is part of its group, 0 when the group's cut takes it
// away (a plane of a 3D space drawn in parts: rf-render/src/bsp.rs). The
// entry `cut.x` holds four lines of device pixels (a b c: the kept side is
// a x + b y + c >= 0) in `bounds`, `round_rect`, `local` and `transform`.
// The middle of the pixel is in or out. Two parts of one plane have the
// same line with opposite signs, so they meet with no gap.
float cut_keeps(vec2 p) {
    if ((v_kind & KIND_TRANSFORMED) == 0u) {
        return 1.0;
    }
    Clip clip = clips[v_kind >> CLIP_SHIFT];
    if (clip.cut.x == 0.0) {
        return 1.0;
    }
    Clip lines = clips[uint(clip.cut.x)];
    vec3 at = vec3(p, 1.0);
    float side = min(min(dot(lines.bounds.xyz, at), dot(lines.round_rect.xyz, at)), min(dot(lines.local.xyz, at), dot(lines.transform.xyz, at)));
    return side >= 0.0 ? 1.0 : 0.0;
}

#endif

#ifdef EFFECTS
// ---- effect instances ---------------------------------------------------------
// The steps of rf-render/src/effect_cpu.rs, one pass each. A pool texture is
// read texel by texel (texelFetch), and by the blur also with the bilinear
// filtering of its sampler (textureLod) where that gives the same sum.

const uint FLAG_BLEND_MASK = 0xFu; // the blend mode (with FLAG_BACKDROP)
const uint FLAG_MATRIX = 0x10u;    // the next clip table entry is a colour matrix
const uint FLAG_MASK = 0x20u;      // the alpha of u_mask multiplies the result
const uint FLAG_BACKDROP = 0x40u;  // u_mask is a copy of what is below: blend onto it
const uint FLAG_REPLACE = 0x80u;   // u_mask is a copy of what is below: replace it under the shape
const uint FLAG_CLAMP = 0x100u;    // outside the texels that count: the nearest one (else transparent)
const uint FLAG_DEVICE = 0x200u;   // read u_color by device pixel, also inside a transform
const uint FLAG_RADII = 0x400u;    // the shape has a radius per corner: across in rest, down in round_space
const uint FLAG_OPERATOR = 0x800u; // with FLAG_BACKDROP: the low four bits are a Porter-Duff operator
const uint FLAG_DOWN = 1u;         // KIND_BLUR: down (else across)

#endif

#ifdef POOL
// ---- pool textures and colors (EFFECTS and FILTERS) ---------------------------
// The texel `t` of a picture in a pool texture. `texels` (x0 y0 x1 y1) are
// the ones that count. `origin`: where the picture's texel (0, 0) is in the
// texture (a picture can be a part of a texture: a sheet of small layers,
// or the part of a large layer that can show).
vec4 pool_texel(sampler2D page, ivec2 t, ivec4 texels, bool clamp_edge, ivec2 origin) {
    ivec2 inside = clamp(t, texels.xy, texels.zw - 1);
    if (!clamp_edge && inside != t) {
        return vec4(0.0);
    }
    return texelFetch(page, inside + origin, 0);
}

// A pool texture at `at` (texels; whole numbers are texel corners) with
// bilinear filtering.
vec4 pool_color(sampler2D page, vec2 at, vec4 texels, bool clamp_edge, ivec2 origin) {
    vec2 f = at - 0.5;
    ivec2 base = ivec2(floor(f));
    vec2 w = f - floor(f);
    ivec4 count = ivec4(texels);
    vec4 top = mix(pool_texel(page, base, count, clamp_edge, origin), pool_texel(page, base + ivec2(1, 0), count, clamp_edge, origin), w.x);
    vec4 bottom = mix(pool_texel(page, base + ivec2(0, 1), count, clamp_edge, origin), pool_texel(page, base + ivec2(1, 1), count, clamp_edge, origin), w.x);
    return mix(top, bottom, w.y);
}

// A colour matrix on a premultiplied color: `m` holds four rows of factors
// (bounds, round, local, transform) and the four constants (rest).
vec4 color_matrix(vec4 c, Clip m) {
    vec4 s = vec4(c.a > 0.0 ? min(c.rgb / c.a, 1.0) : vec3(0.0), c.a);
    vec4 o = clamp(vec4(dot(m.bounds, s), dot(m.round_rect, s), dot(m.local, s), dot(m.transform, s)) + m.rest, 0.0, 1.0);
    return vec4(o.rgb * o.a, o.a);
}

// The blend function B(cb, cs) of the separable blend modes (W3C
// Compositing and Blending). `cb` is the color below.
vec3 hard_light(vec3 cb, vec3 cs) {
    vec3 screen = cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0);
    return mix(screen, cb * 2.0 * cs, step(cs, vec3(0.5)));
}
// The non-separable modes (hue, saturation, color, luminosity) work on
// the luminosity and the saturation of whole colors.
float color_lum(vec3 c) {
    return 0.3 * c.x + 0.59 * c.y + 0.11 * c.z;
}
float color_sat(vec3 c) {
    return max(c.x, max(c.y, c.z)) - min(c.x, min(c.y, c.z));
}
// `c` moved to the luminosity `l`, cut back into 0..1 along the line to its gray.
vec3 set_lum(vec3 c, float l) {
    vec3 o = c + (l - color_lum(c));
    float m = color_lum(o);
    float n = min(o.x, min(o.y, o.z));
    float x = max(o.x, max(o.y, o.z));
    if (n < 0.0 && m - n > 1e-6) {
        o = m + (o - m) * m / (m - n);
    }
    if (x > 1.0 && x - m > 1e-6) {
        o = m + (o - m) * (1.0 - m) / (x - m);
    }
    return o;
}
// `c` with the saturation `s`: its largest channel becomes `s`, its smallest 0.
vec3 set_sat(vec3 c, float s) {
    float n = min(c.x, min(c.y, c.z));
    float x = max(c.x, max(c.y, c.z));
    if (x <= n) {
        return vec3(0.0);
    }
    return (c - n) * s / (x - n);
}
vec3 blend_function(uint mode, vec3 cb, vec3 cs) {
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
        vec3 dodge = min(cb / max(1.0 - cs, 1e-6), 1.0);
        return mix(mix(dodge, vec3(1.0), step(1.0, cs)), vec3(0.0), step(cb, vec3(0.0)));
    } else if (mode == 7u) { // color-burn
        vec3 burn = 1.0 - min((1.0 - cb) / max(cs, 1e-6), 1.0);
        return mix(mix(burn, vec3(0.0), step(cs, vec3(0.0))), vec3(1.0), step(1.0, cb));
    } else if (mode == 8u) { // hard-light
        return hard_light(cb, cs);
    } else if (mode == 9u) { // soft-light
        vec3 d = mix(sqrt(cb), ((16.0 * cb - 12.0) * cb + 4.0) * cb, step(cb, vec3(0.25)));
        return mix(cb + (2.0 * cs - 1.0) * (d - cb), cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb), step(cs, vec3(0.5)));
    } else if (mode == 10u) { // difference
        return abs(cb - cs);
    } else if (mode == 11u) { // exclusion
        return cb + cs - 2.0 * cb * cs;
    } else if (mode == 12u) { // hue
        return set_lum(set_sat(cs, color_sat(cb)), color_lum(cb));
    } else if (mode == 13u) { // saturation
        return set_lum(set_sat(cb, color_sat(cs)), color_lum(cb));
    } else if (mode == 14u) { // color
        return set_lum(cs, color_lum(cb));
    } else if (mode == 15u) { // luminosity
        return set_lum(cb, color_lum(cs));
    }
    return cs;
}

// A Porter-Duff operator on premultiplied colors: 0 plus-lighter,
// 1 source-in, 2 source-out, 3 xor.
vec4 operate(uint op, vec4 src, vec4 dst) {
    if (op == 0u) {
        return min(src + dst, vec4(1.0));
    } else if (op == 1u) {
        return src * dst.a;
    } else if (op == 2u) {
        return src * (1.0 - dst.a);
    }
    return src * (1.0 - dst.a) + dst * (1.0 - src.a);
}

// Premultiplied `src` blended onto premultiplied `dst`:
// co = cs (1 - ab) + cb (1 - as) + as ab B(Cb, Cs), ao = as + ab - as ab.
vec4 blend_onto(uint mode, vec4 src, vec4 dst) {
    vec3 cs = src.a > 0.0 ? min(src.rgb / src.a, 1.0) : vec3(0.0);
    vec3 cb = dst.a > 0.0 ? min(dst.rgb / dst.a, 1.0) : vec3(0.0);
    vec3 color = src.rgb * (1.0 - dst.a) + dst.rgb * (1.0 - src.a) + src.a * dst.a * blend_function(mode, cb, cs);
    return vec4(color, src.a + dst.a - src.a * dst.a);
}

#endif

#ifdef EFFECTS
// One pass of the Gaussian: taps at whole texels, weights that sum to 1.
// Where all taps are inside the texels that count, two neighbour taps are
// one read with the bilinear filtering of the sampler, at the place
// between them that gives each its weight: about half the reads. Near the
// edge each tap is read alone. `texel_size` is one over the texture's size.
vec4 blur_pass(ivec2 texel, uint flags, vec2 texel_size) {
    float sigma = v_shape.x;
    int reach = int(ceil(3.0 * sigma));
    ivec2 dir = (flags & FLAG_DOWN) != 0u ? ivec2(0, 1) : ivec2(1, 0);
    float k = -1.0 / (2.0 * sigma * sigma);
    vec4 sum = vec4(0.0);
    float total = 0.0;
    vec2 far = vec2(dir) * float(reach + 1);
    if (all(greaterThanEqual(vec2(texel) - far, v_rect.xy)) && all(lessThan(vec2(texel) + far, v_rect.zw))) {
        vec2 center = vec2(texel) + 0.5;
        sum = texelFetch(u_color, texel, 0);
        total = 1.0;
        for (int i = 1; i <= reach; i += 2) {
            float a = exp(float(i * i) * k);
            float b = i < reach ? exp(float((i + 1) * (i + 1)) * k) : 0.0;
            vec2 shift = vec2(dir) * (float(i) + b / (a + b));
            sum += (textureLod(u_color, (center + shift) * texel_size, 0.0) + textureLod(u_color, (center - shift) * texel_size, 0.0)) * (a + b);
            total += 2.0 * (a + b);
        }
        return sum / total;
    }
    ivec4 texels = ivec4(v_rect);
    bool clamp_edge = (flags & FLAG_CLAMP) != 0u;
    for (int i = -reach; i <= reach; i++) {
        float weight = exp(float(i * i) * k);
        sum += pool_texel(u_color, texel + dir * i, texels, clamp_edge, ivec2(0)) * weight;
        total += weight;
    }
    return sum / total;
}

// ---- styled boxes and box shadows ---------------------------------------------
// A box with a radius per corner (quarter ellipses), a gradient fill and a
// border per side, and a box shadow with such corners. The numbers are in
// the clip table (see rf-render/src/gpu/boxes.rs); the shapes are the ones
// of rf-render/src/styled.rs.

const uint KIND_BOX = 8u;         // a box with a radius per corner, a gradient, a border per side
const uint KIND_BOX_SHADOW = 9u;  // a box shadow with a radius per corner, outside or inside
const uint BOX_FILL_MASK = 3u;    // 0: v_color0, 1: linear gradient, 2: radial gradient
const uint BOX_REPEAT = 4u;       // the gradient repeats
const uint BOX_SIDE_COLORS = 8u;  // the next entry has a color per side (else v_border)
const uint BOX_PATTERN = 16u;     // a side is dashed or dotted
const uint BOX_BORDER = 32u;      // there is a border
const uint SHADOW_INSIDE = 1u;    // an inset shadow: only inside the cut box
const uint SHADOW_OUTSIDE = 2u;   // nothing under the cut box

// The pixel center in the pixels of the instance's shape. Sets `inverse`.
vec2 box_space(vec2 p) {
    if ((v_kind & KIND_LOCAL) != 0u) {
        return to_local(p, clips[v_kind >> CLIP_SHIFT]);
    }
    inverse = vec4(1.0, 0.0, 0.0, 1.0);
    return p;
}

// The part of the pixel the clips leave. Call it last: it changes `inverse`.
float box_clip(vec2 p, vec2 q) {
    if ((v_kind & KIND_LOCAL) != 0u) {
        return transformed_clip(p, q, clips[v_kind >> CLIP_SHIFT]);
    }
    return min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
}

// Part of the pixel inside a box whose corners are quarter ellipses. `rx`
// and `ry` are the radii across and down: top left, top right, bottom
// right, bottom left. Exact on the straight edges, very close on the curves.
float radii_coverage(vec2 q, vec4 r, vec4 rx, vec4 ry) {
    vec2 half_size = (r.zw - r.xy) * 0.5;
    if (half_size.x <= 0.0 || half_size.y <= 0.0) {
        return 0.0;
    }
    vec2 d = q - (r.xy + r.zw) * 0.5;
    float whole = local_slab(vec2(1.0, 0.0), half_size.x, d.x) * local_slab(vec2(0.0, 1.0), half_size.y, d.y);
    for (int i = 0; i < 4; i++) {
        vec2 rad = vec2(rx[i], ry[i]);
        // which way the corner points, and the pixel seen from the center of its ellipse
        vec2 dir = vec2((i == 1 || i == 2) ? 1.0 : -1.0, i >= 2 ? 1.0 : -1.0);
        vec2 corner = vec2(dir.x > 0.0 ? r.z : r.x, dir.y > 0.0 ? r.w : r.y);
        vec2 c = (q - corner) * dir + rad;
        if (rad.x > 0.0 && rad.y > 0.0 && c.x > 0.0 && c.y > 0.0) {
            vec2 k = c / rad; // on the unit circle when the pixel is on the ellipse
            vec2 g = k / rad;
            float len = length(k);
            float dist = (len - 1.0) * len / length(g); // to the ellipse, positive outside
            return min(whole, local_half_plane(normalize(g) * dir, -dist));
        }
    }
    return whole;
}

// The premultiplied color of stop `i` of a gradient. Five stops sit in
// each clip table entry from `base` on.
vec4 box_stop(uint base, int i) {
    Clip s = clips[base + uint(i / 5)];
    int k = i - (i / 5) * 5;
    return k == 0 ? s.bounds : (k == 1 ? s.round_rect : (k == 2 ? s.local : (k == 3 ? s.transform : s.round_space)));
}

// The position of stop `i` of a gradient.
float box_stop_at(uint base, int i) {
    Clip s = clips[base + uint(i / 5)];
    int k = i - (i / 5) * 5;
    return k == 4 ? s.round_rest.x : s.rest[k];
}

// The fill of a box at `q`: premultiplied. `e` is the box's first entry
// and `base` the entry of its first stops.
vec4 box_fill(vec2 q, Clip e, uint base, uint flags) {
    uint kind = flags & BOX_FILL_MASK;
    if (kind == 0u) {
        return v_color0;
    }
    float t;
    if (kind == 1u) {
        vec2 along = e.rest.zw - e.rest.xy; // from the first point to the second
        t = dot(q - e.rest.xy, along) / max(dot(along, along), 1e-12);
    } else {
        t = length((q - e.rest.xy) / max(e.rest.zw, vec2(1e-6)));
    }
    int count = int(e.round_rest.x);
    float o0 = box_stop_at(base, 0);
    vec4 c0 = box_stop(base, 0);
    if ((flags & BOX_REPEAT) != 0u) {
        float span = box_stop_at(base, count - 1) - o0;
        if (span > 0.0) {
            t = o0 + (t - o0) - span * floor((t - o0) / span);
        }
    }
    if (t <= o0) {
        return c0;
    }
    for (int i = 1; i < 20; i++) {
        if (i >= count) {
            break;
        }
        float o1 = box_stop_at(base, i);
        vec4 c1 = box_stop(base, i);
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
float side_pattern(int side, float style, vec2 q, vec4 r, float width) {
    bool across = side == 0 || side == 2;
    float along = across ? q.x - r.x : q.y - r.y;
    float len = across ? r.z - r.x : r.w - r.y;
    float deep = side == 0 ? q.y - r.y : (side == 1 ? r.z - q.x : (side == 2 ? r.w - q.y : q.x - r.x));
    // local pixels per device pixel along the side
    float unit = max(across ? length(inverse.xz) : length(inverse.yw), 1e-6);
    if (style < 1.5) {
        float count = max(floor((len / max(width, 1e-6) + 1.0) / 3.0 + 0.51), 1.0);
        float period = len / (count - 1.0 / 3.0);
        float dash = period * 2.0 / 3.0;
        float m = along - period * floor(along / period);
        return clamp(min(m, dash - m) / unit + 0.5, 0.0, 1.0);
    }
    float count = max(floor(len / (2.0 * max(width, 1e-6)) + 0.51), 1.0);
    float first = count < 2.0 ? len * 0.5 : width * 0.5;
    float dot_step = count < 2.0 ? max(len, 1.0) : (len - width) / (count - 1.0);
    float i = clamp(floor((along - first) / dot_step + 0.5), 0.0, count - 1.0);
    float dist = length(vec2(along - (first + i * dot_step), deep - width * 0.5));
    return clamp((width * 0.5 - dist) / unit + 0.5, 0.0, 1.0);
}

// The border of a box at `q`, before the ring's shape cuts it:
// premultiplied. The side a pixel belongs to is the one it is least deep
// in, counted in widths of each side, so two sides meet on the line from
// the outer corner to the inner corner. `w`: the widths, top right bottom left.
vec4 box_border(vec2 q, vec4 r, vec4 w, Clip e, uint index, uint flags) {
    if ((flags & (BOX_SIDE_COLORS | BOX_PATTERN)) == 0u) {
        return v_border;
    }
    vec4 depth = vec4(q.y - r.y, r.z - q.x, r.w - q.y, q.x - r.x);
    int first = 0;
    int second = 0;
    float s1 = 1e9;
    float s2 = 1e9;
    for (int i = 0; i < 4; i++) {
        float s = w[i] > 0.0 ? depth[i] / w[i] : 1e9;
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
    vec4 result = vec4(0.0);
    // the nearest side, and a little of the next one on the pixels of the join
    float unit = max(0.5 * (length(inverse.xz) + length(inverse.yw)), 1e-6);
    float share = 1.0;
    if (s2 < 1e8) {
        float slope = sqrt(1.0 / (w[first] * w[first]) + 1.0 / (w[second] * w[second]));
        share = clamp(0.5 + (s2 - s1) / slope / unit, 0.0, 1.0);
    }
    for (int n = 0; n < 2; n++) {
        int side = n == 0 ? first : second;
        float part = n == 0 ? share : 1.0 - share;
        if (part <= 0.0) {
            continue;
        }
        vec4 color = v_border;
        if ((flags & BOX_SIDE_COLORS) != 0u) {
            Clip colors = clips[index + 1u];
            color = side == 0 ? colors.bounds : (side == 1 ? colors.round_rect : (side == 2 ? colors.local : colors.transform));
        }
        float style = e.round_space[side];
        if (style > 0.5) {
            color *= side_pattern(side, style, q, r, w[side]);
        }
        result += color * part;
    }
    return result;
}

// A styled box (KIND_BOX): the fill, and the border over it.
vec4 styled_box(vec2 p, uint flags) {
    uint index = uint(v_texel.x);
    Clip e = clips[index];
    vec2 q = box_space(p);
    vec4 r = e.bounds;
    float outer = radii_coverage(q, r, e.round_rect, e.local);
    uint base = index + ((flags & BOX_SIDE_COLORS) != 0u ? 2u : 1u);
    vec4 fill = box_fill(q, e, base, flags);
    vec4 color = fill * outer;
    if ((flags & BOX_BORDER) != 0u) {
        vec4 w = e.transform;
        vec4 inside = vec4(r.xy + w.wx, r.zw - w.yz);
        float inner = min(outer, radii_coverage(q, inside, max(e.round_rect - w.wyyw, 0.0), max(e.local - w.xxzz, 0.0)));
        color = border_over_fill(fill, box_border(q, r, w, e, index, flags), outer, inner);
    }
    return color * box_clip(p, q);
}

// How far a blurred box reaches to one side in the row `top` below its top
// edge and `bottom` above its bottom edge. `above` and `below` are the
// radii (across, down) of that side's upper and lower corner.
float radii_reach(float top, float bottom, float half_width, vec2 above, vec2 below) {
    vec2 rad = vec2(0.0);
    float into = 0.0;
    if (above.x > 0.0 && above.y > 0.0 && top < above.y) {
        rad = above;
        into = top;
    } else if (below.x > 0.0 && below.y > 0.0 && bottom < below.y) {
        rad = below;
        into = bottom;
    } else {
        return half_width;
    }
    float delta = (rad.y - into) / rad.y;
    return half_width - rad.x + rad.x * sqrt(max(1.0 - delta * delta, 0.0));
}

// One row of a blurred box with a radius per corner: `y` is the row's
// height from the middle, `x` where it is seen from.
float radii_shadow_row(float x, float y, float sigma, vec2 half_size, vec4 rx, vec4 ry) {
    float top = half_size.y + y;
    float bottom = half_size.y - y;
    float left = radii_reach(top, bottom, half_size.x, vec2(rx.x, ry.x), vec2(rx.w, ry.w));
    float right = radii_reach(top, bottom, half_size.x, vec2(rx.y, ry.y), vec2(rx.z, ry.z));
    float k = 0.70710678 / sigma;
    return 0.5 * erf1((x + left) * k) - 0.5 * erf1((x - right) * k);
}

// How dark the blurred box `r` is at `q` (the method of `shadow_alpha`).
float radii_shadow(vec2 q, vec4 r, vec4 rx, vec4 ry, float sigma) {
    if (sigma < 0.01) {
        return radii_coverage(q, r, rx, ry);
    }
    vec2 half_size = (r.zw - r.xy) * 0.5;
    if (half_size.x <= 0.0 || half_size.y <= 0.0) {
        return 0.0;
    }
    vec2 d = q - (r.xy + r.zw) * 0.5;
    float low = d.y - half_size.y, high = d.y + half_size.y;
    float start = clamp(-3.0 * sigma, low, high);
    float end = clamp(3.0 * sigma, low, high);
    float row_step = (end - start) / 4.0;
    float t = start + row_step * 0.5;
    float value = 0.0;
    for (int i = 0; i < 4; i++) {
        value += radii_shadow_row(d.x, d.y - t, sigma, half_size, rx, ry) * gaussian(t, sigma) * row_step;
        t += row_step;
    }
    return clamp(value, 0.0, 1.0);
}

// A box shadow (KIND_BOX_SHADOW): the blurred shape, or what is not in it
// (an inset shadow), with the cut box left out or kept.
vec4 box_shadow(vec2 p, uint flags) {
    Clip e = clips[uint(v_texel.x)];
    vec2 q = box_space(p);
    float alpha = radii_shadow(q, e.bounds, e.round_rect, e.local, e.round_rest.x);
    if ((flags & (SHADOW_INSIDE | SHADOW_OUTSIDE)) != 0u) {
        float cut = radii_coverage(q, e.transform, e.rest, e.round_space);
        alpha = (flags & SHADOW_INSIDE) != 0u ? (1.0 - alpha) * cut : alpha * (1.0 - cut);
    }
    return v_color0 * (alpha * box_clip(p, q));
}

// ---- lines (KIND_LINE) ------------------------------------------------------
// A piece of a stroke from `a` to `b` with its neighbors: the same math as
// rf-render/src/lines.rs (`coverage`), which is the reference for it.

const uint KIND_LINE = 10u;

// Distance from `p` to the segment `a b`.
float segment_distance(vec2 p, vec2 a, vec2 b) {
    vec2 ab = b - a;
    vec2 ap = p - a;
    float l2 = dot(ab, ab);
    float t = l2 > 0.0 ? clamp(dot(ap, ab) / l2, 0.0, 1.0) : 0.0;
    return length(ap - ab * t);
}

// Signed distance to the strip of half width `hw` along a piece of length
// `l`, at `along` and `across`. `lo` and `hi`: how far the strip reaches
// before the start and after the end, or negative where it does not end
// (a join).
float strip_distance(float along, float across, float l, float hw, float lo, float hi) {
    float before = lo >= 0.0 ? -along - lo : -1e9;
    float after = hi >= 0.0 ? along - l - hi : -1e9;
    vec2 e = vec2(max(before, after), across - hw);
    return length(max(e, vec2(0.0))) + min(max(e.x, e.y), 0.0);
}

vec2 line_dir(vec2 a, vec2 b) {
    vec2 ab = b - a;
    float l = length(ab);
    return l > 0.0 ? ab / l : vec2(1.0, 0.0);
}

// The normal of the line that splits two pieces at a join (directions `u`
// in and `v` out). Its positive side is the side of the piece after it.
vec2 split_normal(vec2 u, vec2 v) {
    vec2 m = u + v;
    float l = length(m);
    return l < 1e-6 ? vec2(-u.y, u.x) : m / l;
}

// The corner of a miter or bevel join at `j` from `u` (in) to `v` (out),
// cut from `d`: the line across the tip of the miter, or across the bevel
// (also for a miter longer than the limit). `at_end`: the join is at the
// end of the piece (else at its start).
float join_cut(float d, vec2 p, vec2 j, vec2 u, vec2 v, float hw, uint join, float limit, bool at_end) {
    vec2 q = p - j;
    float c = u.x * v.y - u.y * v.x;
    float cut;
    if (abs(c) < 1e-6) {
        if (dot(u, v) > 0.0) {
            return d;
        }
        // turned back: the strip ends at the join
        cut = at_end ? dot(q, u) : -dot(q, v);
    } else {
        float s = c > 0.0 ? 1.0 : -1.0;
        vec2 nu = vec2(u.y * s, -u.x * s);
        vec2 nv = vec2(v.y * s, -v.x * s);
        vec2 m = line_dir(vec2(0.0), nu + nv);
        float cos_half = dot(m, nu);
        cut = dot(q, m) - hw * cos_half;
        if (join == 1u && cos_half * limit >= 1.0) {
            cut = dot(q, m) - hw / cos_half;
        }
    }
    // outside both: the distance to their corner
    return length(max(vec2(d, cut), vec2(0.0))) + min(max(d, cut), 0.0);
}

// How a strip goes past the line that splits a join (see lines.rs, `past`):
// `split` is how far the pixel is past it, `other` its distance to the strip
// on the other side. Up to a pixel past, inside that strip too: no seam.
float past_split(float split, float other) {
    return split <= 0.0 ? split - 1.0 : max(split - 1.0, other);
}

// Signed distance to one piece `a b` with miter or bevel joins: the strip,
// reaching `lo` before `a` (negative: a join there, coming in along `u`)
// and `hi` after `b` (negative: a join there, going on along `v`). At a
// join the strip goes on to the line that splits the join and a pixel
// further (so the two sides overlap and no seam shows), and the corner is cut.
float piece_distance(vec2 p, vec2 a, vec2 b, float hw, float lo, float hi, vec2 u, vec2 v, uint join, float limit) {
    vec2 dir = line_dir(a, b);
    vec2 q = p - a;
    float d = strip_distance(dot(q, dir), abs(dir.x * q.y - dir.y * q.x), length(b - a), hw, lo, hi);
    if (lo < 0.0) {
        d = max(d, past_split(-dot(q, split_normal(u, dir)), abs(u.x * q.y - u.y * q.x) - hw));
        d = join_cut(d, p, a, u, dir, hw, join, limit, false);
    }
    if (hi < 0.0) {
        vec2 r = p - b;
        d = max(d, past_split(dot(r, split_normal(dir, v)), abs(v.x * r.y - v.y * r.x) - hw));
        d = join_cut(d, p, b, dir, v, hw, join, limit, true);
    }
    return d;
}

// The part of the pixel at `p` the piece draws: 0 where a neighbor draws
// it. The nearest center line draws the pixel (on a tie the later piece).
// Round joins: the shape is the distance to that center line. Miter and
// bevel: the nearest of the piece and its two neighbors, each a strip up
// to the line that halves the angle of its join, cut across the corner.
// Add to `c` (the coverage from the nearest edge) what the edge of the
// neighbor `a b` covers, at distance `d` from its center line, where the
// pixel is beside the neighbor and the join turns enough that the two edges
// are apart: an inner corner (lines.rs, `inner_corner`).
float inner_corner(float c, vec2 p, vec2 a, vec2 b, vec2 dir, float hw, float d) {
    vec2 ab = b - a;
    float l2 = dot(ab, ab);
    float t = l2 > 0.0 ? dot(p - a, ab) / l2 : 0.0;
    vec2 n = line_dir(a, b);
    float turn = abs(n.x * dir.y - n.y * dir.x);
    float w = clamp((turn - 0.3) / 0.4, 0.0, 1.0);
    if (t > 0.0 && t < 1.0 && w > 0.0) {
        return c + w * clamp(0.5 - (d - hw), 0.0, 1.0) * (1.0 - c);
    }
    return c;
}

float line_coverage(vec2 p, uint f) {
    bool ax = (f & 1u) != 0u;
    bool ay = (f & 2u) != 0u;
    vec2 a = vec2(ax ? v_rect.z : v_rect.x, ay ? v_rect.w : v_rect.y);
    vec2 b = vec2(ax ? v_rect.x : v_rect.z, ay ? v_rect.y : v_rect.w);
    bool has_prev = (f & 4u) != 0u;
    bool has_next = (f & 8u) != 0u;
    vec2 pr = v_color1.xy;
    vec2 nx = v_color1.zw;
    float hw = v_shape.x;
    float limit = v_shape.y;
    uint join = (f >> 4u) & 3u;
    uint start = (f >> 6u) & 3u;
    uint end = (f >> 8u) & 3u;
    float own = segment_distance(p, a, b);
    float before = 1e9;
    if (has_prev) {
        before = segment_distance(p, pr, a);
    }
    float after = 1e9;
    if (has_next) {
        after = segment_distance(p, b, nx);
    }
    if (before < own || after <= own) {
        return 0.0;
    }
    vec2 dir = line_dir(a, b);
    // the ends of the line: butt (0), square (a half width more) or round (a disc)
    float cap0 = start == 2u ? hw : 0.0;
    float cap1 = end == 2u ? hw : 0.0;
    float d;
    if (join == 0u) {
        // pieces with round ends, except at a butt or square cap
        vec2 q = p - a;
        float l = length(b - a);
        float along = dot(q, dir);
        bool round0 = has_prev || start == 1u;
        bool round1 = has_next || end == 1u;
        if (round0 && along < 0.0) {
            d = length(q) - hw;
        } else if (round1 && along > l) {
            d = length(p - b) - hw;
        } else {
            d = strip_distance(along, abs(dir.x * q.y - dir.y * q.x), l, hw, round0 ? -1.0 : cap0, round1 ? -1.0 : cap1);
        }
    } else {
        vec2 u = dir;
        if (has_prev) {
            u = line_dir(pr, a);
        }
        vec2 v = dir;
        if (has_next) {
            v = line_dir(b, nx);
        }
        d = piece_distance(p, a, b, hw, has_prev ? -1.0 : cap0, has_next ? -1.0 : cap1, u, v, join, limit);
        if (!has_prev && start == 1u) {
            d = min(d, length(p - a) - hw);
        }
        if (!has_next && end == 1u) {
            d = min(d, length(p - b) - hw);
        }
        // the neighbors (their far ends as butt ends)
        if (has_prev) {
            d = min(d, piece_distance(p, pr, a, hw, 0.0, -1.0, u, dir, join, limit));
        }
        if (has_next) {
            d = min(d, piece_distance(p, b, nx, hw, -1.0, 0.0, dir, v, join, limit));
        }
    }
    float c = clamp(0.5 - d, 0.0, 1.0);
    // in the inner corner of a join two edges can cross one pixel
    if (has_prev) {
        c = inner_corner(c, p, pr, a, dir, hw, before);
    }
    if (has_next) {
        c = inner_corner(c, p, b, nx, dir, hw, after);
    }
    return c;
}

#endif

#ifdef FILTERS
// ---- SVG filter primitives (KIND_FILTER) --------------------------------------
// (Not inside the EFFECTS part: the parts of the variants do not nest,
// see rf-webgpu's `shaders::cut`.)
// One step of a filter graph: what `filter_graph::run` does on the CPU
// (rf-render/src/filter_graph.rs, `Op`; the passes are made in
// rf-render/src/gpu/graph.rs). The blend is off: the step writes its
// rectangle of a cleared pool texture.
//
// v_texel.x is the clip table entry with the step's parameters:
//   bounds, round_rect: the first input (u_color): from a pixel to its texel
//     (scale x y, offset x y), and the texels its picture holds
//   local, transform: the same for the second input (u_mask)
//   rest, round_space: the pixels of the first and of the second input that count
//   round_rest, cut: numbers of the step
// Longer lists of numbers are in the entries after it. v_texel.y is the
// step and its flags, v_shape holds two more numbers.

const uint KIND_FILTER = 14u;
const uint STEP_MASK = 0xFu;
const uint STEP_COPY = 0u;
const uint STEP_TILE = 1u;
const uint STEP_FLOOD = 2u;
const uint STEP_MATRIX = 3u;
const uint STEP_TRANSFER = 4u;
const uint STEP_COMPOSITE = 5u;
const uint STEP_BLEND = 6u;
const uint STEP_DISPLACE = 7u;
const uint STEP_TURBULENCE = 8u;
const uint STEP_MORPH = 9u;
const uint STEP_CONVOLVE = 10u;
const uint STEP_LIGHT = 11u;
const uint IN0_LINEAR = 0x10u; // the first input: sRGB to linear
const uint IN0_SRGB = 0x20u;   // the first input: linear to sRGB
const uint IN1_LINEAR = 0x40u; // the same for the second input
const uint IN1_SRGB = 0x80u;
const uint IN0_CLAMP = 0x100u; // outside the pixels that count: the nearest one (else transparent)
const uint IN1_CLAMP = 0x200u;
const uint STEP_A = 0x400u;    // morphology: dilate; turbulence: fractal noise; kernel: keep the alpha; light: specular
const uint STEP_B = 0x800u;    // morphology: down; turbulence: stitch the tiles

vec3 srgb_to_linear(vec3 c) {
    return mix(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, step(c, vec3(0.04045)));
}

vec3 linear_to_srgb(vec3 c) {
    return mix(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, c * 12.92, step(c, vec3(0.0031308)));
}

// A premultiplied color in the other color space.
vec4 filter_convert(vec4 c, bool to_lin, bool to_srgb) {
    if ((!to_lin && !to_srgb) || c.a <= 0.0) {
        return c;
    }
    vec3 s = min(c.rgb / c.a, vec3(1.0));
    if (to_lin) {
        s = srgb_to_linear(s);
    } else {
        s = linear_to_srgb(s);
    }
    return vec4(s * c.a, c.a);
}

// The straight color of a premultiplied one.
vec4 filter_straight(vec4 c) {
    return vec4(c.a > 0.0 ? min(c.rgb / c.a, vec3(1.0)) : vec3(0.0), c.a);
}

// The first input at the point `q` of the step's picture (pixel centers
// are at .5), with bilinear filtering.
vec4 filter_first(vec2 q, Clip e, uint flags) {
    vec4 r = e.rest;
    bool clamp_edge = (flags & IN0_CLAMP) != 0u;
    vec2 at = q;
    if (clamp_edge) {
        at = clamp(q, r.xy + 0.5, max(r.zw - 0.5, r.xy + 0.5));
    } else if (q.x < r.x || q.y < r.y || q.x >= r.z || q.y >= r.w) {
        return vec4(0.0);
    }
    return filter_convert(pool_color(u_color, at * e.bounds.xy + e.bounds.zw, e.round_rect, clamp_edge, ivec2(0)), (flags & IN0_LINEAR) != 0u, (flags & IN0_SRGB) != 0u);
}

// The second input at `q`.
vec4 filter_second(vec2 q, Clip e, uint flags) {
    vec4 r = e.round_space;
    bool clamp_edge = (flags & IN1_CLAMP) != 0u;
    vec2 at = q;
    if (clamp_edge) {
        at = clamp(q, r.xy + 0.5, max(r.zw - 0.5, r.xy + 0.5));
    } else if (q.x < r.x || q.y < r.y || q.x >= r.z || q.y >= r.w) {
        return vec4(0.0);
    }
    return filter_convert(pool_color(u_mask, at * e.local.xy + e.local.zw, e.transform, clamp_edge, ivec2(0)), (flags & IN1_LINEAR) != 0u, (flags & IN1_SRGB) != 0u);
}

float filter_pick(vec4 v, uint i) {
    return i == 0u ? v.x : (i == 1u ? v.y : (i == 2u ? v.z : v.w));
}

// One of the eight `vec4` of a clip table entry.
vec4 filter_row(Clip c, uint row) {
    if (row == 0u) {
        return c.bounds;
    } else if (row == 1u) {
        return c.round_rect;
    } else if (row == 2u) {
        return c.local;
    } else if (row == 3u) {
        return c.transform;
    } else if (row == 4u) {
        return c.rest;
    } else if (row == 5u) {
        return c.round_space;
    } else if (row == 6u) {
        return c.round_rest;
    }
    return c.cut;
}

// Number `k` of a list of numbers that starts at the entry `first`
// (32 numbers in an entry).
float filter_number(uint first, uint k) {
    return filter_pick(filter_row(clips[first + (k >> 5u)], (k >> 2u) & 7u), k & 3u);
}

// One function of a component transfer. The entry holds: the kind
// (1 table, 2 discrete, 3 linear, 4 gamma), three numbers, then the table.
float filter_transfer(float c, uint entry) {
    vec4 t = clips[entry].bounds;
    if (t.x == 1.0) {
        float pos = c * (t.y - 1.0);
        float k = max(min(floor(pos), t.y - 2.0), 0.0);
        return mix(filter_number(entry, 4u + uint(k)), filter_number(entry, 5u + uint(k)), pos - k);
    } else if (t.x == 2.0) {
        return filter_number(entry, 4u + uint(max(min(floor(c * t.y), t.y - 1.0), 0.0)));
    } else if (t.x == 3.0) {
        return t.y * c + t.z;
    } else if (t.x == 4.0) {
        return t.y * pow(c, t.z) + t.w;
    }
    return c;
}

// feComposite: 0 over, 1 in, 2 out, 3 atop, 4 xor, 5 lighter, 6 arithmetic.
vec4 filter_composite(uint op, vec4 a, vec4 b, vec4 k) {
    if (op == 0u) {
        return a + b * (1.0 - a.a);
    } else if (op == 1u) {
        return a * b.a;
    } else if (op == 2u) {
        return a * (1.0 - b.a);
    } else if (op == 3u) {
        return a * b.a + b * (1.0 - a.a);
    } else if (op == 4u) {
        return a * (1.0 - b.a) + b * (1.0 - a.a);
    } else if (op == 5u) {
        return min(a + b, vec4(1.0));
    }
    vec4 c = clamp(k.x * a * b + k.y * a + k.z * b + k.w, 0.0, 1.0);
    return vec4(min(c.rgb, vec3(c.a)), c.a);
}

// The lattice of the noise: 256 numbers from the entry `tables` on.
int filter_lattice(uint tables, int v) {
    return int(filter_number(tables, uint(v & 255)));
}

// The gradients of the four color channels at the lattice point `b`,
// each times `r`. Eight entries after `tables` the gradients start: four
// lattice points in an entry, two `vec4` each (x y of two channels).
vec4 filter_gradient(uint tables, int b, vec2 r) {
    uint corner = uint(b);
    Clip g = clips[tables + 8u + (corner >> 2u)];
    uint row = (corner & 3u) * 2u;
    vec4 low = filter_row(g, row);
    vec4 high = filter_row(g, row + 1u);
    return vec4(dot(low.xy, r), dot(low.zw, r), dot(high.xy, r), dot(high.zw, r));
}

// feTurbulence (the reference code of SVG 1.1; the wrap of stitched tiles
// is compared before the lattice point is cut to 0..255, as browsers do).
vec4 filter_turbulence(vec2 p, Clip e, uint flags, uint tables) {
    vec2 v = (p - e.round_rest.xy) * e.round_rest.zw;
    vec4 stitch = e.cut;
    bool fractal = (flags & STEP_A) != 0u;
    bool stitching = (flags & STEP_B) != 0u;
    int octaves = int(v_shape.x);
    vec4 sum = vec4(0.0);
    float ratio = 1.0;
    for (int octave = 0; octave < octaves; octave++) {
        vec2 t = v + 4096.0;
        vec2 whole = floor(t);
        int bx0 = int(whole.x);
        int by0 = int(whole.y);
        int bx1 = bx0 + 1;
        int by1 = by0 + 1;
        vec2 r0 = t - whole;
        vec2 r1 = r0 - 1.0;
        if (stitching) {
            int wrap_x = int(stitch.x);
            int wrap_y = int(stitch.y);
            int tile_w = int(stitch.z);
            int tile_h = int(stitch.w);
            if (bx0 >= wrap_x) {
                bx0 -= tile_w;
            }
            if (bx1 >= wrap_x) {
                bx1 -= tile_w;
            }
            if (by0 >= wrap_y) {
                by0 -= tile_h;
            }
            if (by1 >= wrap_y) {
                by1 -= tile_h;
            }
        }
        int i = filter_lattice(tables, bx0);
        int j = filter_lattice(tables, bx1);
        int b00 = filter_lattice(tables, i + by0);
        int b10 = filter_lattice(tables, j + by0);
        int b01 = filter_lattice(tables, i + by1);
        int b11 = filter_lattice(tables, j + by1);
        float sx = r0.x * r0.x * (3.0 - 2.0 * r0.x);
        float sy = r0.y * r0.y * (3.0 - 2.0 * r0.y);
        vec4 top = mix(filter_gradient(tables, b00, r0), filter_gradient(tables, b10, vec2(r1.x, r0.y)), sx);
        vec4 bottom = mix(filter_gradient(tables, b01, vec2(r0.x, r1.y)), filter_gradient(tables, b11, r1), sx);
        vec4 n = mix(top, bottom, sy);
        if (fractal) {
            sum += n / ratio;
        } else {
            sum += abs(n) / ratio;
        }
        v = v * 2.0;
        ratio = ratio * 2.0;
        stitch = vec4(2.0 * stitch.x - 4096.0, 2.0 * stitch.y - 4096.0, stitch.z * 2.0, stitch.w * 2.0);
    }
    if (fractal) {
        sum = (sum + 1.0) * 0.5;
    }
    sum = clamp(sum, 0.0, 1.0);
    return vec4(sum.rgb * sum.a, sum.a);
}

// feMorphology, one direction: the smallest or the largest of each channel.
vec4 filter_morph(ivec2 t, Clip e, uint flags) {
    int radius = int(e.round_rest.x);
    bool dilate = (flags & STEP_A) != 0u;
    ivec2 dir = (flags & STEP_B) != 0u ? ivec2(0, 1) : ivec2(1, 0);
    ivec4 texels = ivec4(e.rest);
    vec4 v = dilate ? vec4(0.0) : vec4(1.0);
    for (int i = -radius; i <= radius; i++) {
        vec4 s = pool_texel(u_color, t + dir * i, texels, false, ivec2(0));
        if (dilate) {
            v = max(v, s);
        } else {
            v = min(v, s);
        }
    }
    return v;
}

// feConvolveMatrix. round_rest: the order and the target; cut: the
// divisor, the bias and the edge mode (0 duplicate, 1 wrap, 2 none). The
// kernel is in the entries from `cells` on.
vec4 filter_convolve(ivec2 t, Clip e, uint flags, uint cells) {
    ivec2 order = ivec2(e.round_rest.xy);
    ivec2 anchor = ivec2(e.round_rest.zw);
    int edge = int(e.cut.z);
    bool keep_alpha = (flags & STEP_A) != 0u;
    ivec4 texels = ivec4(e.rest);
    ivec2 extent = max(texels.zw - texels.xy, ivec2(1));
    vec4 sum = vec4(0.0);
    for (int j = 0; j < order.y; j++) {
        for (int i = 0; i < order.x; i++) {
            ivec2 at = t + ivec2(i, j) - anchor;
            if (edge == 1) {
                ivec2 d = at - texels.xy;
                at = texels.xy + d - extent * ivec2(floor(vec2(d) / vec2(extent)));
            }
            vec4 s = pool_texel(u_color, at, texels, edge == 0, ivec2(0));
            if (keep_alpha) {
                s = filter_straight(s);
            }
            sum += s * filter_number(cells, uint((order.y - 1 - j) * order.x + (order.x - 1 - i)));
        }
    }
    vec4 c = clamp(sum / e.cut.x + e.cut.y, 0.0, 1.0);
    if (keep_alpha) {
        float alpha = pool_texel(u_color, t, texels, false, ivec2(0)).a;
        return vec4(c.rgb * alpha, alpha);
    }
    return vec4(min(c.rgb, vec3(c.a)), c.a);
}

float filter_alpha(ivec2 t, ivec4 texels) {
    return pool_texel(u_color, t, texels, true, ivec2(0)).a;
}

// feDiffuseLighting and feSpecularLighting. The entry `light` holds:
//   bounds: the surface scale, the constant, the exponent, the kind of
//     light (0 distant, 1 point, 2 spot)
//   round_rect: the light's color, the spot's exponent
//   local: the light's position (a distant light: the direction to it),
//     the cosine of the spot's cone
//   transform: the direction the spot points in
vec4 filter_light(vec2 p, Clip e, uint flags, uint light) {
    Clip l = clips[light];
    ivec2 t = ivec2(p);
    ivec4 texels = ivec4(e.rest);
    float a00 = filter_alpha(t + ivec2(-1, -1), texels);
    float a10 = filter_alpha(t + ivec2(0, -1), texels);
    float a20 = filter_alpha(t + ivec2(1, -1), texels);
    float a01 = filter_alpha(t + ivec2(-1, 0), texels);
    float a11 = filter_alpha(t, texels);
    float a21 = filter_alpha(t + ivec2(1, 0), texels);
    float a02 = filter_alpha(t + ivec2(-1, 1), texels);
    float a12 = filter_alpha(t + ivec2(0, 1), texels);
    float a22 = filter_alpha(t + ivec2(1, 1), texels);
    float nx = (a20 + 2.0 * a21 + a22) - (a00 + 2.0 * a01 + a02);
    float ny = (a02 + 2.0 * a12 + a22) - (a00 + 2.0 * a10 + a20);
    float surface = l.bounds.x;
    vec3 n = normalize(vec3(-surface * nx * 0.25, -surface * ny * 0.25, 1.0));
    vec3 dir = l.local.xyz;
    vec3 color = l.round_rect.rgb;
    if (l.bounds.w != 0.0) {
        dir = normalize(l.local.xyz - vec3(p, surface * a11));
        if (l.bounds.w == 2.0) {
            float d = -dot(dir, l.transform.xyz);
            float k = 0.0;
            if (d > 0.0 && d >= l.local.w) {
                k = pow(d, l.round_rect.w);
            }
            color = color * k;
        }
    }
    if ((flags & STEP_A) != 0u) {
        vec3 h = normalize(dir + vec3(0.0, 0.0, 1.0));
        vec3 c = clamp(color * (l.bounds.y * pow(max(dot(n, h), 0.0), l.bounds.z)), 0.0, 1.0);
        return vec4(c, max(c.r, max(c.g, c.b)));
    }
    return vec4(clamp(color * (l.bounds.y * max(dot(n, dir), 0.0)), 0.0, 1.0), 1.0);
}

// A step of a filter graph at the pixel center `p`.
vec4 filter_step(vec2 p, uint flags) {
    if (p.x < v_rect.x || p.y < v_rect.y || p.x >= v_rect.z || p.y >= v_rect.w) {
        return vec4(0.0);
    }
    uint index = uint(v_texel.x);
    Clip e = clips[index];
    uint what = flags & STEP_MASK;
    if (what == STEP_COPY) {
        return filter_first(p, e, flags);
    } else if (what == STEP_TILE) {
        vec2 extent = e.round_rest.zw - e.round_rest.xy;
        vec2 d = p - e.round_rest.xy;
        return filter_first(e.round_rest.xy + d - extent * floor(d / extent), e, flags);
    } else if (what == STEP_FLOOD) {
        return e.round_rest;
    } else if (what == STEP_MATRIX) {
        return color_matrix(filter_first(p, e, flags), clips[index + 1u]);
    } else if (what == STEP_TRANSFER) {
        vec4 s = filter_straight(filter_first(p, e, flags));
        vec4 o = clamp(vec4(filter_transfer(s.r, index + 1u), filter_transfer(s.g, index + 2u), filter_transfer(s.b, index + 3u), filter_transfer(s.a, index + 4u)), 0.0, 1.0);
        return vec4(o.rgb * o.a, o.a);
    } else if (what == STEP_COMPOSITE) {
        return filter_composite(uint(v_shape.x), filter_first(p, e, flags), filter_second(p, e, flags), e.round_rest);
    } else if (what == STEP_BLEND) {
        return blend_onto(uint(v_shape.x), filter_first(p, e, flags), filter_second(p, e, flags));
    } else if (what == STEP_DISPLACE) {
        vec4 s = filter_straight(filter_second(p, e, flags));
        uint channels = uint(v_shape.x);
        vec2 d = vec2(filter_pick(s, channels & 3u), filter_pick(s, channels >> 2u)) - 0.5;
        return filter_first(p + e.round_rest.x * d, e, flags);
    } else if (what == STEP_TURBULENCE) {
        return filter_turbulence(p, e, flags, index + 1u);
    } else if (what == STEP_MORPH) {
        return filter_morph(ivec2(p), e, flags);
    } else if (what == STEP_CONVOLVE) {
        return filter_convolve(ivec2(p), e, flags, index + 1u);
    }
    return filter_light(p, e, flags, index + 1u);
}
#endif

#ifdef EFFECTS

// ---- glass (KIND_GLASS) -----------------------------------------------------
// A sheet of thick glass over what is drawn so far, computed from the shape
// itself: rf-render/src/glass.rs has the definition, and this is the same
// for one pixel. u_color is the filtered copy of what is below, u_mask the
// plain copy. The parameters: the entry of a KIND_LAYER instance, then
// (after a colour matrix) the entry with the numbers of the glass, then one
// entry for each shape (rf-render/src/gpu/glass.rs).

const uint KIND_GLASS = 11u;

// The distance from `q` to the edge of the rounded box `r`, negative
// inside (x), and the direction in which it grows (y z). `radii`: top left,
// top right, bottom right, bottom left.
vec3 glass_box(vec2 q, vec4 r, vec4 radii) {
    vec2 d = q - (r.xy + r.zw) * 0.5;
    vec2 half_size = (r.zw - r.xy) * 0.5;
    float radius = d.x > 0.0 ? (d.y > 0.0 ? radii.z : radii.y) : (d.y > 0.0 ? radii.w : radii.x);
    // seen from the center of the corner's circle
    vec2 a = abs(d) - half_size + radius;
    vec2 side = vec2(d.x < 0.0 ? -1.0 : 1.0, d.y < 0.0 ? -1.0 : 1.0);
    vec2 outside = max(a, vec2(0.0));
    float len = length(outside);
    float dist = len + min(max(a.x, a.y), 0.0) - radius;
    vec2 g = a.x > a.y ? vec2(1.0, 0.0) : vec2(0.0, 1.0);
    if (a.x > 0.0 && a.y > 0.0) {
        g = outside / len;
    }
    return vec3(dist, g * side);
}

// The smooth union of two such fields: where the distances differ by less
// than `k` the shapes flow together. `k` 0: the nearer shape.
vec3 glass_union(vec3 a, vec3 b, float k) {
    if (k <= 0.0) {
        return b.x < a.x ? b : a;
    }
    float h = clamp(0.5 + 0.5 * (b.x - a.x) / k, 0.0, 1.0);
    return vec3(mix(b.x, a.x, h) - k * h * (1.0 - h), mix(b.yz, a.yz, h));
}

// The bloom of the rim `depth` pixels inside the edge (negative: outside):
// `b` is its white on the edge and its reach inside and outside
// (rf-render/src/glass.rs, `bloom`).
float glass_bloom(vec4 b, float depth) {
    float reach = depth >= 0.0 ? b.y : b.z;
    if (b.x <= 0.0 || reach <= 0.0) {
        return 0.0;
    }
    float t = 1.0 - min(abs(depth) / reach, 1.0);
    return b.x * t * t;
}

// The filtered copy of what is below, at the device pixel `at`.
vec4 glass_read(vec2 at, Clip e) {
    return pool_color(u_color, at * e.bounds.xy + e.bounds.zw, e.round_rect, true, ivec2(e.cut.xy));
}

// The height of the rim's profile `kind` at `x` (0 on the edge, 1 at the
// end of the rim) and its slope: 0 squircle, 1 circle, 2 concave, 3 lip
// (rf-render/src/glass.rs, `profile`).
vec2 glass_profile(float kind, float x_in) {
    float x = clamp(x_in, 0.001, 1.0);
    float a = 1.0 - x;
    float a3 = a * a * a;
    float h = sqrt(sqrt(1.0 - a3 * a));
    vec2 squircle = vec2(h, a3 / (h * h * h));
    float c = sqrt(1.0 - a * a);
    vec2 bowl = vec2(1.0 - c, -a / c);
    if (kind < 0.5) {
        return squircle;
    }
    if (kind < 1.5) {
        return vec2(c, a / c);
    }
    if (kind < 2.5) {
        return bowl;
    }
    float t = x * x * x * (x * (x * 6.0 - 15.0) + 10.0);
    float dt = 30.0 * x * x * a * a;
    return vec2(squircle.x + (bowl.x - squircle.x) * t, squircle.y + (bowl.y - squircle.y) * t + (bowl.x - squircle.x) * dt);
}

// How far a ray straight down moves sideways per pixel of glass of the
// index `eta` after a surface of slope `s` (Snell's law).
float glass_bent(float s, float eta) {
    float sin_in = s / sqrt(1.0 + s * s);
    float sin_out = sin_in / eta;
    float tan_out = sin_out / sqrt(1.0 - sin_out * sin_out);
    return (s - tan_out) / (1.0 + s * tan_out);
}

// r^12 for r at least 0: the specular of a reflected ray.
float glass_shine(float r) {
    float r2 = max(r, 0.0) * max(r, 0.0);
    float r4 = r2 * r2;
    return r4 * r4 * r4;
}

// A read `inside` pixels further inside along `n`, as a device offset.
vec2 glass_shift(vec2 n, float inside, vec4 inv) {
    vec2 local = n * -inside;
    float det = inv.x * inv.w - inv.z * inv.y;
    return vec2(inv.w * local.x - inv.z * local.y, inv.x * local.y - inv.y * local.x) / det;
}

// The surface `depth` pixels inside the edge: where on the rim (x), its
// slope (y) and the path through the glass (z), all with the taper
// (rf-render/src/glass.rs, `surface`). `b` is the numbers' `bounds`
// (refraction, edge, dispersion, thickness).
vec3 glass_surface(float depth, vec4 b, float kind) {
    float x = 1.0;
    if (b.y > 0.0) {
        x = clamp(depth / b.y, 0.001, 1.0);
    }
    vec2 hs = glass_profile(kind, x);
    float s = 0.0;
    if (x < 1.0) {
        s = hs.y * b.w / b.y * (1.0 - x * x);
    }
    // (times the taper: no kink where the rim ends, rf-render/src/glass.rs, `taper`)
    return vec3(x, s, hs.x * b.w * b.x * (1.0 - x * x));
}

vec4 glass(vec2 p, uint flags) {
    uint index = uint(v_texel.x);
    Clip e = clips[index];
    uint base = index + ((flags & FLAG_MATRIX) != 0u ? 2u : 1u);
    Clip numbers = clips[base];
    vec2 q = p;
    inverse = vec4(1.0, 0.0, 0.0, 1.0);
    if ((v_kind & KIND_LOCAL) != 0u) {
        q = to_local(p, clips[v_kind >> CLIP_SHIFT]);
    }
    vec4 inv = inverse;
    // the shapes as one field
    int count = int(numbers.transform.z);
    float merge = numbers.local.w;
    Clip first = clips[base + 1u];
    vec3 f = glass_box(q, first.bounds, first.round_rect);
    for (int i = 1; i < count; i++) {
        Clip shape = clips[base + 1u + uint(i)];
        f = glass_union(f, glass_box(q, shape.bounds, shape.round_rect), merge);
    }
    float len = length(f.yz);
    vec2 n = vec2(0.0, -1.0);
    if (len > 1e-6) {
        n = f.yz / len;
    }
    // (the number of a smooth union, divided by its slope: a distance)
    float dist = f.x / max(len, 0.05);
    // the direction in device pixels, and how much of the pixel the shape covers
    vec2 g = vec2(dot(inv.xy, n), dot(inv.zw, n));
    float g_len = max(length(g), 1e-6);
    float cover = clamp(half_plane_coverage(abs(g) / g_len, -dist / g_len), 0.0, 1.0);
    float clipped = 1.0;
    if ((v_kind & KIND_LOCAL) != 0u) {
        clipped = transformed_clip(p, q, clips[v_kind >> CLIP_SHIFT]);
    } else {
        clipped = min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    }
    cover *= clipped;
    vec2 seen = g / g_len;
    // how bright the rim is where it faces `seen` (rf-render/src/glass.rs, `rim_facing`)
    float facing = dot(seen, numbers.transform.xy);
    float rim_facing = 0.4 + 0.6 * max(facing, 0.0) * max(facing, 0.0) + 0.45 * max(-facing, 0.0) * max(-facing, 0.0);
    // the bloom of the rim, out of the shape: the mean of the samples
    // across the pixel that are out of it (rf-render/src/glass.rs, `TAPS`)
    float halo = 0.0;
    if (dist > -0.5 * g_len && dist < numbers.cut.z + g_len) {
        float sum = 0.0;
        float outside = 0.0;
        for (int i = 0; i < 4; i++) {
            float d = dist - (float(i) + 0.5 - 2.0) * 0.25 * g_len;
            if (d > 0.0) {
                sum += glass_bloom(numbers.cut, -d);
                outside += 1.0;
            }
        }
        if (outside > 0.0) {
            halo = sum / outside * rim_facing * clipped;
        }
    }
    if (cover <= 0.0 && halo <= 0.0) {
        discard;
    }
    // (what was there shows only on the edge: no read for a pixel all inside)
    vec4 below = vec4(0.0);
    if (cover < 1.0) {
        below = pool_color(u_mask, p * e.local.xy + e.local.zw, e.transform, true, ivec2(e.cut.zw));
        below = mix(below, vec4(1.0), halo);
    }
    if (cover <= 0.0) {
        return below;
    }
    // the surface: where on the rim, its slope, and the path through the
    // glass (never nearer the edge than half a device pixel: no stairs on
    // the edge, rf-render/src/glass.rs, `FOOTPRINT`)
    float thickness = numbers.bounds.w;
    float kind = numbers.transform.w;
    float depth = max(-dist, 0.5 * g_len);
    vec3 surface = glass_surface(depth, numbers.bounds, kind);
    float x = surface.x;
    float s = surface.y;
    vec2 at = p + glass_shift(n, glass_bent(s, 1.5) * surface.z, inv);
    // the samples across the pixel: on the rim and in its bloom, else the
    // center alone (rf-render/src/glass.rs, `TAPS`)
    // (one for each device pixel of backdrop the lens presses into the
    // pixel, at most 16)
    int taps = 1;
    if (x < 1.0 || depth < numbers.cut.y + g_len) {
        vec3 a = glass_surface(max(-dist + 0.5 * g_len, 0.5 * g_len), numbers.bounds, kind);
        vec3 b = glass_surface(max(-dist - 0.5 * g_len, 0.5 * g_len), numbers.bounds, kind);
        float pressed = abs(g_len + glass_bent(a.y, 1.5) * a.z - glass_bent(b.y, 1.5) * b.z) / g_len;
        taps = clamp(int(ceil(pressed)), 4, 16);
    }
    float spread = numbers.bounds.z;
    float light = numbers.local.y;
    vec3 l = numbers.round_space.xyz;
    float spec0 = numbers.rest.x;
    vec4 color = vec4(0.0);
    float shade = 0.0;
    float glow = 0.0;
    for (int i = 0; i < taps; i++) {
        float o = 0.0;
        if (taps > 1) {
            o = ((float(i) + 0.5) / float(taps) - 0.5) * g_len;
        }
        float d = max(-dist + o, 0.5 * g_len);
        vec3 t = glass_surface(d, numbers.bounds, kind);
        vec4 c = glass_read(p + glass_shift(n, o + glass_bent(t.y, 1.5) * t.z, inv), e);
        if (spread > 0.0 && t.x < 1.0) {
            vec4 red = glass_read(p + glass_shift(n, o + glass_bent(t.y, 1.5 * (1.0 - 0.3 * spread)) * t.z, inv), e);
            vec4 blue = glass_read(p + glass_shift(n, o + glass_bent(t.y, 1.5 * (1.0 + 0.3 * spread)) * t.z, inv), e);
            c = vec4(red.r, c.g, blue.b, c.a);
        }
        color += c / float(taps);
        // the normal of the surface on screen, and the lights on it (at
        // least a device pixel inside, rf-render/src/glass.rs, `LIGHT_FOOTPRINT`)
        t = glass_surface(max(-dist + o, g_len), numbers.bounds, kind);
        float tz = 1.0 / sqrt(1.0 + t.y * t.y);
        vec3 normal = vec3(t.y * seen * tz, tz);
        shade += (1.0 - numbers.local.z * abs(t.y) * tz * (0.6 - 0.4 * facing)) / float(taps);
        float lit = 0.0;
        if (t.x < 1.0) {
            float reflected = 2.0 * dot(normal, l) * tz - l.z;
            float specular = max((glass_shine(reflected) - spec0) / (1.0 - spec0 + 1e-4), 0.0);
            float c5 = 1.0 - tz;
            float fresnel = 0.04 + 0.96 * c5 * c5 * c5 * c5 * c5;
            float rim = (fresnel - 0.04) / 0.96;
            // (the specular stays next to the edge, rf-render/src/glass.rs, `lights`)
            float near = 1.0 - t.x;
            lit = light * (0.8 * near * near * near * near * specular + rim * rim_facing);
        }
        glow += (lit + glass_bloom(numbers.cut, d) * rim_facing) / float(taps);
    }
    if ((flags & FLAG_MATRIX) != 0u) {
        color = color_matrix(color, clips[index + 1u]);
    }
    // a glass that is partly there: toward the plain backdrop (no blur again)
    float presence = numbers.rest.y;
    if (presence < 1.0) {
        vec4 raw = pool_color(u_mask, at * e.local.xy + e.local.zw, e.transform, true, ivec2(e.cut.zw));
        color = mix(raw, color, presence);
    }
    vec3 weights = vec3(0.2126, 0.7152, 0.0722);
    vec4 tint = numbers.round_rect;
    float amount = clamp(tint.a + numbers.local.x * abs(dot(color.rgb, weights) - dot(tint.rgb, weights) * color.a), 0.0, 1.0) * presence;
    // (the normal of the surface at the center, for the colour of the light)
    float nz = 1.0 / sqrt(1.0 + s * s);
    // the colour of the lights: white and what is around the glass
    vec3 shine = vec3(color.a);
    if (glow > 0.0) {
        vec4 env = glass_read(p + glass_shift(n, -2.0 * thickness * s * nz, inv), e);
        if ((flags & FLAG_MATRIX) != 0u) {
            env = color_matrix(env, clips[index + 1u]);
        }
        // (over white, rf-render/src/glass.rs: no division by a small alpha)
        shine = color.a * (0.5 + 0.5 * min(env.rgb + vec3(1.0 - clamp(env.a, 0.0, 1.0)), vec3(1.0)));
    }
    // the glow of a touch: white light from inside (rf-render/src/glass.rs, `glow`)
    vec4 touch = numbers.round_rest;
    float inner = 0.0;
    if (touch.w > 0.0 && touch.z > 0.0) {
        float t = min(length(q - touch.xy) / touch.z, 1.0);
        float u = 1.0 - t * t;
        inner = 0.3 * touch.w * u * u * color.a;
    }
    // the colour next to a large glass spills onto its rim
    // (rf-render/src/glass.rs, `spill_weight`)
    vec3 spilled = vec3(0.0);
    float spill = 0.0;
    float reach = numbers.round_space.w;
    if (numbers.rest.z > 0.0 && -dist < reach) {
        vec4 outside = glass_read(p + glass_shift(n, -reach, inv), e);
        if ((flags & FLAG_MATRIX) != 0u) {
            outside = color_matrix(outside, clips[index + 1u]);
        }
        spilled = min(outside.rgb / max(outside.a, 1e-4), vec3(1.0));
        float t = clamp(1.0 + dist / reach, 0.0, 1.0);
        float chroma = max(max(spilled.r, spilled.g), spilled.b) - min(min(spilled.r, spilled.g), spilled.b);
        spill = numbers.rest.z * t * t * chroma;
    }
    vec3 mixed = mix(color.rgb, tint.rgb * color.a, amount);
    mixed = mix(mixed, spilled * color.a, spill);
    vec3 lit = min(mixed * shade + glow * shine + inner, vec3(color.a));
    return mix(below, vec4(lit, color.a), cover);
}

// ---- the backdrop of a glass, in numbers (KIND_GLASS_STATS) -----------------
// Two texels per glass, in a small pool texture that the renderer reads
// back. The first (`local.y` 0): the mean luminance of the filtered
// backdrop over the glass's box (r) and twice its standard deviation (g),
// from 8 x 8 reads at the centers of the cells of the box
// (rf-render/src/glass.rs, `stats`). The second (`local.y` 1): the colour
// around the box that spills onto the glass, read `local.z` device pixels
// outside it, premultiplied by how colourful it is (`spill_stats`; the
// read back makes it straight again). v_texel.x is the index of an entry
// whose `bounds` is the box in device pixels and whose `local.x` is the
// index of the glass's KIND_LAYER parameters (u_color is its filtered
// backdrop); with FLAG_MATRIX the colour matrix follows them.

const uint KIND_GLASS_STATS = 12u;

vec4 glass_stats(uint flags) {
    Clip area = clips[uint(v_texel.x)];
    uint index = uint(area.local.x);
    Clip e = clips[index];
    if (area.local.y > 0.5) {
        float out_by = area.local.z;
        if (out_by <= 0.0) {
            return vec4(0.0);
        }
        vec3 total = vec3(0.0);
        float weights = 0.0;
        float chromas = 0.0;
        vec4 b = area.bounds;
        for (int i = 0; i < 4; i++) {
            float t = (float(i) + 0.5) / 4.0;
            vec2 along = b.xy + (b.zw - b.xy) * t;
            for (int k = 0; k < 4; k++) {
                vec2 at = k == 0 ? vec2(along.x, b.y - out_by) : (k == 1 ? vec2(along.x, b.w + out_by) : (k == 2 ? vec2(b.x - out_by, along.y) : vec2(b.z + out_by, along.y)));
                vec4 c = glass_read(at, e);
                if ((flags & FLAG_MATRIX) != 0u) {
                    c = color_matrix(c, clips[index + 1u]);
                }
                vec3 sc = min(c.rgb / max(c.a, 1e-4), vec3(1.0));
                float chroma = max(max(sc.r, sc.g), sc.b) - min(min(sc.r, sc.g), sc.b);
                float w = chroma + 1e-3;
                total += sc * w;
                weights += w;
                chromas += chroma;
            }
        }
        float colourful = chromas / 16.0;
        return vec4(total / weights * colourful, colourful);
    }
    float sum = 0.0;
    float sum2 = 0.0;
    for (int j = 0; j < 8; j++) {
        for (int i = 0; i < 8; i++) {
            vec2 t = (vec2(float(i), float(j)) + 0.5) / 8.0;
            vec4 c = glass_read(area.bounds.xy + (area.bounds.zw - area.bounds.xy) * t, e);
            if ((flags & FLAG_MATRIX) != 0u) {
                c = color_matrix(c, clips[index + 1u]);
            }
            float l = dot(c.rgb, vec3(0.2126, 0.7152, 0.0722));
            sum += l;
            sum2 += l * l;
        }
    }
    float mean = sum / 64.0;
    float deviation = sqrt(max(sum2 / 64.0 - mean * mean, 0.0));
    return vec4(mean, min(deviation * 2.0, 1.0), 0.0, 1.0);
}

// An effect instance: v_texel.x is the index of its parameters in the clip
// table, v_texel.y its flags.
vec4 effect(vec2 p) {
    uint flags = uint(v_texel.y);
    uint what = v_kind & 0xFFu;
    if (what == KIND_LINE) {
        // (lines are only drawn without a transform)
        return v_color0 * (line_coverage(p, flags) * min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius)));
    }
    if (what == KIND_BLUR) {
        return blur_pass(ivec2(p), flags, clips[uint(v_texel.x)].round_rest.zw);
    }
    if (what == KIND_BOX) {
        return styled_box(p, flags);
    }
    if (what == KIND_BOX_SHADOW) {
        return box_shadow(p, flags);
    }
    if (what == KIND_GLASS) {
        return glass(p, flags);
    }
    if (what == KIND_GLASS_STATS) {
        return glass_stats(flags);
    }
    // where the textures are read, and how much of the pixel the shape and the clip cover
    vec2 at = p;
    float cover;
    uint index = uint(v_texel.x);
    Clip e = clips[index];
    bool corners = (flags & FLAG_RADII) != 0u;
    if ((v_kind & KIND_LOCAL) != 0u) {
        Clip clip = clips[v_kind >> CLIP_SHIFT];
        vec2 q = to_local(p, clip);
        if (corners) {
            cover = radii_coverage(q, v_rect, e.rest, e.round_space);
        } else {
            cover = local_round_coverage(q, v_rect, v_shape.x);
        }
        cover *= transformed_clip(p, q, clip);
        at = (flags & FLAG_DEVICE) != 0u ? p : q;
    } else {
        if (corners) {
            inverse = vec4(1.0, 0.0, 0.0, 1.0);
            cover = radii_coverage(p, v_rect, e.rest, e.round_space);
        } else {
            cover = round_coverage(p, v_rect, v_shape.x);
        }
        cover *= min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    }
    // (the entry's `cut` says where the two pictures are in their textures)
    vec4 color = pool_color(u_color, at * e.bounds.xy + e.bounds.zw, e.round_rect, (flags & FLAG_CLAMP) != 0u, ivec2(e.cut.xy));
    if ((flags & FLAG_MATRIX) != 0u) {
        color = color_matrix(color, clips[index + 1u]);
    }
    color *= v_color0; // white with the opacity
    if ((flags & (FLAG_MASK | FLAG_BACKDROP | FLAG_REPLACE)) == 0u) {
        return color * cover;
    }
    if ((flags & FLAG_MASK) != 0u) {
        return color * (cover * pool_color(u_mask, at * e.local.xy + e.local.zw, e.transform, false, ivec2(e.cut.zw)).a);
    }
    // The blend is off for these: the pixel written is the final one. The
    // copy of what is below has texels only where the shape can be.
    if (cover <= 0.0) {
        discard;
    }
    vec4 below = pool_color(u_mask, p * e.local.xy + e.local.zw, e.transform, true, ivec2(e.cut.zw));
    if ((flags & FLAG_REPLACE) != 0u) {
        return mix(below, color, cover);
    }
    if ((flags & FLAG_OPERATOR) != 0u) {
        return mix(below, operate(flags & FLAG_BLEND_MASK, color, below), cover);
    }
    return blend_onto(flags & FLAG_BLEND_MASK, color * cover, below);
}
#endif

void main() {
    vec2 p = gl_FragCoord.xy - v_origin; // the pixel center, in the pixels of the instance's group
#ifdef FILTERS
    if ((v_kind & 0xFFu) == KIND_FILTER) {
        out_color = filter_step(p, uint(v_texel.y));
#ifdef LCD
        out_blend = out_color.aaaa;
#endif
        return;
    }
#endif
#ifdef EFFECTS
    if ((v_kind & 0xFFu) >= KIND_LAYER) {
        // (some effect instances are drawn with the blend off: no pixel is written)
        if (cut_keeps(p) == 0.0) {
            discard;
        }
        out_color = effect(p);
#ifdef LCD
        out_blend = out_color.aaaa;
#endif
        return;
    }
#endif
#ifdef TRANSFORMS
    if (v_kind >= KIND_LOCAL) {
        out_color = transformed(p) * cut_keeps(p);
#ifdef LCD
        out_blend = out_color.aaaa;
#endif
        return;
    }
#endif
#ifdef LCD
    if (v_kind == KIND_LCD) {
        vec4 color;
        vec4 blend;
        lcd_text(ivec2(p) + v_texel, v_color0, v_shape.x, color, blend);
        float lcd_clip = min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
        out_color = color * lcd_clip;
        out_blend = blend * lcd_clip;
        return;
    }
#endif
    vec4 color;
    if (v_kind == KIND_RECT) {
        float radius = v_shape.x;
        float width = v_shape.y;
        float outer = round_coverage(p, v_rect, radius);
        // The border is the outer shape minus the inner shape.
        float inner = outer;
        if (width > 0.0) {
            inner = round_coverage(p, vec4(v_rect.xy + width, v_rect.zw - width), max(radius - width, 0.0));
        }
        float t = clamp((p.y - v_rect.y) / (v_rect.w - v_rect.y), 0.0, 1.0);
        color = border_over_fill(mix(v_color0, v_color1, t), v_border, outer, inner);
    } else if (v_kind == KIND_MASK) {
        color = v_color0 * text_coverage(texelFetch(u_mask, ivec2(p) + v_texel, 0).r, v_shape.x);
    } else if (v_kind == KIND_SHADOW) {
        float sigma = v_shape.y;
        float reach = 3.0 * sigma + 1.0;
        color = v_color0 * shadow_alpha(p, v_rect + vec4(reach, reach, -reach, -reach), v_shape.x, sigma);
    } else if (v_kind == KIND_TARGET) {
        color = target_color(p, vec2(1.0, 0.0), vec2(0.0, 1.0));
    } else {
        color = texelFetch(u_color, ivec2(p) + v_texel, 0) * v_color0; // the tint: white with the opacity
    }
    float clip = min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    out_color = color * clip;
#ifdef LCD
    out_blend = color.aaaa * clip;
#endif
}
