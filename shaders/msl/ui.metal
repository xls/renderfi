// The UI shaders in Metal Shading Language (rf-metal): a translation by hand
// of shaders/ui.vert and shaders/ui.frag. Read the comments there; here only
// what differs is explained.
//
// KEEP IN SYNC with the GLSL and the HLSL (shaders/hlsl/ui.*.hlsl). The same
// functions, in the same order, with the same math:
//
//   ui.vert:  premultiply, perspective_corner, main (here: ui_vertex)
//   ui.frag:  text_coverage, lcd_text, box_coverage, half_plane_coverage,
//             round_coverage, erf1, gaussian, shadow_row, shadow_alpha,
//             target_color,
//             [TRANSFORMS] local_half_plane, local_slab,
//             local_round_coverage, filtered, perspective_to_local,
//             to_local, transformed_clip, transformed,
//             [EFFECTS] pool_texel, pool_color, blur_pass, color_matrix,
//             hard_light, blend_function, blend_onto, box_space, box_clip,
//             radii_coverage, box_stop, box_stop_at, box_fill, side_pattern,
//             box_border, styled_box, radii_reach, radii_shadow_row,
//             radii_shadow, box_shadow, effect,
//             main (here: ui_fragment)
//
// Variants (a `#define` put in front of the source, or `-D` for a metallib):
//   (none)      the plain fragment shader
//   TRANSFORMS  for batches with an instance inside a transform
//   EFFECTS     for batches of effect instances (layers, filters); it
//               includes TRANSFORMS
//   LCD         for batches with LCD text: a second output for the blend
//               per color channel (dual-source blending)
// The GLSL always writes the second output; here only the LCD variant has
// it, so the other pipelines stay valid without dual-source blending.
//
// What differs from the GLSL:
// - No vertex attributes: the vertex shader reads the instance buffer
//   itself (buffer 0, bound at the first instance of the batch).
// - Clip space has y up, so the vertex shader turns y around. Pixels and
//   textures are y down, as in Vulkan.
// - GLSL globals (the varyings, the textures, `inverse`) are parameters, and
//   `lcd_text` returns its two results in a struct: no references are used.
//   `to_local` and `perspective_to_local` return the local position and
//   `inverse` together (`Local`). `transformed_clip` gets `inverse` and
//   does not give its change back: nothing reads it afterwards.
// - `discard` is `discard_fragment()`. Vectors are compared with `any(a != b)`.
// - The sampler of render targets is declared here (`target_sampler`,
//   trilinear). `textureGrad` is `sample` with `gradient2d`, `textureLod`
//   is `sample` with `level`.
//
// Buffers: 0 = instances (vertex), 1 = the clip table (vertex; fragment
// with TRANSFORMS), 2 = the viewport size (vertex).
// Textures: 0 = the mask page (R8), 1 = the color page or a render target.
// For an effect instance both can be pool textures (BGRA8).

#include <metal_stdlib>
using namespace metal;

// One quad: rf-render::gpu::Instance, 48 bytes.
struct Instance {
    packed_float4 rect;   // x0 y0 x1 y1
    float radius;         // corner radius (glyphs: the coverage exponent; targets: 1 = use mipmaps)
    float border_width;
    uint color0;          // straight alpha 0xAARRGGBB (color sprites and targets: the tint)
    uint color1;
    uint border_color;
    uint clip;            // index into the clip table
    uint kind;
    packed_ushort2 uv;    // top left texel in the atlas page
};

// The clip and the transform of a group of instances: rf-render::gpu::Clip, 112 bytes.
struct Clip {
    float4 bounds;    // device pixels: x0 y0 x1 y1
    float4 round;     // x0 y0 x1 y1 of the rounded clip, in the pixels it was pushed in
    float4 local;     // local pixels: the clips inside the transform
    float4 transform; // local to device pixels: a b c d
    float4 rest;      // x y = e f of the transform, z = corner radius of `round`, w = i of the transform (1 in 2D), 0 without one
    float4 round_space; // device pixels to the pixels of `round`: a b c d
    float4 round_rest;  // x y = e f of `round_space`, z w = g h of the transform (perspective, 0 in 2D)
};

struct Varyings {
    float4 position [[position]];
    float4 rect [[flat]];
    float2 shape [[flat]];       // corner radius, border width
    float4 color0 [[flat]];      // premultiplied from here on
    float4 color1 [[flat]];
    float4 border [[flat]];
    float4 clip_bounds [[flat]];
    float4 clip_round [[flat]];
    float clip_radius [[flat]];
    uint kind [[flat]];
    int2 texel [[flat]];         // add the pixel position to get the texel
};

constant uint KIND_RECT = 0u;
constant uint KIND_MASK = 1u;
constant uint KIND_COLOR = 2u;
constant uint KIND_SHADOW = 3u;
constant uint KIND_TARGET = 4u; // a render target: `color` is its texture
constant uint KIND_LCD = 5u;    // LCD text: `color` holds a coverage per channel
constant uint KIND_LAYER = 6u;  // the picture of a layer: `color` is a pool texture (EFFECTS only)
constant uint KIND_BLUR = 7u;   // one pass of a Gaussian blur over a pool texture (EFFECTS only)
constant uint KIND_LOCAL = 0x100u;       // the instance is in local pixels
constant uint KIND_TRANSFORMED = 0x200u; // the group has a transform
constant uint CLIP_SHIFT = 16u;          // with a transform, the clip index sits above the kind
constant uint KIND_JOIN_SHIFT = 10u;     // four bits from here: a tile shares its left, top, right, bottom edge

