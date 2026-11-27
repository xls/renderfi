// The UI pixel shader for Direct3D 12 (rf-d3d12): rectangles from analytic
// coverage (no geometry for corners or borders), sprites from the atlas, all
// cut by the clip. The output is premultiplied alpha.
//
// This is shaders/ui.frag, translated by hand. Keep the two in sync: a
// change in one must be made in the other. `cargo test -p rf-d3d12`
// (tests/shader_sync.rs) checks that both files have the same functions
// and constants.
//
//   GLSL (ui.frag)          HLSL (this file)
//   text_coverage           text_coverage
//   lcd_text                lcd_text              (only with LCD)
//   box_coverage            box_coverage
//   half_plane_coverage     half_plane_coverage
//   round_coverage          round_coverage
//   erf1                    erf1
//   gaussian                gaussian
//   shadow_row              shadow_row
//   shadow_alpha            shadow_alpha
//   target_color            target_color
//   local_half_plane        local_half_plane      (only with TRANSFORMS)
//   local_slab              local_slab            (only with TRANSFORMS)
//   local_round_coverage    local_round_coverage  (only with TRANSFORMS)
//   filtered                filtered              (only with TRANSFORMS)
//   perspective_to_local    perspective_to_local  (only with TRANSFORMS)
//   to_local                to_local              (only with TRANSFORMS)
//   transformed_clip        transformed_clip      (only with TRANSFORMS)
//   transformed             transformed           (only with TRANSFORMS)
//   pool_texel              pool_texel            (only with EFFECTS)
//   pool_color              pool_color            (only with EFFECTS)
//   blur_pass               blur_pass             (only with EFFECTS)
//   color_matrix            color_matrix          (only with EFFECTS)
//   hard_light              hard_light            (only with EFFECTS)
//   blend_function          blend_function        (only with EFFECTS)
//   blend_onto              blend_onto            (only with EFFECTS)
//   box_space               box_space             (only with EFFECTS)
//   box_clip                box_clip              (only with EFFECTS)
//   radii_coverage          radii_coverage        (only with EFFECTS)
//   box_stop                box_stop              (only with EFFECTS)
//   box_stop_at             box_stop_at           (only with EFFECTS)
//   box_fill                box_fill              (only with EFFECTS)
//   side_pattern            side_pattern          (only with EFFECTS)
//   box_border              box_border            (only with EFFECTS)
//   styled_box              styled_box            (only with EFFECTS)
//   radii_reach             radii_reach           (only with EFFECTS)
//   radii_shadow_row        radii_shadow_row      (only with EFFECTS)
//   radii_shadow            radii_shadow          (only with EFFECTS)
//   box_shadow              box_shadow            (only with EFFECTS)
//   effect                  effect                (only with EFFECTS)
//   main                    main
//
// Variants (defines):
//   (none)       the plain shader: nearly every batch
//   TRANSFORMS   batches with an instance inside a transform. The transform
//                code is never run for other instances, but its mere
//                presence makes every pixel slower.
//   EFFECTS      batches of effect instances (layers, filters:
//                rf-render/src/gpu/layers.rs; styled boxes and box
//                shadows: boxes.rs). It includes TRANSFORMS.
//   LCD          batches with LCD text: a second output for dual-source
//                blending. The GLSL shader always has that output and the
//                plain pipelines ignore it; here the plain shader has no
//                LCD code at all (a batch without LCD text never needs it).
//
// What differs from the GLSL, and why:
//   - `v_*` inputs             a struct; `main` copies it into globals of
//                              the same names, so the functions read alike
//   - texelFetch               Texture2D.Load
//   - textureLod               SampleLevel with a linear sampler (s0). In
//                              Vulkan the sampler comes with the texture.
//   - textureGrad              SampleGrad with the same sampler
//   - gl_FragCoord             SV_Position (the pixel center, like GLSL)
//   - `step` (a variable)      is `row_step` (step is an HLSL function)
//   - `Clip.round`             is `round_rect` (round is an HLSL function)
//   - the global `inverse`     is `static` (else it would be a constant)
//   - mix(a, b, step(..))      lerp(a, b, step(..))
//   - comparing vectors        `any(a != b)` (GLSL compares whole vectors)

// The lines inside `#ifdef VULKAN_CHECK` are for
// scripts/check_hlsl_on_vulkan.sh only (see ui.vs.hlsl).

