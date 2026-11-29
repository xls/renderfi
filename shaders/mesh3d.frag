#version 450
// The built-in 3D pipeline: the color comes shaded from the vertex shader,
// with straight alpha (as the CPU path blends colors between vertices).
//
// Compiled twice: plain, and with TEXTURED for draws with a base color
// texture (`Draw3d::texture`): the color is then multiplied with the texel.
// A draw without a texture uses the plain one and binds nothing.
//
// Translated by hand to MSL in shaders/msl/mesh3d.metal and to HLSL in
// shaders/hlsl: keep the functions there in sync with this file (the lists
// are at their heads; crates/rf-d3d12/tests/shader_sync.rs checks the HLSL).
// rf-shadergen makes the WGSL shader for WebGPU from this file
// (shaders/wgsl/mesh3d.frag.wgsl).

layout(location = 0) in vec4 v_color; // straight alpha
layout(location = 1) in vec2 v_uv;
layout(location = 0) out vec4 out_color; // premultiplied

#ifdef TEXTURED
// Premultiplied texels, smoothed between texels, repeated outside 0..1.
layout(set = 0, binding = 0) uniform sampler2D base_color;
#endif

void main() {
    out_color = vec4(v_color.rgb * v_color.a, v_color.a);
#ifdef TEXTURED
    out_color *= texture(base_color, v_uv);
#endif
}