// Render targets are stretched with linear filtering, between their
// mipmaps too (trilinear) when they are shown smaller than they are.
constexpr sampler target_sampler(filter::linear, mip_filter::linear, address::clamp_to_edge);

// ---- ui.vert ------------------------------------------------------------------

// A color of the instance buffer (0xAARRGGBB: the bytes are B G R A),
// premultiplied.
static float4 premultiply(uint argb) {
    float4 c = unpack_unorm4x8_to_float(argb).zyxw;
    return float4(c.rgb * c.a, c.a);
}

// A corner of a shape inside a transform with perspective: see the GLSL.
// The position goes out with its w, so the GPU cuts what is behind the eye.
static float4 perspective_corner(float2 local, float2 out_dir, Clip clip, float2 viewport) {
    float2 ax = clip.transform.xy;
    float2 ay = clip.transform.zw;
    float2 persp = clip.round_rest.zw;
    float2 h = ax * local.x + ay * local.y + clip.rest.xy; // x' y'
    float w = dot(persp, local) + clip.rest.w;
    float safe = abs(w) < 1e-6 ? 1e-6 : w;
    // where the local x and y axes go on screen at this corner
    float2 at = h / safe;
    float2 ux = normalize((ax - at * persp.x) / safe);
    float2 uy = normalize((ay - at * persp.y) / safe);
    float k = 1.0 / max(abs(ux.x * uy.y - ux.y * uy.x), 0.1);
    h += (ux * out_dir.x + uy * out_dir.y) * (k * w);
    float2 ndc = h / viewport * 2.0 - w;
    return float4(ndc.x, -ndc.y, 0.0, w); // Metal's clip space has y up
}

vertex Varyings ui_vertex(uint vertex_id [[vertex_id]],
                          uint instance_id [[instance_id]],
                          const device Instance* instances [[buffer(0)]],
                          const device Clip* clips [[buffer(1)]],
                          constant float2& viewport [[buffer(2)]]) {
    Instance in = instances[instance_id];
    Clip clip = clips[in.clip];
    float4 rect = float4(in.rect);
    Varyings out;
    out.rect = rect;
    out.shape = float2(in.radius, in.border_width);
    out.color0 = premultiply(in.color0);
    out.color1 = premultiply(in.color1);
    out.border = premultiply(in.border_color);
    out.clip_bounds = clip.bounds;
    out.clip_round = clip.round;
    out.clip_radius = clip.rest.z;
    uint kind = in.kind;
    out.kind = clip.rest.w != 0.0 ? kind | KIND_TRANSFORMED | (in.clip << CLIP_SHIFT) : kind;
    // An effect instance has no sprite: its two numbers go on as they are.
    out.texel = (kind & 0xFFu) >= KIND_LAYER ? int2(ushort2(in.uv)) : int2(ushort2(in.uv)) - int2(rect.xy);

    float2 corner = float2(vertex_id & 1u, vertex_id >> 1u);
    float2 pos;
    if ((kind & KIND_LOCAL) == 0u) {
        float grow = (kind == KIND_RECT || kind == KIND_LAYER) ? 0.5 : 0.0;
        pos = mix(rect.xy - grow, rect.zw + grow, corner);
    } else {
        float2 local = mix(rect.xy, rect.zw, corner);
        float2 ax = clip.transform.xy; // where the local x and y axes go
        float2 ay = clip.transform.zw;
        float2 ux = normalize(ax);
        float2 uy = normalize(ay);
        float k = 1.0 / max(abs(ux.x * uy.y - ux.y * uy.x), 0.1); // more when the axes lean together
        float2 out_dir = corner * 2.0 - 1.0;
        pos = ax * local.x + ay * local.y + clip.rest.xy + (ux * out_dir.x + uy * out_dir.y) * k;
        float2 persp = clip.round_rest.zw;
        if (any(persp != float2(0.0))) {
            out.position = perspective_corner(local, out_dir, clip, viewport);
            return out;
        }
    }
    float2 ndc = pos / viewport * 2.0 - 1.0;
    out.position = float4(ndc.x, -ndc.y, 0.0, 1.0); // Metal's clip space has y up
    return out;
}

// ---- ui.frag ------------------------------------------------------------------

static float text_coverage(float coverage, float gamma) {
    return gamma > 0.0 ? pow(coverage, gamma) : coverage;
}

#ifdef LCD
// The two results of `lcd_text` (the GLSL has two `out` parameters).
struct LcdText {
    float4 color;
    float4 blend;
};

static LcdText lcd_text(texture2d<float> color_page, int2 texel, float4 tint, float gamma) {
    float3 coverage = color_page.read(uint2(texel)).rgb;
    if (gamma > 0.0) {
        coverage = pow(coverage, float3(gamma));
    }
    // the alpha channel of the target follows the green (middle) stripe
    LcdText text;
    text.color = tint * coverage.rgbg;
    text.blend = tint.a * coverage.rgbg;
    return text;
}
#endif

static float box_coverage(float2 p, float4 r) {
    float2 c = clamp(min(p + 0.5, r.zw) - max(p - 0.5, r.xy), 0.0, 1.0);
    return c.x * c.y;
}