#ifdef VULKAN_CHECK
[[vk::binding(0, 1)]]
#endif
Texture2D u_mask : register(t1);  // R8: coverage
#ifdef VULKAN_CHECK
[[vk::binding(0, 2)]]
#endif
Texture2D u_color : register(t2); // BGRA8: premultiplied color
// Linear filtering, for render targets. Sprites are read texel by texel.
#ifdef VULKAN_CHECK
[[vk::binding(0, 2)]]
#endif
SamplerState u_linear : register(s0);

// The output of ui.vs.hlsl: the same list in the same order.
struct PsIn {
    nointerpolation float4 v_rect : RECT;
    nointerpolation float2 v_shape : SHAPE; // corner radius, border width
    nointerpolation float4 v_color0 : COLOR0;
    nointerpolation float4 v_color1 : COLOR1;
    nointerpolation float4 v_border : BORDER;
    nointerpolation float4 v_clip_bounds : CLIPBOUNDS;
    nointerpolation float4 v_clip_round : CLIPROUND;
    nointerpolation float v_clip_radius : CLIPRADIUS;
    nointerpolation uint v_kind : KIND;
    nointerpolation int2 v_texel : TEXEL;
    float4 position : SV_Position;
};

// The inputs, as globals like in the GLSL shader. Set by `main`.
static float4 v_rect;
static float2 v_shape;
static float4 v_color0;
static float4 v_color1;
static float4 v_border;
static float4 v_clip_bounds;
static float4 v_clip_round;
static float v_clip_radius;
static uint v_kind;
static int2 v_texel;

#ifdef EFFECTS
#define TRANSFORMS
#endif
#ifdef TRANSFORMS
// The clip table (see ui.vs.hlsl). Only read for instances with a transform.
struct Clip {
    float4 bounds;
    float4 round_rect;
    float4 local;
    float4 transform;
    float4 rest;        // w: i of the transform (1 in 2D)
    float4 round_space;
    float4 round_rest;  // z w: g h of the transform (perspective, 0 in 2D)
};
#ifdef VULKAN_CHECK
[[vk::binding(0, 0)]]
#endif
StructuredBuffer<Clip> clips : register(t0);
#endif

// Dual-source blending: target = out_color + target * (1 - out_blend), per
// channel. Only the LCD variant has out_blend. For everything but LCD text
// it is the alpha in every channel, which is plain premultiplied source-over.
struct PsOut {
    float4 out_color : SV_Target0;
#ifdef LCD
    float4 out_blend : SV_Target1;
#endif
};

static const uint KIND_RECT = 0u;
static const uint KIND_MASK = 1u;
static const uint KIND_COLOR = 2u;
static const uint KIND_SHADOW = 3u;
static const uint KIND_TARGET = 4u; // a render target: u_color is its texture
static const uint KIND_LCD = 5u;    // LCD text: u_color holds a coverage per channel
static const uint KIND_LAYER = 6u;  // the picture of a layer: u_color is a pool texture (EFFECTS only)
static const uint KIND_BLUR = 7u;   // one pass of a Gaussian blur over a pool texture (EFFECTS only)
static const uint KIND_LOCAL = 0x100u;       // the instance is in local pixels
static const uint KIND_TRANSFORMED = 0x200u; // the group has a transform
static const uint CLIP_SHIFT = 16u;          // with a transform, the clip index sits above the kind
static const uint KIND_JOIN_SHIFT = 10u;     // four bits from here: a tile shares its left, top, right, bottom edge

// Text coverage with its contrast exponent (see rf-render/src/glyph.rs).
// `gamma` is 0 for none: path masks, and text whose color needs none.
float text_coverage(float coverage, float gamma) {
    return gamma > 0.0 ? pow(coverage, gamma) : coverage;
}

#ifdef LCD
// LCD text: the color page holds the coverage of each color channel. It is
// never inside a transform (the stripes of the screen do not turn with it).
void lcd_text(int2 texel, float4 tint, float gamma, out float4 color, out float4 blend) {
    float3 coverage = u_color.Load(int3(texel, 0)).rgb;
    if (gamma > 0.0) {
        coverage = pow(coverage, float3(gamma, gamma, gamma));
    }
    // the alpha channel of the target follows the green (middle) stripe
    color = tint * coverage.rgbg;
    blend = tint.a * coverage.rgbg;
}
#endif

// Part of the pixel at center `p` that is inside the rectangle `r`. Exact.
float box_coverage(float2 p, float4 r) {
    float2 c = clamp(min(p + 0.5, r.zw) - max(p - 0.5, r.xy), 0.0, 1.0);
    return c.x * c.y;
}

