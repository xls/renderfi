#version 450
// The UI fragment shader: rectangles from analytic coverage (no geometry for
// corners or borders), sprites from the atlas, all cut by the clip. The output is premultiplied alpha.
//
// Translated by hand to MSL in shaders/msl/ui.metal, to HLSL in shaders/hlsl
// and to WGSL in shaders/wgsl: keep the functions there in sync with this file
// (the lists are at their heads; crates/rf-d3d12/tests/shader_sync.rs checks
// the HLSL and the WGSL).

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

// This file is compiled twice: plain, and with TRANSFORMS for batches that
// have an instance inside a transform. The transform code is never run for
// other instances, but its mere presence makes every pixel slower.
#ifdef TRANSFORMS
// The clip table (see ui.vert). Only read for instances with a transform.
struct Clip {
    vec4 bounds;
    vec4 round;
    vec4 local;
    vec4 transform;
    vec4 rest;
    vec4 round_space;
    vec4 round_rest;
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
layout(location = 0, index = 1) out vec4 out_blend;

const uint KIND_RECT = 0u;
const uint KIND_MASK = 1u;
const uint KIND_COLOR = 2u;
const uint KIND_SHADOW = 3u;
const uint KIND_TARGET = 4u; // a render target: u_color is its texture
const uint KIND_LCD = 5u;    // LCD text: u_color holds a coverage per channel
const uint KIND_LOCAL = 0x100u;       // the instance is in local pixels
const uint KIND_TRANSFORMED = 0x200u; // the group has a transform
const uint CLIP_SHIFT = 16u;          // with a transform, the clip index sits above the kind
const uint KIND_JOIN_SHIFT = 10u;     // four bits from here: a tile shares its left, top, right, bottom edge


// Text coverage with its contrast exponent (see rf-render/src/glyph.rs).
// `gamma` is 0 for none: path masks, and text whose color needs none.
float text_coverage(float coverage, float gamma) {
    return gamma > 0.0 ? pow(coverage, gamma) : coverage;
}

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
    float box = box_coverage(p, r);
    // position relative to the center of the nearest corner circle
    vec2 q = abs(p - (r.xy + r.zw) * 0.5) - (r.zw - r.xy) * 0.5 + radius;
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
    float step = (end - start) / 4.0;
    float t = start + step * 0.5;
    float value = 0.0;
    for (int i = 0; i < 4; i++) {
        value += shadow_row(q.x, q.y - t, sigma, corner, half_size) * gaussian(t, sigma) * step;
        t += step;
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

// Device to local pixels (a b c d), set by `transformed`.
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
    float box = local_slab(vec2(1.0, 0.0), half_size.x, d.x) * local_slab(vec2(0.0, 1.0), half_size.y, d.y);
    vec2 c = abs(d) - half_size + radius; // relative to the center of the nearest corner circle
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

vec4 transformed(vec2 p) {
    uint kind = v_kind & 0xFFu;
    Clip clip = clips[v_kind >> CLIP_SHIFT];
    vec2 ax = clip.transform.xy; // where the local x and y axes go
    vec2 ay = clip.transform.zw;
    inverse = vec4(ay.y, -ax.y, -ay.x, ax.x) / (ax.x * ay.y - ax.y * ay.x);
    vec2 d = p - clip.rest.xy;
    vec2 q = inverse.xy * d.x + inverse.zw * d.y; // the pixel center in local pixels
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
        vec4 fill = mix(v_color0, v_color1, t) * outer;
        vec4 border = v_border * (outer - inner);
        color = border + fill * (1.0 - border.a);
    } else if (kind == KIND_MASK) {
        color = v_color0 * text_coverage(filtered(u_mask, q).r, v_shape.x);
    } else if (kind == KIND_SHADOW) {
        float sigma = v_shape.y;
        float reach = 3.0 * sigma + 1.0;
        vec4 box = v_rect + vec4(reach, reach, -reach, -reach);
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
    vec2 in_round = inverse.xy * p.x + inverse.zw * p.y + clip.round_rest.xy;
    inside = min(inside, local_round_coverage(in_round, v_clip_round, v_clip_radius));
    return color * min(inside, box_coverage(p, v_clip_bounds));
}

#endif

void main() {
    vec2 p = gl_FragCoord.xy; // the pixel center
#ifdef TRANSFORMS
    if (v_kind >= KIND_LOCAL) {
        out_color = transformed(p);
        out_blend = out_color.aaaa;
        return;
    }
#endif
    vec4 color;
    vec4 blend;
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
        vec4 fill = mix(v_color0, v_color1, t) * outer;
        vec4 border = v_border * (outer - inner);
        color = border + fill * (1.0 - border.a); // border over fill
    } else if (v_kind == KIND_MASK) {
        color = v_color0 * text_coverage(texelFetch(u_mask, ivec2(p) + v_texel, 0).r, v_shape.x);
    } else if (v_kind == KIND_LCD) {
        lcd_text(ivec2(p) + v_texel, v_color0, v_shape.x, color, blend);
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
    if (v_kind != KIND_LCD) {
        blend = color.aaaa;
    }
    out_color = color * clip;
    out_blend = blend * clip;
}