static float half_plane_coverage(float2 n, float inside) {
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

static float round_coverage(float2 p, float4 r, float radius) {
    float box = box_coverage(p, r);
    // position relative to the center of the nearest corner circle
    float2 q = abs(p - (r.xy + r.zw) * 0.5) - (r.zw - r.xy) * 0.5 + radius;
    if (radius <= 0.0 || q.x <= 0.0 || q.y <= 0.0) {
        return box;
    }
    float dist = length(q);
    return min(box, half_plane_coverage(q / dist, radius - dist));
}

static float erf1(float x) {
    float s = sign(x), a = abs(x);
    float t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    t *= t;
    return s - s / (t * t);
}

static float gaussian(float x, float sigma) {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}

static float shadow_row(float x, float y, float sigma, float corner, float2 half_size) {
    float delta = min(half_size.y - corner - abs(y), 0.0);
    float curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    float k = 0.70710678 / sigma;
    return (0.5 + 0.5 * erf1((x + curved) * k)) - (0.5 + 0.5 * erf1((x - curved) * k));
}

static float shadow_alpha(float2 p, float4 r, float radius, float sigma) {
    float2 half_size = (r.zw - r.xy) * 0.5;
    float corner = max(min(radius, min(half_size.x, half_size.y)), 0.0);
    float2 q = p - (r.xy + r.zw) * 0.5;
    if (sigma < 0.01) {
        return round_coverage(p, r, corner);
    }
    float low = q.y - half_size.y, high = q.y + half_size.y;
    float start = clamp(-3.0 * sigma, low, high);
    float end = clamp(3.0 * sigma, low, high);
    float dt = (end - start) / 4.0;
    float t = start + dt * 0.5;
    float value = 0.0;
    for (int i = 0; i < 4; i++) {
        value += shadow_row(q.x, q.y - t, sigma, corner, half_size) * gaussian(t, sigma) * dt;
        t += dt;
    }
    return clamp(value, 0.0, 1.0);
}

// `in.shape.x` is 1 for a target shown smaller than it is: read from its
// mipmaps. `dx` and `dy` say how far `at` moves from one pixel to the next.
static float4 target_color(texture2d<float> color_page, Varyings in, float2 at, float2 dx, float2 dy) {
    float2 size = in.rect.zw - in.rect.xy;
    float2 uv = (at - in.rect.xy) / size;
    float4 color;
    if (in.shape.x > 0.0) {
        color = color_page.sample(target_sampler, uv, gradient2d(dx / size, dy / size));
    } else {
        color = color_page.sample(target_sampler, uv, level(0.0));
    }
    return color * in.color0;
}

#ifdef EFFECTS
#define TRANSFORMS
#endif
#ifdef TRANSFORMS
// ---- with a transform -------------------------------------------------------
// `inv` is the GLSL global `inverse`: device to local pixels at this pixel
// (a b c d).

static float local_half_plane(float4 inv, float2 n, float inside) {
    // the same half plane in device pixels
    float2 g = float2(dot(inv.xy, n), dot(inv.zw, n));
    float len = length(g);
    return half_plane_coverage(abs(g) / len, inside / len);
}

static float local_slab(float4 inv, float2 n, float half_size, float d) {
    return max(local_half_plane(inv, n, half_size - d) + local_half_plane(inv, n, half_size + d) - 1.0, 0.0);
}

static float local_round_coverage(float4 inv, float2 q, float4 r, float radius) {
    float2 half_size = (r.zw - r.xy) * 0.5;
    float2 d = q - (r.xy + r.zw) * 0.5;
    float box = local_slab(inv, float2(1.0, 0.0), half_size.x, d.x) * local_slab(inv, float2(0.0, 1.0), half_size.y, d.y);
    float2 c = abs(d) - half_size + radius; // relative to the center of the nearest corner circle
    if (radius <= 0.0 || c.x <= 0.0 || c.y <= 0.0) {
        return box;
    }
    float dist = length(c);
    return min(box, local_half_plane(inv, c / dist * sign(d), radius - dist));
}

// The tiles of a large image join with no seam: see the GLSL.
static float4 filtered(texture2d<float> page, Varyings in, float2 q) {
    uint join = in.kind >> KIND_JOIN_SHIFT;
    int4 joined = int4(uint4(join & 1u, (join >> 1u) & 1u, (join >> 2u) & 1u, (join >> 3u) & 1u)); // left top right bottom
    if ((joined.x != 0 && q.x < in.rect.x) || (joined.y != 0 && q.y < in.rect.y) || (joined.z != 0 && q.x >= in.rect.z) || (joined.w != 0 && q.y >= in.rect.w)) {
        return float4(0.0);
    }
    float2 f = q - in.rect.xy - 0.5; // in texels from the sprite's first texel center
    int2 base = int2(floor(f));
    float2 w = f - floor(f);
    int2 size = int2(in.rect.zw - in.rect.xy);
    int2 origin = in.texel + int2(in.rect.xy);
    float4 sum = float4(0.0);
    for (int i = 0; i < 4; i++) {
        int2 o = int2(i & 1, i >> 1);
        int2 t = base + o;
        if (all(t >= -joined.xy) && all(t < size + joined.zw)) {
            float2 k = mix(1.0 - w, w, float2(o));
            sum += page.read(uint2(origin + t)) * (k.x * k.y);
        }
    }
    return sum;
}

// What `to_local` gives: the pixel center in local pixels and the GLSL
// global `inverse` there.
struct Local {
    float2 q;
    float4 inv;
};

// The same for a transform with perspective (a 3D transform): see the GLSL.
static Local perspective_to_local(float2 p, Clip clip) {
    float3 c0 = float3(clip.transform.xy, clip.round_rest.z);
    float3 c1 = float3(clip.transform.zw, clip.round_rest.w);
    float3 c2 = float3(clip.rest.xy, clip.rest.w);
    float3 r0 = cross(c1, c2);
    float3 r1 = cross(c2, c0);
    float3 r2 = cross(c0, c1);
    float3 at = float3(p, 1.0);
    float w = dot(r2, at);
    Local local;
    local.q = float2(dot(r0, at), dot(r1, at)) / w;
    local.inv = float4(r0.x - local.q.x * r2.x, r1.x - local.q.y * r2.x, r0.y - local.q.x * r2.y, r1.y - local.q.y * r2.y) / w;
    return local;
}

// The pixel center `p` in the local pixels of the group `clip`.
static Local to_local(float2 p, Clip clip) {
    if (any(clip.round_rest.zw != float2(0.0))) {
        return perspective_to_local(p, clip);
    }
    float2 ax = clip.transform.xy; // where the local x and y axes go
    float2 ay = clip.transform.zw;
    Local local;
    local.inv = float4(ay.y, -ax.y, -ay.x, ax.x) / (ax.x * ay.y - ax.y * ay.x);
    float2 d = p - clip.rest.xy;
    local.q = local.inv.xy * d.x + local.inv.zw * d.y;
    return local;
}

// The part of the pixel that the clips of a group with a transform leave.
// `q` is the pixel center in local pixels and `inv` the `inverse` there.
static float transformed_clip(Varyings in, float4 inv, float2 p, float2 q, Clip clip) {
    float inside = local_round_coverage(inv, q, clip.local, 0.0);
    // The rounded clip is in the pixels it was pushed in. A transform pushed
    // after it does not change them: look at the clip from there, so its
    // corners stay round at any angle.
    float4 space = clip.round_space;
    float2 from = p;
    float radius = in.clip_radius;
    if (radius < 0.0) {
        // The clip was pushed inside a transform with perspective: its
        // pixels are reached from the local ones (see `Clip::radius`).
        from = q;
        radius = -radius;
        inv = float4(space.xy * inv.x + space.zw * inv.y, space.xy * inv.z + space.zw * inv.w);
    } else {
        inv = space;
    }
    float2 in_round = space.xy * from.x + space.zw * from.y + clip.round_rest.xy;
    inside = min(inside, local_round_coverage(inv, in_round, in.clip_round, radius));
    return min(inside, box_coverage(p, in.clip_bounds));
}

static float4 transformed(Varyings in, texture2d<float> mask, texture2d<float> color_page, const device Clip* clips, float2 p) {
    uint kind = in.kind & 0xFFu;
    Clip clip = clips[in.kind >> CLIP_SHIFT];
    Local local = to_local(p, clip);
    float2 q = local.q; // the pixel center in local pixels
    float4 inv = local.inv;
    float4 color;
    if ((in.kind & KIND_LOCAL) == 0u) {
        // a sprite drawn for this transform: device pixels, as without one
        if (kind == KIND_MASK) {
            color = in.color0 * text_coverage(mask.read(uint2(int2(p) + in.texel)).r, in.shape.x);
        } else if (kind == KIND_TARGET) {
            color = target_color(color_page, in, p, float2(1.0, 0.0), float2(0.0, 1.0));
        } else {
            color = color_page.read(uint2(int2(p) + in.texel)) * in.color0;
        }
    } else if (kind == KIND_RECT) {
        float radius = in.shape.x;
        float width = in.shape.y;
        float outer = local_round_coverage(inv, q, in.rect, radius);
        float inner = outer;
        if (width > 0.0) {
            inner = local_round_coverage(inv, q, float4(in.rect.xy + width, in.rect.zw - width), max(radius - width, 0.0));
        }
        float t = clamp((q.y - in.rect.y) / (in.rect.w - in.rect.y), 0.0, 1.0);
        float4 fill = mix(in.color0, in.color1, t) * outer;
        float4 border = in.border * (outer - inner);
        color = border + fill * (1.0 - border.a);
    } else if (kind == KIND_MASK) {
        color = in.color0 * text_coverage(filtered(mask, in, q).r, in.shape.x);
    } else if (kind == KIND_SHADOW) {
        float sigma = in.shape.y;
        float reach = 3.0 * sigma + 1.0;
        float4 box = in.rect + float4(reach, reach, -reach, -reach);
        color = in.color0 * (sigma < 0.01 ? local_round_coverage(inv, q, box, in.shape.x) : shadow_alpha(q, box, in.shape.x, sigma));
    } else if (kind == KIND_TARGET) {
        color = target_color(color_page, in, q, inv.xy, inv.zw) * local_round_coverage(inv, q, in.rect, 0.0);
    } else {
        color = filtered(color_page, in, q) * in.color0;
    }
    return color * transformed_clip(in, inv, p, q, clip);
}

#endif

#ifdef EFFECTS
// ---- effect instances ---------------------------------------------------------
// The steps of rf-render/src/effect_cpu.rs, one pass each. A pool texture is
// read texel by texel (`read`), so no sampler is used.

constant uint FLAG_BLEND_MASK = 0xFu; // the blend mode (with FLAG_BACKDROP)
constant uint FLAG_MATRIX = 0x10u;    // the next clip table entry is a colour matrix
constant uint FLAG_MASK = 0x20u;      // the alpha of `mask` multiplies the result
constant uint FLAG_BACKDROP = 0x40u;  // `mask` is a copy of what is below: blend onto it
constant uint FLAG_REPLACE = 0x80u;   // `mask` is a copy of what is below: replace it under the shape
constant uint FLAG_CLAMP = 0x100u;    // outside the texels that count: the nearest one (else transparent)
constant uint FLAG_DEVICE = 0x200u;   // read `color` by device pixel, also inside a transform
constant uint FLAG_RADII = 0x400u;    // the shape has a radius per corner: across in rest, down in round_space
constant uint FLAG_DOWN = 1u;         // KIND_BLUR: down (else across)

// The texel `t` of a pool texture. `texels` (x0 y0 x1 y1) are the ones that count.
static float4 pool_texel(texture2d<float> page, int2 t, int4 texels, bool clamp_edge) {
    int2 inside = clamp(t, texels.xy, texels.zw - 1);
    if (!clamp_edge && any(inside != t)) {
        return float4(0.0);
    }
    return page.read(uint2(inside));
}

// A pool texture at `at` (texels; whole numbers are texel corners) with
// bilinear filtering.
static float4 pool_color(texture2d<float> page, float2 at, float4 texels, bool clamp_edge) {
    float2 f = at - 0.5;
    int2 base = int2(floor(f));
    float2 w = f - floor(f);
    int4 count = int4(texels);
    float4 top = mix(pool_texel(page, base, count, clamp_edge), pool_texel(page, base + int2(1, 0), count, clamp_edge), w.x);
    float4 bottom = mix(pool_texel(page, base + int2(0, 1), count, clamp_edge), pool_texel(page, base + int2(1, 1), count, clamp_edge), w.x);
    return mix(top, bottom, w.y);
}

// One pass of the Gaussian: taps at whole texels, weights that sum to 1.
static float4 blur_pass(Varyings in, texture2d<float> color_page, int2 texel, uint flags) {
    float sigma = in.shape.x;
    int reach = int(ceil(3.0 * sigma));
    int2 dir = (flags & FLAG_DOWN) != 0u ? int2(0, 1) : int2(1, 0);
    int4 texels = int4(in.rect);
    bool clamp_edge = (flags & FLAG_CLAMP) != 0u;
    float4 sum = float4(0.0);
    float total = 0.0;
    for (int i = -reach; i <= reach; i++) {
        float weight = exp(-float(i * i) / (2.0 * sigma * sigma));
        sum += pool_texel(color_page, texel + dir * i, texels, clamp_edge) * weight;
        total += weight;
    }
    return sum / total;
}

// A colour matrix on a premultiplied color: `m` holds four rows of factors
// (bounds, round, local, transform) and the four constants (rest).
static float4 color_matrix(float4 c, Clip m) {
    float4 s = float4(c.a > 0.0 ? min(c.rgb / c.a, 1.0) : float3(0.0), c.a);
    float4 o = clamp(float4(dot(m.bounds, s), dot(m.round, s), dot(m.local, s), dot(m.transform, s)) + m.rest, 0.0, 1.0);
    return float4(o.rgb * o.a, o.a);
}

// The blend function B(cb, cs) of the separable blend modes (W3C
// Compositing and Blending). `cb` is the color below.
static float3 hard_light(float3 cb, float3 cs) {
    float3 screen = cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0);
    return mix(screen, cb * 2.0 * cs, step(cs, float3(0.5)));
}
static float3 blend_function(uint mode, float3 cb, float3 cs) {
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
        float3 dodge = min(cb / max(1.0 - cs, 1e-6), 1.0);
        return mix(mix(dodge, float3(1.0), step(float3(1.0), cs)), float3(0.0), step(cb, float3(0.0)));
    } else if (mode == 7u) { // color-burn
        float3 burn = 1.0 - min((1.0 - cb) / max(cs, 1e-6), 1.0);
        return mix(mix(burn, float3(0.0), step(cs, float3(0.0))), float3(1.0), step(float3(1.0), cb));
    } else if (mode == 8u) { // hard-light
        return hard_light(cb, cs);
    } else if (mode == 9u) { // soft-light
        float3 d = mix(sqrt(cb), ((16.0 * cb - 12.0) * cb + 4.0) * cb, step(cb, float3(0.25)));
        return mix(cb + (2.0 * cs - 1.0) * (d - cb), cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb), step(cs, float3(0.5)));
    } else if (mode == 10u) { // difference
        return abs(cb - cs);
    } else if (mode == 11u) { // exclusion
        return cb + cs - 2.0 * cb * cs;
    }
    return cs;
}

