#version 450
// The built-in 3D pipeline (rf-vulkan/src/mesh3d.rs): meshes with a normal
// per vertex, lit by one directional light or drawn in one flat color.
// It gives the same picture as the CPU path (rf-render/src/soft3d.rs).
//
// Translated by hand to MSL in shaders/msl/mesh3d.metal and to HLSL in
// shaders/hlsl: keep the functions there in sync with this file (the lists
// are at their heads; crates/rf-d3d12/tests/shader_sync.rs checks the HLSL).

layout(push_constant) uniform Push {
    mat4 mvp;       // model to clip space: y up, depth 0..1
    vec4 color;     // straight alpha
    // xyz: a row of the normal matrix (mesh normals to world space, so a
    // model stretched along one axis is lit right). w: one part of the
    // light's unit direction in world space; all three 0 = unlit.
    vec4 normal[3];
} push;

layout(location = 0) in vec3 in_position;
layout(location = 1) in vec3 in_normal;

layout(location = 0) out vec4 v_color; // premultiplied

// Part of the light that reaches faces turned away from it
// (rf_render::scene3d::AMBIENT).
const float AMBIENT = 0.25;

void main() {
    // the formula of rf_render::soft3d::brightness
    vec3 world = vec3(dot(push.normal[0].xyz, in_normal), dot(push.normal[1].xyz, in_normal), dot(push.normal[2].xyz, in_normal));
    world /= max(length(world), 1e-12);
    vec3 light = vec3(push.normal[0].w, push.normal[1].w, push.normal[2].w);
    float lit = AMBIENT + (1.0 - AMBIENT) * max(-dot(world, light), 0.0);
    float k = dot(light, light) > 0.0 ? lit : 1.0;
    v_color = vec4(push.color.rgb * k * push.color.a, push.color.a);
    gl_Position = push.mvp * vec4(in_position, 1.0);
    gl_Position.y = -gl_Position.y; // Vulkan's y points down
}
