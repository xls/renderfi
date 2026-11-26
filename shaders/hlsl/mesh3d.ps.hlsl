// The built-in 3D pipeline for Direct3D 12: the color comes lit from the
// vertex shader.
//
// This is shaders/mesh3d.frag, translated by hand. Keep the two in sync.
//
//   GLSL (mesh3d.frag)    HLSL (this file)
//   main                  main

struct PsIn {
    float4 v_color : COLOR0; // premultiplied
    float4 position : SV_Position;
};

float4 main(PsIn input) : SV_Target0 {
    return input.v_color;
}