// Premultiplied `src` blended onto premultiplied `dst`:
// co = cs (1 - ab) + cb (1 - as) + as ab B(Cb, Cs), ao = as + ab - as ab.
static float4 blend_onto(uint mode, float4 src, float4 dst) {
    float3 cs = src.a > 0.0 ? min(src.rgb / src.a, 1.0) : float3(0.0);
    float3 cb = dst.a > 0.0 ? min(dst.rgb / dst.a, 1.0) : float3(0.0);
    float3 color = src.rgb * (1.0 - dst.a) + dst.rgb * (1.0 - src.a) + src.a * dst.a * blend_function(mode, cb, cs);
    return float4(color, src.a + dst.a - src.a * dst.a);
}

// ---- styled boxes and box shadows ---------------------------------------------
// See the GLSL: the numbers are in the clip table (rf-render/src/gpu/boxes.rs),
// the shapes are the ones of rf-render/src/styled.rs. `inv` is the GLSL
// global `inverse`.

constant uint KIND_BOX = 8u;         // a box with a radius per corner, a gradient, a border per side
constant uint KIND_BOX_SHADOW = 9u;  // a box shadow with a radius per corner, outside or inside
constant uint BOX_FILL_MASK = 3u;    // 0: `color0`, 1: linear gradient, 2: radial gradient
constant uint BOX_REPEAT = 4u;       // the gradient repeats
constant uint BOX_SIDE_COLORS = 8u;  // the next entry has a color per side (else `border`)
constant uint BOX_PATTERN = 16u;     // a side is dashed or dotted
constant uint BOX_BORDER = 32u;      // there is a border
constant uint SHADOW_INSIDE = 1u;    // an inset shadow: only inside the cut box
constant uint SHADOW_OUTSIDE = 2u;   // nothing under the cut box

