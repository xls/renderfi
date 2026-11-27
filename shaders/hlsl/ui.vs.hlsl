// The UI vertex shader for Direct3D 12 (rf-d3d12).
//
// This is shaders/ui.vert, translated by hand. Keep the two in sync: a
// change in one must be made in the other. `cargo test -p rf-d3d12`
// (tests/shader_sync.rs) checks that both files have the same functions
// and constants.
//
//   GLSL (ui.vert)        HLSL (this file)
//   premultiply           premultiply
//   perspective_corner    perspective_corner
//   main                  main
//
// What differs, and why:
//   - push constants           a constant buffer of root constants (b0)
//   - the `clips` buffer       a StructuredBuffer (t0), bound as a root SRV
//   - `in_*` / `v_*` globals   the VsIn and VsOut structs
//   - gl_VertexIndex           SV_VertexID
//   - y of the result          Direct3D's clip space has y up, so y is
//                              turned here (Vulkan's has y down)
//   - `Clip.round`             is `round_rect` (round is an HLSL function)
//   - `perspective_corner`     turns y like `main` does
//
// One instance is one quad (see rf-render::gpu::Instance). It draws 4
// vertices per instance as a triangle strip. All positions are device
// pixels, y down, origin top left.

// The lines inside `#ifdef VULKAN_CHECK` are for
// scripts/check_hlsl_on_vulkan.sh only: it compiles this file for Vulkan to
// test the translation on a Linux machine. Direct3D never sees them.

#ifdef VULKAN_CHECK
[[vk::push_constant]] cbuffer Push {
#else
cbuffer Push : register(b0) {
#endif
    float2 viewport; // target size in pixels
};

// The clip and the transform of a group of instances (rf-render::gpu::Clip).
// "Local pixels" are the pixels before the transform.
struct Clip {
    float4 bounds;     // device pixels: x0 y0 x1 y1
    float4 round_rect; // x0 y0 x1 y1 of the rounded clip, in the pixels it was pushed in
    float4 local;      // local pixels: the clips inside the transform
    float4 transform;  // local to device pixels: a b c d
    float4 rest;       // x y = e f of the transform, z = corner radius of `round_rect`, w = i of the transform (1 in 2D), 0 without one
    float4 round_space; // device pixels to the pixels of `round_rect`: a b c d
    float4 round_rest;  // x y = e f of `round_space`, z w = g h of the transform (perspective, 0 in 2D)
};
#ifdef VULKAN_CHECK
[[vk::binding(0, 0)]]
#endif
StructuredBuffer<Clip> clips : register(t0);

struct VsIn {
    float4 in_rect : RECT;           // x0 y0 x1 y1
    float2 in_shape : SHAPE;         // corner radius, border width
    float4 in_color0 : COLOR0;       // straight alpha
    float4 in_color1 : COLOR1;
    float4 in_border : BORDER;
    uint2 in_clip_kind : CLIPKIND;   // clip index, kind
    uint2 in_uv : UV;                // top left texel in the atlas page
    uint vertex_index : SV_VertexID; // 0..3
};

// The same list, in the same order, is the input of ui.ps.hlsl.
struct VsOut {
    nointerpolation float4 v_rect : RECT;
    nointerpolation float2 v_shape : SHAPE;
    nointerpolation float4 v_color0 : COLOR0; // premultiplied from here on
    nointerpolation float4 v_color1 : COLOR1;
    nointerpolation float4 v_border : BORDER;
    nointerpolation float4 v_clip_bounds : CLIPBOUNDS;
    nointerpolation float4 v_clip_round : CLIPROUND;
    nointerpolation float v_clip_radius : CLIPRADIUS;
    nointerpolation uint v_kind : KIND;
    nointerpolation int2 v_texel : TEXEL; // add the pixel position to get the texel
    float4 position : SV_Position;
};

static const uint KIND_RECT = 0u;
static const uint KIND_LAYER = 6u;           // an effect instance (and KIND_BLUR = 7): see ui.ps.hlsl
static const uint KIND_LOCAL = 0x100u;       // the instance is in local pixels
static const uint KIND_TRANSFORMED = 0x200u; // the group has a transform (set here for the pixel shader)
static const uint CLIP_SHIFT = 16u;          // with a transform, the clip index sits above the kind

float4 premultiply(float4 c) {
    return float4(c.rgb * c.a, c.a);
}

// A corner of a shape inside a transform with perspective (a 3D transform):
// the point on screen is (x', y') / w. The position goes out with its w, so
// the GPU cuts what is behind the eye. `local` is the corner in local
// pixels and `out_dir` (-1 or 1 each way) says which corner it is: every
// edge is pushed out by one pixel on screen, as without perspective.
float4 perspective_corner(float2 local, float2 out_dir, Clip clip) {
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
#ifndef VULKAN_CHECK
    ndc.y = -ndc.y; // Direct3D's y points up
#endif
    return float4(ndc, 0.0, w);
}

VsOut main(VsIn input) {
    VsOut output;
    Clip clip = clips[input.in_clip_kind.x];
    output.v_rect = input.in_rect;
    output.v_shape = input.in_shape;
    output.v_color0 = premultiply(input.in_color0);
    output.v_color1 = premultiply(input.in_color1);
    output.v_border = premultiply(input.in_border);
    output.v_clip_bounds = clip.bounds;
    output.v_clip_round = clip.round_rect;
    output.v_clip_radius = clip.rest.z;
    uint kind = input.in_clip_kind.y;
    // Without a transform the pixel shader gets what it always got. With
    // one it reads the rest from the clip table itself.
    output.v_kind = clip.rest.w != 0.0 ? kind | KIND_TRANSFORMED | (input.in_clip_kind.x << CLIP_SHIFT) : kind;
    // An effect instance has no sprite: its two numbers go on as they are.
    output.v_texel = (kind & 0xFFu) >= KIND_LAYER ? int2(input.in_uv) : int2(input.in_uv) - int2(input.in_rect.xy);

    float2 corner = float2(input.vertex_index & 1u, input.vertex_index >> 1u);
    float2 pos;
    if ((kind & KIND_LOCAL) == 0u) {
        // A rectangle can cover part of a pixel whose center is outside it, so
        // its quad grows by half a pixel (so does a layer's). Sprites sit on whole pixels.
        float grow = (kind == KIND_RECT || kind == KIND_LAYER) ? 0.5 : 0.0;
        pos = lerp(input.in_rect.xy - grow, input.in_rect.zw + grow, corner);
    } else {
        // Move the corner with the transform, then push every edge out by one
        // pixel: soft edges and filtered sprites reach past the shape.
        float2 local = lerp(input.in_rect.xy, input.in_rect.zw, corner);
        float2 ax = clip.transform.xy; // where the local x and y axes go
        float2 ay = clip.transform.zw;
        float2 ux = normalize(ax);
        float2 uy = normalize(ay);
        float k = 1.0 / max(abs(ux.x * uy.y - ux.y * uy.x), 0.1); // more when the axes lean together
        float2 out_dir = corner * 2.0 - 1.0;
        pos = ax * local.x + ay * local.y + clip.rest.xy + (ux * out_dir.x + uy * out_dir.y) * k;
        float2 persp = clip.round_rest.zw;
        if (any(persp != float2(0.0, 0.0))) {
            output.position = perspective_corner(local, out_dir, clip);
            return output;
        }
    }
    float2 ndc = pos / viewport * 2.0 - 1.0;
#ifndef VULKAN_CHECK
    ndc.y = -ndc.y; // Direct3D's y points up
#endif
    output.position = float4(ndc, 0.0, 1.0);
    return output;
}
