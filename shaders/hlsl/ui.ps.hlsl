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
//   transformed             transformed           (only with TRANSFORMS)
//   main                    main
//
// Variants (defines):
//   (none)       the plain shader: nearly every batch
//   TRANSFORMS   batches with an instance inside a transform. The transform
//                code is never run for other instances, but its mere
//                presence makes every pixel slower.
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

#ifdef TRANSFORMS
// The clip table (see ui.vs.hlsl). Only read for instances with a transform.
struct Clip {
    float4 bounds;
    float4 round_rect;
    float4 local;
    float4 transform;
    float4 rest;
    float4 round_space;
    float4 round_rest;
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

// Device to local pixels (a b c d), set by `transformed`.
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

float4 transformed(float2 p) {
    uint kind = v_kind & 0xFFu;
    Clip clip = clips[v_kind >> CLIP_SHIFT];
    float2 ax = clip.transform.xy; // where the local x and y axes go
    float2 ay = clip.transform.zw;
    inverse = float4(ay.y, -ax.y, -ay.x, ax.x) / (ax.x * ay.y - ax.y * ay.x);
    float2 d = p - clip.rest.xy;
    float2 q = inverse.xy * d.x + inverse.zw * d.y; // the pixel center in local pixels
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
    float inside = local_round_coverage(q, clip.local, 0.0);
    // The rounded clip is in the pixels it was pushed in. A transform pushed
    // after it does not change them: look at the clip from there, so its
    // corners stay round at any angle.
    inverse = clip.round_space;
    float2 in_round = inverse.xy * p.x + inverse.zw * p.y + clip.round_rest.xy;
    inside = min(inside, local_round_coverage(in_round, v_clip_round, v_clip_radius));
    return color * min(inside, box_coverage(p, v_clip_bounds));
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