// The pixel center in the pixels of the instance's shape, with `inverse`.
static Local box_space(Varyings in, const device Clip* clips, float2 p) {
    if ((in.kind & KIND_LOCAL) != 0u) {
        return to_local(p, clips[in.kind >> CLIP_SHIFT]);
    }
    Local local;
    local.q = p;
    local.inv = float4(1.0, 0.0, 0.0, 1.0);
    return local;
}

// The part of the pixel the clips leave.
static float box_clip(Varyings in, const device Clip* clips, float4 inv, float2 p, float2 q) {
    if ((in.kind & KIND_LOCAL) != 0u) {
        return transformed_clip(in, inv, p, q, clips[in.kind >> CLIP_SHIFT]);
    }
    return min(box_coverage(p, in.clip_bounds), round_coverage(p, in.clip_round, in.clip_radius));
}

// Part of the pixel inside a box whose corners are quarter ellipses.
static float radii_coverage(float4 inv, float2 q, float4 r, float4 rx, float4 ry) {
    float2 half_size = (r.zw - r.xy) * 0.5;
    if (half_size.x <= 0.0 || half_size.y <= 0.0) {
        return 0.0;
    }
    float2 d = q - (r.xy + r.zw) * 0.5;
    float box = local_slab(inv, float2(1.0, 0.0), half_size.x, d.x) * local_slab(inv, float2(0.0, 1.0), half_size.y, d.y);
    for (int i = 0; i < 4; i++) {
        float2 rad = float2(rx[i], ry[i]);
        // which way the corner points, and the pixel seen from the center of its ellipse
        float2 dir = float2((i == 1 || i == 2) ? 1.0 : -1.0, i >= 2 ? 1.0 : -1.0);
        float2 corner = float2(dir.x > 0.0 ? r.z : r.x, dir.y > 0.0 ? r.w : r.y);
        float2 c = (q - corner) * dir + rad;
        if (rad.x > 0.0 && rad.y > 0.0 && c.x > 0.0 && c.y > 0.0) {
            float2 k = c / rad; // on the unit circle when the pixel is on the ellipse
            float2 g = k / rad;
            float len = length(k);
            float dist = (len - 1.0) * len / length(g); // to the ellipse, positive outside
            return min(box, local_half_plane(inv, normalize(g) * dir, -dist));
        }
    }
    return box;
}

