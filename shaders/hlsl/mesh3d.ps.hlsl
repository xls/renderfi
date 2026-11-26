// The built-in 3D pipeline for Direct3D 12: the color comes shaded from the
// vertex shader, with straight alpha (as the CPU path blends colors between
// vertices).
//
// This is shaders/mesh3d.frag, translated by hand. Keep the two in sync.
//
//   GLSL (mesh3d.frag)    HLSL (this file)
//   main                  main

struct PsIn {
    float4 v_color : COLOR0; // straight alpha
    float4 position : SV_Position;
};

// premultiplied
float4 main(PsIn input) : SV_Target0 {
    return float4(input.v_color.rgb * input.v_color.a, input.v_color.a);
}
