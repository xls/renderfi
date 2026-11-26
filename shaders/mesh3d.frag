#version 450
// The built-in 3D pipeline: the color comes shaded from the vertex shader,
// with straight alpha (as the CPU path blends colors between vertices).
//
// Translated by hand to MSL in shaders/msl/mesh3d.metal and to HLSL in
// shaders/hlsl: keep the functions there in sync with this file (the lists
// are at their heads; crates/rf-d3d12/tests/shader_sync.rs checks the HLSL).

layout(location = 0) in vec4 v_color; // straight alpha
layout(location = 0) out vec4 out_color; // premultiplied

void main() {
    out_color = vec4(v_color.rgb * v_color.a, v_color.a);
}