// The premultiplied color of stop `i` of a gradient.
static float4 box_stop(const device Clip* clips, uint base, int i) {
    Clip s = clips[base + uint(i / 5)];
    int k = i - (i / 5) * 5;
    return k == 0 ? s.bounds : (k == 1 ? s.round : (k == 2 ? s.local : (k == 3 ? s.transform : s.round_space)));
}

// The position of stop `i` of a gradient.
static float box_stop_at(const device Clip* clips, uint base, int i) {
    Clip s = clips[base + uint(i / 5)];
    int k = i - (i / 5) * 5;
    return k == 4 ? s.round_rest.x : s.rest[k];
}

// The fill of a box at `q`: premultiplied.
static float4 box_fill(Varyings in, const device Clip* clips, float2 q, Clip e, uint base, uint flags) {
    uint kind = flags & BOX_FILL_MASK;
    if (kind == 0u) {
        return in.color0;
    }
    float t;
    if (kind == 1u) {
        float2 along = e.rest.zw - e.rest.xy; // from the first point to the second
        t = dot(q - e.rest.xy, along) / max(dot(along, along), 1e-12);
    } else {
        t = length((q - e.rest.xy) / max(e.rest.zw, float2(1e-6)));
    }
    int count = int(e.round_rest.x);
    float o0 = box_stop_at(clips, base, 0);
    float4 c0 = box_stop(clips, base, 0);
    if ((flags & BOX_REPEAT) != 0u) {
        float span = box_stop_at(clips, base, count - 1) - o0;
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
        float o1 = box_stop_at(clips, base, i);
        float4 c1 = box_stop(clips, base, i);
        if (t <= o1) {
            return mix(c0, c1, (t - o0) / max(o1 - o0, 1e-6));
        }
        c0 = c1;
        o0 = o1;
    }
    return c0;
}

