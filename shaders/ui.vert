#version 450
// The UI vertex shader. One instance is one quad (see rf-render::gpu::Instance).
// It draws 4 vertices per instance as a triangle strip.
// All positions are device pixels, y down, origin top left.

layout(push_constant) uniform Push {
    vec2 viewport; // target size in pixels
} push;

struct Clip {
    vec4 bounds; // x0 y0 x1 y1
    vec4 round;  // x0 y0 x1 y1 of the rounded clip
    vec4 radius; // x = corner radius of `round`
};
layout(std430, set = 0, binding = 0) readonly buffer Clips {
    Clip clips[];
};

layout(location = 0) in vec4 in_rect;      // x0 y0 x1 y1
layout(location = 1) in vec2 in_shape;     // corner radius, border width
layout(location = 2) in vec4 in_color0;    // straight alpha
layout(location = 3) in vec4 in_color1;
layout(location = 4) in vec4 in_border;
layout(location = 5) in uvec2 in_clip_kind; // clip index, kind
layout(location = 6) in uvec2 in_uv;        // top left texel in the atlas page

layout(location = 0) flat out vec4 v_rect;
layout(location = 1) flat out vec2 v_shape;
layout(location = 2) flat out vec4 v_color0; // premultiplied from here on
layout(location = 3) flat out vec4 v_color1;
layout(location = 4) flat out vec4 v_border;
layout(location = 5) flat out vec4 v_clip_bounds;
layout(location = 6) flat out vec4 v_clip_round;
layout(location = 7) flat out float v_clip_radius;
layout(location = 8) flat out uint v_kind;
layout(location = 9) flat out ivec2 v_texel; // add the pixel position to get the texel

const uint KIND_RECT = 0u;

vec4 premultiply(vec4 c) {
    return vec4(c.rgb * c.a, c.a);
}

void main() {
    Clip clip = clips[in_clip_kind.x];
    v_rect = in_rect;
    v_shape = in_shape;
    v_color0 = premultiply(in_color0);
    v_color1 = premultiply(in_color1);
    v_border = premultiply(in_border);
    v_clip_bounds = clip.bounds;
    v_clip_round = clip.round;
    v_clip_radius = clip.radius.x;
    v_kind = in_clip_kind.y;
    v_texel = ivec2(in_uv) - ivec2(in_rect.xy);

    // A rectangle can cover part of a pixel whose center is outside it, so
    // its quad grows by half a pixel. Sprites sit on whole pixels.
    float grow = v_kind == KIND_RECT ? 0.5 : 0.0;
    vec2 corner = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1);
    vec2 pos = mix(in_rect.xy - grow, in_rect.zw + grow, corner);
    gl_Position = vec4(pos / push.viewport * 2.0 - 1.0, 0.0, 1.0);
}
