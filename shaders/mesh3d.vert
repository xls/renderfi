#version 450
// The built-in 3D pipeline (rf-vulkan/src/mesh3d.rs): meshes with a normal
// per vertex, lit by one directional light or drawn in one flat color.
// It gives the same picture as the CPU path (rf-render/src/soft3d.rs).
//
// Translated by hand to MSL in shaders/msl/mesh3d.metal: keep the functions there in
// sync with this file (the list is at its head).

layout(push_constant) uniform Push {
    mat4 mvp;   // model to clip space: y up, depth 0..1
    vec4 color; // straight alpha
    vec4 light; // xyz: light direction in model space; w: 1 = lit, 0 = unlit
} push;

layout(location = 0) in vec3 in_position;
layout(location = 1) in vec3 in_normal;

layout(location = 0) out vec4 v_color; // premultiplied

// Part of the light that reaches faces turned away from it
// (rf_render::scene3d::AMBIENT).
const float AMBIENT = 0.25;

void main() {
    // the formula of rf_render::soft3d::brightness
    float lit = AMBIENT + (1.0 - AMBIENT) * max(-dot(in_normal, push.light.xyz), 0.0);
    float k = mix(1.0, lit, push.light.w);
    v_color = vec4(push.color.rgb * k * push.color.a, push.color.a);
    gl_Position = push.mvp * vec4(in_position, 1.0);
    gl_Position.y = -gl_Position.y; // Vulkan's y points down
}