// How much of a dashed (style 1) or dotted (style 2) side shows at `q`.
static float side_pattern(float4 inv, int side, float style, float2 q, float4 r, float width) {
    bool across = side == 0 || side == 2;
    float along = across ? q.x - r.x : q.y - r.y;
    float len = across ? r.z - r.x : r.w - r.y;
    float deep = side == 0 ? q.y - r.y : (side == 1 ? r.z - q.x : (side == 2 ? r.w - q.y : q.x - r.x));
    // local pixels per device pixel along the side
    float unit = max(across ? length(inv.xz) : length(inv.yw), 1e-6);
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
    float dist = length(float2(along - (first + i * dot_step), deep - width * 0.5));
    return clamp((width * 0.5 - dist) / unit + 0.5, 0.0, 1.0);
}

// The border of a box at `q`, before the ring's shape cuts it: premultiplied.
static float4 box_border(Varyings in, const device Clip* clips, float4 inv, float2 q, float4 r, float4 w, Clip e, uint index, uint flags) {
    if ((flags & (BOX_SIDE_COLORS | BOX_PATTERN)) == 0u) {
        return in.border;
    }
    float4 depth = float4(q.y - r.y, r.z - q.x, r.w - q.y, q.x - r.x);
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
    float4 result = float4(0.0);
    // the nearest side, and a little of the next one on the pixels of the join
    float unit = max(0.5 * (length(inv.xz) + length(inv.yw)), 1e-6);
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
        float4 color = in.border;
        if ((flags & BOX_SIDE_COLORS) != 0u) {
            Clip colors = clips[index + 1u];
            color = side == 0 ? colors.bounds : (side == 1 ? colors.round : (side == 2 ? colors.local : colors.transform));
        }
        float style = e.round_space[side];
        if (style > 0.5) {
            color *= side_pattern(inv, side, style, q, r, w[side]);
        }
        result += color * part;
    }
    return result;
}

// A styled box (KIND_BOX): the fill, and the border over it.
static float4 styled_box(Varyings in, const device Clip* clips, float2 p, uint flags) {
    uint index = uint(in.texel.x);
    Clip e = clips[index];
    Local local = box_space(in, clips, p);
    float2 q = local.q;
    float4 r = e.bounds;
    float outer = radii_coverage(local.inv, q, r, e.round, e.local);
    uint base = index + ((flags & BOX_SIDE_COLORS) != 0u ? 2u : 1u);
    float4 color = box_fill(in, clips, q, e, base, flags) * outer;
    if ((flags & BOX_BORDER) != 0u) {
        float4 w = e.transform;
        float4 inside = float4(r.xy + w.wx, r.zw - w.yz);
        float inner = min(outer, radii_coverage(local.inv, q, inside, max(e.round - w.wyyw, 0.0), max(e.local - w.xxzz, 0.0)));
        float4 border = box_border(in, clips, local.inv, q, r, w, e, index, flags) * (outer - inner);
        color = border + color * (1.0 - border.a); // border over fill
    }
    return color * box_clip(in, clips, local.inv, p, q);
}