// Part of a pixel that is inside a half plane. `n` is the unit normal of the
// edge (both parts >= 0) and `inside` the distance from the pixel center to
// the edge, positive inside. Exact: the area is a triangle near the ends
// and a trapezoid in between.
float half_plane_coverage(float2 n, float inside) {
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
float round_coverage(float2 p, float4 r, float radius) {
    float box = box_coverage(p, r);
    // position relative to the center of the nearest corner circle
    float2 q = abs(p - (r.xy + r.zw) * 0.5) - (r.zw - r.xy) * 0.5 + radius;
    if (radius <= 0.0 || q.x <= 0.0 || q.y <= 0.0) {
        return box;
    }
    float dist = length(q);
    return min(box, half_plane_coverage(q / dist, radius - dist));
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
float shadow_row(float x, float y, float sigma, float corner, float2 half_size) {
    float delta = min(half_size.y - corner - abs(y), 0.0);
    float curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    float k = 0.70710678 / sigma;
    return (0.5 + 0.5 * erf1((x + curved) * k)) - (0.5 + 0.5 * erf1((x - curved) * k));
}
float shadow_alpha(float2 p, float4 r, float radius, float sigma) {
    float2 half_size = (r.zw - r.xy) * 0.5;
    float corner = max(min(radius, min(half_size.x, half_size.y)), 0.0);
    float2 q = p - (r.xy + r.zw) * 0.5;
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
float4 target_color(float2 at, float2 dx, float2 dy) {
    float2 size = v_rect.zw - v_rect.xy;
    float2 uv = (at - v_rect.xy) / size;
    float4 color;
    if (v_shape.x > 0.0) {
        color = u_color.SampleGrad(u_linear, uv, dx / size, dy / size);
    } else {
        color = u_color.SampleLevel(u_linear, uv, 0.0);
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
static float4 inverse;

// Part of the pixel inside a half plane given in local pixels: `n` is its
// unit normal there and `inside` the distance to the edge, positive inside.
float local_half_plane(float2 n, float inside) {
    // the same half plane in device pixels
    float2 g = float2(dot(inverse.xy, n), dot(inverse.zw, n));
    float len = length(g);
    return half_plane_coverage(abs(g) / len, inside / len);
}

// Part of the pixel between two parallel edges `half_size` away from the
// center line. `d` is the signed distance from the center line along `n`.
float local_slab(float2 n, float half_size, float d) {
    return max(local_half_plane(n, half_size - d) + local_half_plane(n, half_size + d) - 1.0, 0.0);
}

// Part of the pixel inside a rounded rectangle. `q` is the pixel center in
// local pixels. Exact on edges, very close in corners.
float local_round_coverage(float2 q, float4 r, float radius) {
    float2 half_size = (r.zw - r.xy) * 0.5;
    float2 d = q - (r.xy + r.zw) * 0.5;
    float box = local_slab(float2(1.0, 0.0), half_size.x, d.x) * local_slab(float2(0.0, 1.0), half_size.y, d.y);
    float2 c = abs(d) - half_size + radius; // relative to the center of the nearest corner circle
    if (radius <= 0.0 || c.x <= 0.0 || c.y <= 0.0) {
        return box;
    }
    float dist = length(c);
    return min(box, local_half_plane(c / dist * sign(d), radius - dist));
}

// A sprite read at a local position with bilinear filtering. Texels outside
// the sprite count as empty, so neighbors in the atlas never show.
//
// A tile of a large image shares edges with other tiles (KIND_JOIN_SHIFT).
// Past such an edge the atlas holds one more texel, the next tile's, and
// the filter reads it. A pixel on the edge is drawn by the one tile its
// center is in. So the tiles join with no seam.
float4 filtered(Texture2D page, float2 q) {
    uint join = v_kind >> KIND_JOIN_SHIFT;
    int4 joined = int4(join & 1u, (join >> 1u) & 1u, (join >> 2u) & 1u, (join >> 3u) & 1u); // left top right bottom
    if ((joined.x != 0 && q.x < v_rect.x) || (joined.y != 0 && q.y < v_rect.y) || (joined.z != 0 && q.x >= v_rect.z) || (joined.w != 0 && q.y >= v_rect.w)) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    float2 f = q - v_rect.xy - 0.5; // in texels from the sprite's first texel center
    int2 base = int2(floor(f));
    float2 w = f - floor(f);
    int2 size = int2(v_rect.zw - v_rect.xy);
    int2 origin = v_texel + int2(v_rect.xy);
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    for (int i = 0; i < 4; i++) {
        int2 o = int2(i & 1, i >> 1);
        int2 t = base + o;
        if (all(t >= -joined.xy) && all(t < size + joined.zw)) {
            float2 k = lerp(1.0 - w, w, float2(o));
            sum += page.Load(int3(origin + t, 0)) * (k.x * k.y);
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
float2 perspective_to_local(float2 p, Clip clip) {
    float3 c0 = float3(clip.transform.xy, clip.round_rest.z);
    float3 c1 = float3(clip.transform.zw, clip.round_rest.w);
    float3 c2 = float3(clip.rest.xy, clip.rest.w);
    float3 r0 = cross(c1, c2);
    float3 r1 = cross(c2, c0);
    float3 r2 = cross(c0, c1);
    float3 at = float3(p, 1.0);
    float w = dot(r2, at);
    float2 q = float2(dot(r0, at), dot(r1, at)) / w;
    inverse = float4(r0.x - q.x * r2.x, r1.x - q.y * r2.x, r0.y - q.x * r2.y, r1.y - q.y * r2.y) / w;
    return q;
}

// The pixel center `p` in the local pixels of the group `clip`. Sets `inverse`.
float2 to_local(float2 p, Clip clip) {
    if (any(clip.round_rest.zw != float2(0.0, 0.0))) {
        return perspective_to_local(p, clip);
    }
    float2 ax = clip.transform.xy; // where the local x and y axes go
    float2 ay = clip.transform.zw;
    inverse = float4(ay.y, -ax.y, -ay.x, ax.x) / (ax.x * ay.y - ax.y * ay.x);
    float2 d = p - clip.rest.xy;
    return inverse.xy * d.x + inverse.zw * d.y;
}

// The part of the pixel that the clips of a group with a transform leave.
// `q` is the pixel center in local pixels (`to_local`). Changes `inverse`.
float transformed_clip(float2 p, float2 q, Clip clip) {
    float inside = local_round_coverage(q, clip.local, 0.0);
    // The rounded clip is in the pixels it was pushed in. A transform pushed
    // after it does not change them: look at the clip from there, so its
    // corners stay round at any angle.
    float4 space = clip.round_space;
    float2 from = p;
    float radius = v_clip_radius;
    if (radius < 0.0) {
        // The clip was pushed inside a transform with perspective: its
        // pixels are reached from the local ones (see `Clip::radius`).
        from = q;
        radius = -radius;
        inverse = float4(space.xy * inverse.x + space.zw * inverse.y, space.xy * inverse.z + space.zw * inverse.w);
    } else {
        inverse = space;
    }
    float2 in_round = space.xy * from.x + space.zw * from.y + clip.round_rest.xy;
    inside = min(inside, local_round_coverage(in_round, v_clip_round, radius));
    return min(inside, box_coverage(p, v_clip_bounds));
}

float4 transformed(float2 p) {
    uint kind = v_kind & 0xFFu;
    Clip clip = clips[v_kind >> CLIP_SHIFT];
    float2 q = to_local(p, clip); // the pixel center in local pixels
    float4 color;
    if ((v_kind & KIND_LOCAL) == 0u) {
        // a sprite drawn for this transform: device pixels, as without one
        if (kind == KIND_MASK) {
            color = v_color0 * text_coverage(u_mask.Load(int3(int2(p) + v_texel, 0)).r, v_shape.x);
        } else if (kind == KIND_TARGET) {
            color = target_color(p, float2(1.0, 0.0), float2(0.0, 1.0));
        } else {
            color = u_color.Load(int3(int2(p) + v_texel, 0)) * v_color0;
        }
    } else if (kind == KIND_RECT) {
        float radius = v_shape.x;
        float width = v_shape.y;
        float outer = local_round_coverage(q, v_rect, radius);
        float inner = outer;
        if (width > 0.0) {
            inner = local_round_coverage(q, float4(v_rect.xy + width, v_rect.zw - width), max(radius - width, 0.0));
        }
        float t = clamp((q.y - v_rect.y) / (v_rect.w - v_rect.y), 0.0, 1.0);
        float4 fill = lerp(v_color0, v_color1, t) * outer;
        float4 border = v_border * (outer - inner);
        color = border + fill * (1.0 - border.a);
    } else if (kind == KIND_MASK) {
        color = v_color0 * text_coverage(filtered(u_mask, q).r, v_shape.x);
    } else if (kind == KIND_SHADOW) {
        float sigma = v_shape.y;
        float reach = 3.0 * sigma + 1.0;
        float4 box = v_rect + float4(reach, reach, -reach, -reach);
        color = v_color0 * (sigma < 0.01 ? local_round_coverage(q, box, v_shape.x) : shadow_alpha(q, box, v_shape.x, sigma));
    } else if (kind == KIND_TARGET) {
        color = target_color(q, inverse.xy, inverse.zw) * local_round_coverage(q, v_rect, 0.0);
    } else {
        color = filtered(u_color, q) * v_color0;
    }
    return color * transformed_clip(p, q, clip);
}

#endif

#ifdef EFFECTS
// ---- effect instances ---------------------------------------------------------
// The steps of rf-render/src/effect_cpu.rs, one pass each. A pool texture is
// read texel by texel (Load), so the sampler does not matter.

static const uint FLAG_BLEND_MASK = 0xFu; // the blend mode (with FLAG_BACKDROP)
static const uint FLAG_MATRIX = 0x10u;    // the next clip table entry is a colour matrix
static const uint FLAG_MASK = 0x20u;      // the alpha of u_mask multiplies the result
static const uint FLAG_BACKDROP = 0x40u;  // u_mask is a copy of what is below: blend onto it
static const uint FLAG_REPLACE = 0x80u;   // u_mask is a copy of what is below: replace it under the shape
static const uint FLAG_CLAMP = 0x100u;    // outside the texels that count: the nearest one (else transparent)
static const uint FLAG_DEVICE = 0x200u;   // read u_color by device pixel, also inside a transform
static const uint FLAG_RADII = 0x400u;    // the shape has a radius per corner: across in rest, down in round_space
static const uint FLAG_DOWN = 1u;         // KIND_BLUR: down (else across)

// The texel `t` of a pool texture. `texels` (x0 y0 x1 y1) are the ones that count.
float4 pool_texel(Texture2D page, int2 t, int4 texels, bool clamp_edge) {
    int2 inside = clamp(t, texels.xy, texels.zw - 1);
    if (!clamp_edge && any(inside != t)) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    return page.Load(int3(inside, 0));
}

// A pool texture at `at` (texels; whole numbers are texel corners) with
// bilinear filtering.
float4 pool_color(Texture2D page, float2 at, float4 texels, bool clamp_edge) {
    float2 f = at - 0.5;
    int2 base = int2(floor(f));
    float2 w = f - floor(f);
    int4 count = int4(texels);
    float4 top = lerp(pool_texel(page, base, count, clamp_edge), pool_texel(page, base + int2(1, 0), count, clamp_edge), w.x);
    float4 bottom = lerp(pool_texel(page, base + int2(0, 1), count, clamp_edge), pool_texel(page, base + int2(1, 1), count, clamp_edge), w.x);
    return lerp(top, bottom, w.y);
}

// One pass of the Gaussian: taps at whole texels, weights that sum to 1.
float4 blur_pass(int2 texel, uint flags) {
    float sigma = v_shape.x;
    int reach = int(ceil(3.0 * sigma));
    int2 dir = (flags & FLAG_DOWN) != 0u ? int2(0, 1) : int2(1, 0);
    int4 texels = int4(v_rect);
    bool clamp_edge = (flags & FLAG_CLAMP) != 0u;
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    float total = 0.0;
    for (int i = -reach; i <= reach; i++) {
        float weight = exp(-float(i * i) / (2.0 * sigma * sigma));
        sum += pool_texel(u_color, texel + dir * i, texels, clamp_edge) * weight;
        total += weight;
    }
    return sum / total;
}

// A colour matrix on a premultiplied color: `m` holds four rows of factors
// (bounds, round, local, transform) and the four constants (rest).
float4 color_matrix(float4 c, Clip m) {
    float4 s = float4(c.a > 0.0 ? min(c.rgb / c.a, 1.0) : float3(0.0, 0.0, 0.0), c.a);
    float4 o = clamp(float4(dot(m.bounds, s), dot(m.round_rect, s), dot(m.local, s), dot(m.transform, s)) + m.rest, 0.0, 1.0);
    return float4(o.rgb * o.a, o.a);
}

// The blend function B(cb, cs) of the separable blend modes (W3C
// Compositing and Blending). `cb` is the color below.
float3 hard_light(float3 cb, float3 cs) {
    float3 screen = cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0);
    return lerp(screen, cb * 2.0 * cs, step(cs, float3(0.5, 0.5, 0.5)));
}
float3 blend_function(uint mode, float3 cb, float3 cs) {
    float3 zero = float3(0.0, 0.0, 0.0);
    float3 one = float3(1.0, 1.0, 1.0);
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
        return lerp(lerp(dodge, one, step(one, cs)), zero, step(cb, zero));
    } else if (mode == 7u) { // color-burn
        float3 burn = 1.0 - min((1.0 - cb) / max(cs, 1e-6), 1.0);
        return lerp(lerp(burn, zero, step(cs, zero)), one, step(one, cb));
    } else if (mode == 8u) { // hard-light
        return hard_light(cb, cs);
    } else if (mode == 9u) { // soft-light
        float3 d = lerp(sqrt(cb), ((16.0 * cb - 12.0) * cb + 4.0) * cb, step(cb, float3(0.25, 0.25, 0.25)));
        return lerp(cb + (2.0 * cs - 1.0) * (d - cb), cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb), step(cs, float3(0.5, 0.5, 0.5)));
    } else if (mode == 10u) { // difference
        return abs(cb - cs);
    } else if (mode == 11u) { // exclusion
        return cb + cs - 2.0 * cb * cs;
    }
    return cs;
}

// Premultiplied `src` blended onto premultiplied `dst`:
// co = cs (1 - ab) + cb (1 - as) + as ab B(Cb, Cs), ao = as + ab - as ab.
float4 blend_onto(uint mode, float4 src, float4 dst) {
    float3 cs = src.a > 0.0 ? min(src.rgb / src.a, 1.0) : float3(0.0, 0.0, 0.0);
    float3 cb = dst.a > 0.0 ? min(dst.rgb / dst.a, 1.0) : float3(0.0, 0.0, 0.0);
    float3 color = src.rgb * (1.0 - dst.a) + dst.rgb * (1.0 - src.a) + src.a * dst.a * blend_function(mode, cb, cs);
    return float4(color, src.a + dst.a - src.a * dst.a);
}

// ---- styled boxes and box shadows ---------------------------------------------
// A box with a radius per corner (quarter ellipses), a gradient fill and a
// border per side, and a box shadow with such corners. The numbers are in
// the clip table (see rf-render/src/gpu/boxes.rs); the shapes are the ones
// of rf-render/src/styled.rs.

static const uint KIND_BOX = 8u;         // a box with a radius per corner, a gradient, a border per side
static const uint KIND_BOX_SHADOW = 9u;  // a box shadow with a radius per corner, outside or inside
static const uint BOX_FILL_MASK = 3u;    // 0: v_color0, 1: linear gradient, 2: radial gradient
static const uint BOX_REPEAT = 4u;       // the gradient repeats
static const uint BOX_SIDE_COLORS = 8u;  // the next entry has a color per side (else v_border)
static const uint BOX_PATTERN = 16u;     // a side is dashed or dotted
static const uint BOX_BORDER = 32u;      // there is a border
static const uint SHADOW_INSIDE = 1u;    // an inset shadow: only inside the cut box
static const uint SHADOW_OUTSIDE = 2u;   // nothing under the cut box

// The pixel center in the pixels of the instance's shape. Sets `inverse`.
float2 box_space(float2 p) {
    if ((v_kind & KIND_LOCAL) != 0u) {
        return to_local(p, clips[v_kind >> CLIP_SHIFT]);
    }
    inverse = float4(1.0, 0.0, 0.0, 1.0);
    return p;
}

// The part of the pixel the clips leave. Call it last: it changes `inverse`.
float box_clip(float2 p, float2 q) {
    if ((v_kind & KIND_LOCAL) != 0u) {
        return transformed_clip(p, q, clips[v_kind >> CLIP_SHIFT]);
    }
    return min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
}

// Part of the pixel inside a box whose corners are quarter ellipses. `rx`
// and `ry` are the radii across and down: top left, top right, bottom
// right, bottom left. Exact on the straight edges, very close on the curves.
float radii_coverage(float2 q, float4 r, float4 rx, float4 ry) {
    float2 half_size = (r.zw - r.xy) * 0.5;
    if (half_size.x <= 0.0 || half_size.y <= 0.0) {
        return 0.0;
    }
    float2 d = q - (r.xy + r.zw) * 0.5;
    float box = local_slab(float2(1.0, 0.0), half_size.x, d.x) * local_slab(float2(0.0, 1.0), half_size.y, d.y);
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
            return min(box, local_half_plane(normalize(g) * dir, -dist));
        }
    }
    return box;
}

// The premultiplied color of stop `i` of a gradient. Five stops sit in
// each clip table entry from `base` on.
float4 box_stop(uint base, int i) {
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
float4 box_fill(float2 q, Clip e, uint base, uint flags) {
    uint kind = flags & BOX_FILL_MASK;
    if (kind == 0u) {
        return v_color0;
    }
    float t;
    if (kind == 1u) {
        float2 along = e.rest.zw - e.rest.xy; // from the first point to the second
        t = dot(q - e.rest.xy, along) / max(dot(along, along), 1e-12);
    } else {
        t = length((q - e.rest.xy) / max(e.rest.zw, float2(1e-6, 1e-6)));
    }
    int count = int(e.round_rest.x);
    float o0 = box_stop_at(base, 0);
    float4 c0 = box_stop(base, 0);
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
        float4 c1 = box_stop(base, i);
        if (t <= o1) {
            return lerp(c0, c1, (t - o0) / max(o1 - o0, 1e-6));
        }
        c0 = c1;
        o0 = o1;
    }
    return c0;
}

// How much of a dashed (style 1) or dotted (style 2) side shows at `q`:
// 0 to 1. `side`: 0 top, 1 right, 2 bottom, 3 left; `width` is its width.
float side_pattern(int side, float style, float2 q, float4 r, float width) {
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
    float dist = length(float2(along - (first + i * dot_step), deep - width * 0.5));
    return clamp((width * 0.5 - dist) / unit + 0.5, 0.0, 1.0);
}

// The border of a box at `q`, before the ring's shape cuts it:
// premultiplied. The side a pixel belongs to is the one it is least deep
// in, counted in widths of each side, so two sides meet on the line from
// the outer corner to the inner corner. `w`: the widths, top right bottom left.
float4 box_border(float2 q, float4 r, float4 w, Clip e, uint index, uint flags) {
    if ((flags & (BOX_SIDE_COLORS | BOX_PATTERN)) == 0u) {
        return v_border;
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
    float4 result = float4(0.0, 0.0, 0.0, 0.0);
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
        float4 color = v_border;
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
float4 styled_box(float2 p, uint flags) {
    uint index = uint(v_texel.x);
    Clip e = clips[index];
    float2 q = box_space(p);
    float4 r = e.bounds;
    float outer = radii_coverage(q, r, e.round_rect, e.local);
    uint base = index + ((flags & BOX_SIDE_COLORS) != 0u ? 2u : 1u);
    float4 color = box_fill(q, e, base, flags) * outer;
    if ((flags & BOX_BORDER) != 0u) {
        float4 w = e.transform;
        float4 inside = float4(r.xy + w.wx, r.zw - w.yz);
        float inner = min(outer, radii_coverage(q, inside, max(e.round_rect - w.wyyw, 0.0), max(e.local - w.xxzz, 0.0)));
        float4 border = box_border(q, r, w, e, index, flags) * (outer - inner);
        color = border + color * (1.0 - border.a); // border over fill
    }
    return color * box_clip(p, q);
}

// How far a blurred box reaches to one side in the row `top` below its top
// edge and `bottom` above its bottom edge. `above` and `below` are the
// radii (across, down) of that side's upper and lower corner.
float radii_reach(float top, float bottom, float half_width, float2 above, float2 below) {
    float2 rad = float2(0.0, 0.0);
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
float radii_shadow_row(float x, float y, float sigma, float2 half_size, float4 rx, float4 ry) {
    float top = half_size.y + y;
    float bottom = half_size.y - y;
    float left = radii_reach(top, bottom, half_size.x, float2(rx.x, ry.x), float2(rx.w, ry.w));
    float right = radii_reach(top, bottom, half_size.x, float2(rx.y, ry.y), float2(rx.z, ry.z));
    float k = 0.70710678 / sigma;
    return 0.5 * erf1((x + left) * k) - 0.5 * erf1((x - right) * k);
}

// How dark the blurred box `r` is at `q` (the method of `shadow_alpha`).
float radii_shadow(float2 q, float4 r, float4 rx, float4 ry, float sigma) {
    if (sigma < 0.01) {
        return radii_coverage(q, r, rx, ry);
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

// A box shadow (KIND_BOX_SHADOW): the blurred shape, or what is not in it
// (an inset shadow), with the cut box left out or kept.
float4 box_shadow(float2 p, uint flags) {
    Clip e = clips[uint(v_texel.x)];
    float2 q = box_space(p);
    float alpha = radii_shadow(q, e.bounds, e.round_rect, e.local, e.round_rest.x);
    if ((flags & (SHADOW_INSIDE | SHADOW_OUTSIDE)) != 0u) {
        float cut = radii_coverage(q, e.transform, e.rest, e.round_space);
        alpha = (flags & SHADOW_INSIDE) != 0u ? (1.0 - alpha) * cut : alpha * (1.0 - cut);
    }
    return v_color0 * (alpha * box_clip(p, q));
}

// An effect instance: v_texel.x is the index of its parameters in the clip
// table, v_texel.y its flags.
float4 effect(float2 p) {
    uint flags = uint(v_texel.y);
    uint what = v_kind & 0xFFu;
    if (what == KIND_BLUR) {
        return blur_pass(int2(p), flags);
    }
    if (what == KIND_BOX) {
        return styled_box(p, flags);
    }
    if (what == KIND_BOX_SHADOW) {
        return box_shadow(p, flags);
    }
    // where the textures are read, and how much of the pixel the shape and the clip cover
    float2 at = p;
    float cover;
    uint index = uint(v_texel.x);
    Clip e = clips[index];
    bool corners = (flags & FLAG_RADII) != 0u;
    if ((v_kind & KIND_LOCAL) != 0u) {
        Clip clip = clips[v_kind >> CLIP_SHIFT];
        float2 q = to_local(p, clip);
        cover = corners ? radii_coverage(q, v_rect, e.rest, e.round_space) : local_round_coverage(q, v_rect, v_shape.x);
        cover *= transformed_clip(p, q, clip);
        at = (flags & FLAG_DEVICE) != 0u ? p : q;
    } else {
        if (corners) {
            inverse = float4(1.0, 0.0, 0.0, 1.0);
            cover = radii_coverage(p, v_rect, e.rest, e.round_space);
        } else {
            cover = round_coverage(p, v_rect, v_shape.x);
        }
        cover *= min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    }
    float4 color = pool_color(u_color, at * e.bounds.xy + e.bounds.zw, e.round_rect, (flags & FLAG_CLAMP) != 0u);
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
    float4 below = pool_color(u_mask, p * e.local.xy + e.local.zw, e.transform, true);
    if ((flags & FLAG_REPLACE) != 0u) {
        return lerp(below, color, cover);
    }
    return blend_onto(flags & FLAG_BLEND_MASK, color * cover, below);
}
#endif

PsOut main(PsIn input) {
    v_rect = input.v_rect;
    v_shape = input.v_shape;
    v_color0 = input.v_color0;
    v_color1 = input.v_color1;
    v_border = input.v_border;
    v_clip_bounds = input.v_clip_bounds;
    v_clip_round = input.v_clip_round;
    v_clip_radius = input.v_clip_radius;
    v_kind = input.v_kind;
    v_texel = input.v_texel;
    PsOut output;
    float2 p = input.position.xy; // the pixel center
#ifdef EFFECTS
    if ((v_kind & 0xFFu) >= KIND_LAYER) {
        output.out_color = effect(p);
#ifdef LCD
        output.out_blend = output.out_color.aaaa;
#endif
        return output;
    }
#endif
#ifdef TRANSFORMS
    if (v_kind >= KIND_LOCAL) {
        output.out_color = transformed(p);
#ifdef LCD
        output.out_blend = output.out_color.aaaa;
#endif
        return output;
    }
#endif
    float4 color;
    if (v_kind == KIND_RECT) {
        float radius = v_shape.x;
        float width = v_shape.y;
        float outer = round_coverage(p, v_rect, radius);
        // The border is the outer shape minus the inner shape.
        float inner = outer;
        if (width > 0.0) {
            inner = round_coverage(p, float4(v_rect.xy + width, v_rect.zw - width), max(radius - width, 0.0));
        }
        float t = clamp((p.y - v_rect.y) / (v_rect.w - v_rect.y), 0.0, 1.0);
        float4 fill = lerp(v_color0, v_color1, t) * outer;
        float4 border = v_border * (outer - inner);
        color = border + fill * (1.0 - border.a); // border over fill
    } else if (v_kind == KIND_MASK) {
        color = v_color0 * text_coverage(u_mask.Load(int3(int2(p) + v_texel, 0)).r, v_shape.x);
#ifdef LCD
    } else if (v_kind == KIND_LCD) {
        float4 blend;
        lcd_text(int2(p) + v_texel, v_color0, v_shape.x, color, blend);
        float lcd_clip = min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
        output.out_color = color * lcd_clip;
        output.out_blend = blend * lcd_clip;
        return output;
#endif
    } else if (v_kind == KIND_SHADOW) {
        float sigma = v_shape.y;
        float reach = 3.0 * sigma + 1.0;
        color = v_color0 * shadow_alpha(p, v_rect + float4(reach, reach, -reach, -reach), v_shape.x, sigma);
    } else if (v_kind == KIND_TARGET) {
        color = target_color(p, float2(1.0, 0.0), float2(0.0, 1.0));
    } else {
        color = u_color.Load(int3(int2(p) + v_texel, 0)) * v_color0; // the tint: white with the opacity
    }
    float clip = min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    output.out_color = color * clip;
#ifdef LCD
    output.out_blend = color.aaaa * clip;
#endif
    return output;
}
