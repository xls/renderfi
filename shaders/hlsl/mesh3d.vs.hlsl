// The built-in 3D pipeline for Direct3D 12 (rf-d3d12/src/mesh3d.rs): meshes
// with a normal per vertex, lit by one directional light or drawn in one
// flat color. It gives the same picture as the CPU path
// (rf-render/src/soft3d.rs).
//
// This is shaders/mesh3d.vert, translated by hand. Keep the two in sync
// (`cargo test -p rf-d3d12` checks the function and constant names).
//
//   GLSL (mesh3d.vert)    HLSL (this file)
//   main                  main
//
// What differs, and why:
//   - push constants     a constant buffer of root constants (b0). A
//                        float4x4 is stored column after column, like a
//                        GLSL mat4, and mul(m, v) is GLSL's m * v.
//   - y of the result    not turned: Direct3D's clip space has y up, like
//                        the scene. (Vulkan's has y down.)

// The lines inside `#ifdef VULKAN_CHECK` are for
// scripts/check_hlsl_on_vulkan.sh only (see ui.vs.hlsl).

#ifdef VULKAN_CHECK
[[vk::push_constant]] cbuffer Push {
#else
cbuffer Push : register(b0) {
#endif
    float4x4 mvp;     // model to clip space: y up, depth 0..1
    float4 color;     // straight alpha
    // xyz: a row of the normal matrix (mesh normals to world space, so a
    // model stretched along one axis is lit right). w: one part of the
    // light's unit direction in world space; all three 0 = unlit.
    float4 normal[3];
};

struct VsIn {
    float3 in_position : POSITION;
    float3 in_normal : NORMAL;
};

struct VsOut {
    float4 v_color : COLOR0; // premultiplied
    float4 position : SV_Position;
};

// Part of the light that reaches faces turned away from it
// (rf_render::scene3d::AMBIENT).
static const float AMBIENT = 0.25;

VsOut main(VsIn input) {
    VsOut output;
    // the formula of rf_render::soft3d::brightness
    float3 world = float3(dot(normal[0].xyz, input.in_normal), dot(normal[1].xyz, input.in_normal), dot(normal[2].xyz, input.in_normal));
    world /= max(length(world), 1e-12);
    float3 light = float3(normal[0].w, normal[1].w, normal[2].w);
    float lit = AMBIENT + (1.0 - AMBIENT) * max(-dot(world, light), 0.0);
    float k = dot(light, light) > 0.0 ? lit : 1.0;
    output.v_color = float4(color.rgb * k * color.a, color.a);
    output.position = mul(mvp, float4(input.in_position, 1.0));
#ifdef VULKAN_CHECK
    output.position.y = -output.position.y; // Vulkan's y points down
#endif
    return output;
}