// How far a blurred box reaches to one side in a row: see the GLSL.
static float radii_reach(float top, float bottom, float half_width, float2 above, float2 below) {
    float2 rad = float2(0.0);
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

// One row of a blurred box with a radius per corner.
static float radii_shadow_row(float x, float y, float sigma, float2 half_size, float4 rx, float4 ry) {
    float top = half_size.y + y;
    float bottom = half_size.y - y;
    float left = radii_reach(top, bottom, half_size.x, float2(rx.x, ry.x), float2(rx.w, ry.w));
    float right = radii_reach(top, bottom, half_size.x, float2(rx.y, ry.y), float2(rx.z, ry.z));
    float k = 0.70710678 / sigma;
    return 0.5 * erf1((x + left) * k) - 0.5 * erf1((x - right) * k);
}

// How dark the blurred box `r` is at `q` (the method of `shadow_alpha`).
static float radii_shadow(float4 inv, float2 q, float4 r, float4 rx, float4 ry, float sigma) {
    if (sigma < 0.01) {
        return radii_coverage(inv, q, r, rx, ry);
    }
    float2 half_size = (r.zw - r.xy) * 0.5;
    if (half_size.x <= 0.0 || half_size.y <= 0.0) {
        return 0.0;
    }
    float2 d = q - (r.xy + r.zw) * 0.5;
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

// A box shadow (KIND_BOX_SHADOW).
static float4 box_shadow(Varyings in, const device Clip* clips, float2 p, uint flags) {
    Clip e = clips[uint(in.texel.x)];
    Local local = box_space(in, clips, p);
    float2 q = local.q;
    float alpha = radii_shadow(local.inv, q, e.bounds, e.round, e.local, e.round_rest.x);
    if ((flags & (SHADOW_INSIDE | SHADOW_OUTSIDE)) != 0u) {
        float cut = radii_coverage(local.inv, q, e.transform, e.rest, e.round_space);
        alpha = (flags & SHADOW_INSIDE) != 0u ? (1.0 - alpha) * cut : alpha * (1.0 - cut);
    }
    return in.color0 * (alpha * box_clip(in, clips, local.inv, p, q));
}

// An effect instance: in.texel.x is the index of its parameters in the clip
// table, in.texel.y its flags.
static float4 effect(Varyings in, texture2d<float> mask, texture2d<float> color_page, const device Clip* clips, float2 p) {
    uint flags = uint(in.texel.y);
    uint what = in.kind & 0xFFu;
    if (what == KIND_BLUR) {
        return blur_pass(in, color_page, int2(p), flags);
    }
    if (what == KIND_BOX) {
        return styled_box(in, clips, p, flags);
    }
    if (what == KIND_BOX_SHADOW) {
        return box_shadow(in, clips, p, flags);
    }
    // where the textures are read, and how much of the pixel the shape and the clip cover
    float2 at = p;
    float cover;
    uint index = uint(in.texel.x);
    Clip e = clips[index];
    bool corners = (flags & FLAG_RADII) != 0u;
    if ((in.kind & KIND_LOCAL) != 0u) {
        Clip clip = clips[in.kind >> CLIP_SHIFT];
        Local local = to_local(p, clip);
        cover = corners ? radii_coverage(local.inv, local.q, in.rect, e.rest, e.round_space) : local_round_coverage(local.inv, local.q, in.rect, in.shape.x);
        cover *= transformed_clip(in, local.inv, p, local.q, clip);
        at = (flags & FLAG_DEVICE) != 0u ? p : local.q;
    } else {
        if (corners) {
            cover = radii_coverage(float4(1.0, 0.0, 0.0, 1.0), p, in.rect, e.rest, e.round_space);
        } else {
            cover = round_coverage(p, in.rect, in.shape.x);
        }
        cover *= min(box_coverage(p, in.clip_bounds), round_coverage(p, in.clip_round, in.clip_radius));
    }
    float4 color = pool_color(color_page, at * e.bounds.xy + e.bounds.zw, e.round, (flags & FLAG_CLAMP) != 0u);
    if ((flags & FLAG_MATRIX) != 0u) {
        color = color_matrix(color, clips[index + 1u]);
    }
    color *= in.color0; // white with the opacity
    if ((flags & (FLAG_MASK | FLAG_BACKDROP | FLAG_REPLACE)) == 0u) {
        return color * cover;
    }
    if ((flags & FLAG_MASK) != 0u) {
        return color * (cover * pool_color(mask, at * e.local.xy + e.local.zw, e.transform, false).a);
    }
    // The blend is off for these: the pixel written is the final one. The
    // copy of what is below has texels only where the shape can be.
    if (cover <= 0.0) {
        discard_fragment();
    }
    float4 below = pool_color(mask, p * e.local.xy + e.local.zw, e.transform, true);
    if ((flags & FLAG_REPLACE) != 0u) {
        return mix(below, color, cover);
    }
    return blend_onto(flags & FLAG_BLEND_MASK, color * cover, below);
}
#endif

struct FragmentOut {
    float4 color [[color(0), index(0)]];
#ifdef LCD
    // target = color + target * (1 - blend), per channel
    float4 blend [[color(0), index(1)]];
#endif
};

fragment FragmentOut ui_fragment(Varyings in [[stage_in]],
                                 texture2d<float> mask [[texture(0)]],
                                 texture2d<float> color_page [[texture(1)]]
#ifdef TRANSFORMS
                                 , const device Clip* clips [[buffer(1)]]
#endif
                                 ) {
    float2 p = in.position.xy; // the pixel center
    FragmentOut out;
#ifdef EFFECTS
    if ((in.kind & 0xFFu) >= KIND_LAYER) {
        out.color = effect(in, mask, color_page, clips, p);
        return out;
    }
#endif
#ifdef TRANSFORMS
    if (in.kind >= KIND_LOCAL) {
        out.color = transformed(in, mask, color_page, clips, p);
        return out;
    }
#endif
    float4 color;
#ifdef LCD
    float4 blend;
#endif
    if (in.kind == KIND_RECT) {
        float radius = in.shape.x;
        float width = in.shape.y;
        float outer = round_coverage(p, in.rect, radius);
        // The border is the outer shape minus the inner shape.
        float inner = outer;
        if (width > 0.0) {
            inner = round_coverage(p, float4(in.rect.xy + width, in.rect.zw - width), max(radius - width, 0.0));
        }
        float t = clamp((p.y - in.rect.y) / (in.rect.w - in.rect.y), 0.0, 1.0);
        float4 fill = mix(in.color0, in.color1, t) * outer;
        float4 border = in.border * (outer - inner);
        color = border + fill * (1.0 - border.a); // border over fill
    } else if (in.kind == KIND_MASK) {
        color = in.color0 * text_coverage(mask.read(uint2(int2(p) + in.texel)).r, in.shape.x);
#ifdef LCD
    } else if (in.kind == KIND_LCD) {
        LcdText text = lcd_text(color_page, int2(p) + in.texel, in.color0, in.shape.x);
        color = text.color;
        blend = text.blend;
#endif
    } else if (in.kind == KIND_SHADOW) {
        float sigma = in.shape.y;
        float reach = 3.0 * sigma + 1.0;
        color = in.color0 * shadow_alpha(p, in.rect + float4(reach, reach, -reach, -reach), in.shape.x, sigma);
    } else if (in.kind == KIND_TARGET) {
        color = target_color(color_page, in, p, float2(1.0, 0.0), float2(0.0, 1.0));
    } else {
        color = color_page.read(uint2(int2(p) + in.texel)) * in.color0; // the tint: white with the opacity
    }
    float clip = min(box_coverage(p, in.clip_bounds), round_coverage(p, in.clip_round, in.clip_radius));
#ifdef LCD
    if (in.kind != KIND_LCD) {
        blend = color.aaaa;
    }
    out.blend = blend * clip;
#endif
    out.color = color * clip;
    return out;
}
