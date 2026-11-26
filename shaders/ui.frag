#version 450
// The UI fragment shader: rectangles from analytic coverage (no geometry for
// corners or borders), sprites from the atlas, all cut by the clip. The output is premultiplied alpha.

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

// Dual-source blending: target = out_color + target * (1 - out_blend), per
// channel. For everything but LCD text out_blend is the alpha in every
// channel, which is plain premultiplied source-over.
layout(location = 0, index = 0) out vec4 out_color;
layout(location = 0, index = 1) out vec4 out_blend;

const uint KIND_RECT = 0u;
const uint KIND_MASK = 1u;
const uint KIND_COLOR = 2u;
const uint KIND_SHADOW = 3u;
const uint KIND_LCD = 5u;
const uint KIND_TARGET = 4u; // a render target: u_color is its texture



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

// LCD text (see rf-render/src/glyph.rs): the color page holds the coverage of
// each color channel. `gamma` is the coverage exponent, 0 for none.
void lcd_text(ivec2 texel, vec4 tint, float gamma, out vec4 color, out vec4 blend) {
    vec3 coverage = texelFetch(u_color, texel, 0).rgb;
    if (gamma > 0.0) {
        coverage = pow(coverage, vec3(gamma));
    }
    // the alpha channel of the target follows the green (middle) stripe
    color = tint * coverage.rgbg;
    blend = tint.a * coverage.rgbg;
}

// Gray text and path masks: one coverage value from the mask page.
float mask_coverage(ivec2 texel, float gamma) {
    float coverage = texelFetch(u_mask, texel, 0).r;
    return gamma > 0.0 ? pow(coverage, gamma) : coverage;
}

void main() {
    vec2 p = gl_FragCoord.xy; // the pixel center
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
        color = v_color0 * mask_coverage(ivec2(p) + v_texel, v_shape.x);
    } else if (v_kind == KIND_LCD) {
        lcd_text(ivec2(p) + v_texel, v_color0, v_shape.x, color, blend);
    } else if (v_kind == KIND_SHADOW) {
        float sigma = v_shape.y;
        float reach = 3.0 * sigma + 1.0;
        color = v_color0 * shadow_alpha(p, v_rect + vec4(reach, reach, -reach, -reach), v_shape.x, sigma);
    } else if (v_kind == KIND_TARGET) {
        // stretched over the rectangle; texel for pixel when the sizes are equal
        color = textureLod(u_color, (p - v_rect.xy) / (v_rect.zw - v_rect.xy), 0.0);
    } else {
        color = texelFetch(u_color, ivec2(p) + v_texel, 0);
    }
    float clip = min(box_coverage(p, v_clip_bounds), round_coverage(p, v_clip_round, v_clip_radius));
    if (v_kind != KIND_LCD) {
        blend = color.aaaa;
    }
    out_color = color * clip;
    out_blend = blend * clip;
}
