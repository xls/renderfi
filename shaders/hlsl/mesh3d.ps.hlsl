// The built-in 3D pipeline for Direct3D 12: the color comes shaded from the
// vertex shader, with straight alpha (as the CPU path blends colors between
// vertices).
//
// Compiled plain, or with TEXTURED for draws with a base color texture
// (`Draw3d::texture`): the color is then multiplied with the texel.
// rf-d3d12 does not use the TEXTURED variant yet (it draws such a mesh
// without its texture); scripts/check_hlsl_on_vulkan.sh runs it on Vulkan.
//
// This is shaders/mesh3d.frag, translated by hand. Keep the two in sync.
//
//   GLSL (mesh3d.frag)    HLSL (this file)
//   main                  main

// The lines inside `#ifdef VULKAN_CHECK` are for
// scripts/check_hlsl_on_vulkan.sh only (see ui.vs.hlsl).

#ifdef TEXTURED
// Premultiplied texels, smoothed between texels, repeated outside 0..1.
#ifdef VULKAN_CHECK
[[vk::binding(0, 0)]]
#endif
Texture2D base_color : register(t0);
#ifdef VULKAN_CHECK
[[vk::binding(0, 0)]]
#endif
SamplerState base_sampler : register(s0);
#endif

// The output of mesh3d.vs.hlsl: the same list in the same order.
struct PsIn {
    float4 v_color : COLOR0; // straight alpha
    float2 v_uv : TEXCOORD0;
    float4 position : SV_Position;
};

// premultiplied
float4 main(PsIn input) : SV_Target0 {
    float4 out_color = float4(input.v_color.rgb * input.v_color.a, input.v_color.a);
#ifdef TEXTURED
    out_color *= base_color.Sample(base_sampler, input.v_uv);
#endif
    return out_color;
}
