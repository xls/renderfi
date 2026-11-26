// The built-in 3D pipeline in Metal Shading Language (rf-metal/src/mesh3d.rs):
// a translation by hand of shaders/mesh3d.vert and shaders/mesh3d.frag.
//
// KEEP IN SYNC with the GLSL (and the HLSL, when there is one):
//
//   mesh3d.vert:  main (here: mesh3d_vertex)
//   mesh3d.frag:  main (here: mesh3d_fragment)
//
// What differs from the GLSL:
// - No vertex attributes: the vertex shader reads the vertex buffer itself.
// - Metal's clip space has y up, like the scene, so y is not turned around.
//
// Buffers: 0 = the vertices, 1 = what changes per draw call (`Push`,
// rf-render::gpu::MeshPush).

#include <metal_stdlib>
using namespace metal;

// Position and normal, three floats each (24 bytes).
struct MeshVertex {
    packed_float3 position;
    packed_float3 normal;
};

struct Push {
    float4x4 mvp; // model to clip space: y up, depth 0..1
    float4 color; // straight alpha
    float4 light; // xyz: light direction in model space; w: 1 = lit, 0 = unlit
};

struct MeshVaryings {
    float4 position [[position]];
    float4 color; // premultiplied
};

// Part of the light that reaches faces turned away from it
// (rf_render::scene3d::AMBIENT).
constant float AMBIENT = 0.25;

vertex MeshVaryings mesh3d_vertex(uint vertex_id [[vertex_id]],
                                  const device MeshVertex* vertices [[buffer(0)]],
                                  constant Push& push [[buffer(1)]]) {
    float3 position = float3(vertices[vertex_id].position);
    float3 normal = float3(vertices[vertex_id].normal);
    // the formula of rf_render::soft3d::brightness
    float lit = AMBIENT + (1.0 - AMBIENT) * max(-dot(normal, push.light.xyz), 0.0);
    float k = mix(1.0, lit, push.light.w);
    MeshVaryings out;
    out.color = float4(push.color.rgb * k * push.color.a, push.color.a);
    out.position = push.mvp * float4(position, 1.0);
    return out;
}

fragment float4 mesh3d_fragment(MeshVaryings in [[stage_in]]) {
    return in.color;
}
