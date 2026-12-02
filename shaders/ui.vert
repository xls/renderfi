#version 450
// The UI vertex shader. One instance is one quad (see rf-render::gpu::Instance).
// It draws 4 vertices per instance as a triangle strip.
// All positions are device pixels, y down, origin top left.
//
// This file is the source of the UI vertex shader in every language: the
// HLSL (shaders/hlsl/ui.vs.hlsl), MSL (shaders/msl/ui.metal) and WGSL
// (shaders/wgsl/ui.vert.wgsl) are made from it by rf-shadergen
// (`cargo run -p rf-shadergen`). It uses only the part of GLSL that
// rf-shadergen knows: see crates/rf-shadergen/src/lib.rs.

layout(push_constant) uniform Push {
    vec2 viewport; // target size in pixels
} push;

// The clip and the transform of a group of instances (rf-render::gpu::Clip).
// "Local pixels" are the pixels before the transform.
struct Clip {
    vec4 bounds;    // device pixels: x0 y0 x1 y1
    vec4 round_rect; // x0 y0 x1 y1 of the rounded clip, in the pixels it was pushed in
    vec4 local;     // local pixels: the clips inside the transform
    vec4 transform; // local to device pixels: a b c d
    vec4 rest;      // x y = e f of the transform, z = corner radius of `round_rect`, w = i of the transform (1 in 2D), 0 without one
    vec4 round_space; // device pixels to the pixels of `round_rect`: a b c d
    vec4 round_rest;  // x y = e f of `round_space`, z w = g h of the transform (perspective, 0 in 2D)
    vec4 cut;         // x = the entry with the lines that cut the group, 0 for none (see ui.frag); z w = where the group's pixel (0, 0) is in the target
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
// Where the pixel (0, 0) of the instance's group is in the target: whole
// pixels, (0, 0) for nearly everything. A small layer is drawn into a part
// of a texture it shares with other layers (rf-render/src/gpu/layers.rs,
// "Sheets"): its instances are the ones it would have in a texture of its
// own, and this moves them to its part.
layout(location = 10) flat out vec2 v_origin;

const uint KIND_RECT = 0u;
const uint KIND_SHADOW = 3u;          // a blurred rounded box
const uint KIND_LAYER = 6u;           // an effect instance (and KIND_BLUR = 7): see ui.frag
const uint KIND_LINE = 10u;           // a piece of a stroke: see rf-render/src/lines.rs
const uint KIND_LOCAL = 0x100u;       // the instance is in local pixels
const uint KIND_TRANSFORMED = 0x200u; // the group has a transform (set here for the fragment shader)
const uint CLIP_SHIFT = 16u;          // with a transform, the clip index sits above the kind

vec4 premultiply(vec4 c) {
    return vec4(c.rgb * c.a, c.a);
}

// A corner of a shape inside a transform with perspective (a 3D transform):
// the point on screen is (x', y') / w. The position goes out with its w, so
// the GPU cuts what is behind the eye. `local` is the corner in local
// pixels and `out_dir` (-1 or 1 each way) says which corner it is: every
// edge is pushed out by one pixel on screen, as without perspective.
vec4 perspective_corner(vec2 local, vec2 out_dir, Clip clip, vec2 origin) {
    vec2 ax = clip.transform.xy;
    vec2 ay = clip.transform.zw;
    vec2 persp = clip.round_rest.zw;
    vec2 h = ax * local.x + ay * local.y + clip.rest.xy; // x' y'
    float w = dot(persp, local) + clip.rest.w;
    float safe = abs(w) < 1e-6 ? 1e-6 : w;
    // where the local x and y axes go on screen at this corner
    vec2 at = h / safe;
    vec2 ux = normalize((ax - at * persp.x) / safe);
    vec2 uy = normalize((ay - at * persp.y) / safe);
    float k = 1.0 / max(abs(ux.x * uy.y - ux.y * uy.x), 0.1);
    h += (ux * out_dir.x + uy * out_dir.y) * (k * w);
    return vec4((h + origin * w) / push.viewport * 2.0 - w, 0.0, w);
}

// An offset to a neighbor of a line piece, sent as a color (see
// rf-render/src/lines.rs, `encode_offset`): x in G and B, y in A and R, in
// 1/32 pixel, two's complement.
vec2 line_offset(vec4 c) {
    vec4 b = floor(c * 255.0 + 0.5);
    float x = b.g * 256.0 + b.b;
    float y = b.a * 256.0 + b.r;
    x = x >= 32768.0 ? x - 65536.0 : x;
    y = y >= 32768.0 ? y - 65536.0 : y;
    return vec2(x, y) / 32.0;
}

// How far a line piece can draw from its center line (lines.rs, `reach`).
float line_reach(float half_width, float limit, uint flags) {
    return ((flags >> 4u) & 3u) == 1u ? half_width * max(limit, 1.0) : half_width;
}

void main() {
    Clip clip = clips[in_clip_kind.x];
    v_rect = in_rect;
    v_shape = in_shape;
    v_color0 = premultiply(in_color0);
    v_color1 = premultiply(in_color1);
    v_border = premultiply(in_border);
    v_clip_bounds = clip.bounds;
    v_clip_round = clip.round_rect;
    v_clip_radius = clip.rest.z;
    vec2 origin = clip.cut.zw;
    v_origin = origin;
    uint kind = in_clip_kind.y;
    // Without a transform the fragment shader gets what it always got. With
    // one it reads the rest from the clip table itself.
    v_kind = clip.rest.w != 0.0 ? kind | KIND_TRANSFORMED | (in_clip_kind.x << CLIP_SHIFT) : kind;
    // An effect instance has no sprite: its two numbers go on as they are.
    v_texel = (kind & 0xFFu) >= KIND_LAYER ? ivec2(in_uv) : ivec2(in_uv) - ivec2(in_rect.xy);

    vec2 corner = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1);
    if (kind == KIND_LINE) {
        // A piece of a line: `in_rect` is the box of its center line, and
        // flags 1 and 2 say which corners are its ends. The quad lies along
        // the piece, as far out as it can draw, plus two pixels (the soft edge,
        // and the corners of a bevel or miter seen from outside).
        uint flags = in_uv.y;
        bool ax = (flags & 1u) != 0u;
        bool ay = (flags & 2u) != 0u;
        vec2 a = vec2(ax ? in_rect.z : in_rect.x, ay ? in_rect.w : in_rect.y);
        vec2 b = vec2(ax ? in_rect.x : in_rect.z, ay ? in_rect.y : in_rect.w);
        // the neighbors: the point before `a` and the point after `b`
        v_color1 = vec4(a + line_offset(in_color1), b + line_offset(in_border));
        float e = line_reach(in_shape.x, in_shape.y, flags) + 2.0;
        vec2 ab = b - a;
        float len = length(ab);
        vec2 d = len > 0.0 ? ab / len : vec2(1.0, 0.0);
        vec2 n = vec2(-d.y, d.x);
        vec2 at = a + d * mix(-e, len + e, corner.x) + n * mix(-e, e, corner.y);
        gl_Position = vec4((at + origin) / push.viewport * 2.0 - 1.0, 0.0, 1.0);
        return;
    }
    vec2 pos;
    if ((kind & KIND_LOCAL) == 0u) {
        // A rectangle can cover part of a pixel whose center is outside it, so
        // its quad grows by half a pixel (so does a layer's). Sprites sit on whole pixels.
        float grow = (kind == KIND_RECT || kind == KIND_LAYER) ? 0.5 : 0.0;
        vec4 quad = vec4(in_rect.xy - grow, in_rect.zw + grow);
        if (kind == KIND_SHADOW && in_uv.x != 0u) {
            // A shadow under an opaque box is four strips around a hole
            // (rf-render/src/gpu/boxes.rs, `push_shadow`). The hole is this
            // far from the left and top edge (`in_uv`: 14 bits and 16 bits)
            // and from the right and bottom edge (`in_border`, 16 bits each).
            // The two top bits of `in_uv.x` say which strip this is.
            vec4 b = floor(in_border * 255.0 + 0.5);
            vec2 hole_min = in_rect.xy + vec2(float(in_uv.x & 0x3FFFu), float(in_uv.y));
            vec2 hole_max = in_rect.zw - vec2(b.g * 256.0 + b.b, b.a * 256.0 + b.r);
            uint strip = in_uv.x >> 14u;
            if (strip == 0u) {
                quad.w = hole_min.y; // above the hole
            } else if (strip == 1u) {
                quad.y = hole_max.y; // below it
            } else if (strip == 2u) {
                quad = vec4(in_rect.x, hole_min.y, hole_min.x, hole_max.y); // left of it
            } else {
                quad = vec4(hole_max.x, hole_min.y, in_rect.z, hole_max.y); // right of it
            }
        }
        pos = mix(quad.xy, quad.zw, corner);
    } else {
        // Move the corner with the transform, then push every edge out by one
        // pixel: soft edges and filtered sprites reach past the shape.
        vec2 local = mix(in_rect.xy, in_rect.zw, corner);
        vec2 ax = clip.transform.xy; // where the local x and y axes go
        vec2 ay = clip.transform.zw;
        vec2 ux = normalize(ax);
        vec2 uy = normalize(ay);
        float k = 1.0 / max(abs(ux.x * uy.y - ux.y * uy.x), 0.1); // more when the axes lean together
        vec2 out_dir = corner * 2.0 - 1.0;
        pos = ax * local.x + ay * local.y + clip.rest.xy + (ux * out_dir.x + uy * out_dir.y) * k;
        vec2 persp = clip.round_rest.zw;
        if (persp != vec2(0.0)) {
            gl_Position = perspective_corner(local, out_dir, clip, origin);
            return;
        }
    }
    gl_Position = vec4((pos + origin) / push.viewport * 2.0 - 1.0, 0.0, 1.0);
}
