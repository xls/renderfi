// The built-in 3D pipeline in Metal Shading Language (rf-metal/src/mesh3d.rs):
// a translation by hand of shaders/mesh3d.vert and shaders/mesh3d.frag.
//
// KEEP IN SYNC with the GLSL and the HLSL (shaders/hlsl/mesh3d.*.hlsl), and
// with the same functions in Rust (rf-render/src/mesh3d.rs, `vertex_stage`):
//
//   mesh3d.vert:  unpack_color, push_w, normal_rows, shade_vertex,
//                 expand_line, expand_point, inflate_vertex,
//                 main (here: vertex_stage, which mesh3d_vertex runs, and
//                 mesh3d_vertex_material for the MATERIAL variant: draws
//                 with a material, whose pixel shader is
//                 mesh3d_material_fragment in mesh3d.material.metal)
//   mesh3d.frag:  main (here: mesh3d_fragment, and mesh3d_fragment_textured
//                 for the TEXTURED variant: draws with a base color texture)
//
// What differs from the GLSL:
// - No vertex attributes: the vertex shader reads the vertex buffer itself.
//   The color of a vertex is read as one uint and unpacked like the color
//   of the draw call (the bytes are r g b a, so r is the lowest byte).
// - The push constants are an argument, so the functions that read them
//   take `push` as their first parameter.
// - Metal's clip space has y up, like the scene, so y is not turned around.
//
// Buffers: 0 = the vertices, 1 = what changes per draw call (`Push`,
// rf_render::mesh3d::MeshPush).

#include <metal_stdlib>
using namespace metal;

// rf_render::mesh3d::MeshVertex, 36 bytes.
struct MeshVertex {
    packed_float3 position;
    packed_float3 normal; // lines: the other end
    packed_float2 uv;     // texture coordinates; lines: x is the side; points: the corner
    uint color;           // straight alpha, r in the lowest byte, then g, b, a
};

struct Push {
    float4x4 mvp;     // model to clip space: y up, depth 0..1
    // Three rows; what they hold depends on `mode` (rf_render::mesh3d::MeshPush):
    // - shaded triangles: xyz is a row of the normal matrix (mesh normals to
    //   view space); the three w are the light's unit direction in view space
    // - inflated triangles: xyz is a row of the matrix from a mesh normal to
    //   a direction in clip space (x, y, w); the three w are the target's
    //   width, its height and the pixels to move
    // - lines and points: the three w are the target's width, its height
    //   and the line's width or the dot's size in pixels
    float4 normal[3];
    uint color;       // straight alpha, r in the lowest byte, then g, b, a
    uint ambient;     // the ambient color r g b; the top byte: the highlight's strength
    uint mode;        // SHADE_* or EXPAND_*
    float depth_bias; // z -= depth_bias * w
};

struct MeshVaryings {
    float4 position [[position]];
    float4 color; // straight alpha
    float2 uv;    // for the base color texture (triangles)
};

// The bits of `mode` (rf_render::mesh3d).
constant uint SHADE_FLAT = 0u;
constant uint SHADE_LIT = 1u;
constant uint SHADE_STUDIO = 2u;
constant uint SHADE_MATCAP = 3u;
constant uint SHADE_MASK = 3u;
constant uint EXPAND_LINE = 4u;
constant uint EXPAND_POINT = 8u;
constant uint EXPAND_INFLATE = 12u;
constant uint EXPAND_MASK = 12u;

// Part of the light that reaches faces turned away from it
// (rf_render::scene3d::AMBIENT).
constant float AMBIENT = 0.25;
// Studio: how strong the key and the fill light are, and where the fill
// light is (a unit vector in view space, towards the light).
constant float STUDIO_KEY = 0.75;
constant float STUDIO_FILL = 0.25;
constant float FILL_X = -0.48;
constant float FILL_Y = -0.36;
constant float FILL_Z = 0.8;
// Matcap: the brightness at the bottom and at the top, at the rim, and the
// highlight (strength, and a unit vector towards it in view space).
constant float MATCAP_LOW = 0.45;
constant float MATCAP_HIGH = 1.0;
constant float MATCAP_RIM = 0.5;
constant float MATCAP_SHINE = 0.25;
constant float MATCAP_X = -0.36;
constant float MATCAP_Y = 0.48;
constant float MATCAP_Z = 0.8;

// A color packed as r g b a bytes (r lowest) as four numbers 0..1.
static float4 unpack_color(uint c) {
    return float4(float(c & 255u), float((c >> 8) & 255u), float((c >> 16) & 255u), float(c >> 24)) / 255.0f;
}

// The three w of the rows: the light, or the target's size and a number of pixels.
static float3 push_w(constant Push& push) {
    return float3(push.normal[0].w, push.normal[1].w, push.normal[2].w);
}

// The 3x3 matrix of the rows times v.
static float3 normal_rows(constant Push& push, float3 v) {
    return float3(dot(push.normal[0].xyz, v), dot(push.normal[1].xyz, v), dot(push.normal[2].xyz, v));
}

// The lit color of a vertex. All in view space: the viewer looks along -z.
static float3 shade_vertex(constant Push& push, float3 albedo, float3 mesh_normal) {
    uint shade = push.mode & SHADE_MASK;
    if (shade == SHADE_FLAT) {
        return albedo;
    }
    float3 n = normal_rows(push, mesh_normal);
    n /= max(length(n), 1e-12f);
    if (shade == SHADE_MATCAP) {
        float top = n.y * 0.5f + 0.5f;
        float facing = max(n.z, 0.0f);
        float body = (MATCAP_LOW + (MATCAP_HIGH - MATCAP_LOW) * top) * (MATCAP_RIM + (1.0f - MATCAP_RIM) * facing);
        float s = max(dot(n, float3(MATCAP_X, MATCAP_Y, MATCAP_Z)), 0.0f);
        s *= s;
        s *= s;
        s *= s;
        return clamp(albedo * body + float3(MATCAP_SHINE * s), 0.0f, 1.0f);
    }
    float3 light = push_w(push);
    float key = max(-dot(n, light), 0.0f);
    if (shade == SHADE_LIT) {
        return albedo * (AMBIENT + (1.0f - AMBIENT) * key);
    }
    // SHADE_STUDIO
    float4 ambient = unpack_color(push.ambient);
    float fill = max(dot(n, float3(FILL_X, FILL_Y, FILL_Z)), 0.0f);
    // the direction half way between the light and the viewer (0, 0, 1)
    float3 half_way = float3(-light.x, -light.y, 1.0f - light.z);
    half_way /= max(length(half_way), 1e-12f);
    float s = max(dot(n, half_way), 0.0f);
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    float shine = key > 0.0f ? ambient.a * s : 0.0f;
    return clamp(albedo * (ambient.rgb + float3(STUDIO_KEY * key + STUDIO_FILL * fill)) + float3(shine), 0.0f, 1.0f);
}

// A corner of the quad of a line segment. `here` is this end and `there`
// the other end, in clip space; `side` is 1 or -1.
static float4 expand_line(constant Push& push, float4 here, float4 there, float side) {
    float3 view = push_w(push);
    // The part of the line behind the near plane has no place on the
    // screen: cut the line there first.
    if (here.z < 0.0f && there.z < 0.0f) {
        return here; // all of it is behind: the rasterizer drops it
    }
    if (here.z < 0.0f) {
        here = here + (there - here) * (here.z / (here.z - there.z));
    } else if (there.z < 0.0f) {
        there = there + (here - there) * (there.z / (there.z - here.z));
    }
    // both ends in pixels
    float2 half_size = view.xy * 0.5f;
    float2 dir = there.xy / max(there.w, 1e-6f) * half_size - here.xy / max(here.w, 1e-6f) * half_size;
    float len = length(dir);
    dir = len > 1e-6f ? dir / len : float2(1.0f, 0.0f);
    // half the width across the line
    float across = side * view.z * 0.5f;
    here.xy += float2(-dir.y, dir.x) * across / half_size * here.w;
    return here;
}

// A corner of the square of a dot. `corner` is 1 or -1 each way.
static float4 expand_point(constant Push& push, float4 here, float2 corner) {
    float3 view = push_w(push);
    here.xy += corner * view.z / view.xy * here.w;
    return here;
}

// Move a vertex along its normal as it shows on the screen.
static float4 inflate_vertex(constant Push& push, float4 here, float3 mesh_normal) {
    float3 view = push_w(push);
    // the normal in clip space: x, y and w
    float3 d = normal_rows(push, mesh_normal);
    // where the vertex moves on the screen (in pixels) when it moves along the normal
    float2 half_size = view.xy * 0.5f;
    float2 dir = (d.xy * here.w - here.xy * d.z) * half_size;
    float len = length(dir);
    if (len > 1e-12f && here.w > 0.0f) {
        here.xy += dir / len * view.z / half_size * here.w;
    }
    return here;
}

// main of mesh3d.vert: one vertex of any draw style.
static MeshVaryings vertex_stage(constant Push& push, MeshVertex v) {
    float3 in_position = float3(v.position);
    float3 in_normal = float3(v.normal);
    float2 in_uv = float2(v.uv);
    float4 in_color = unpack_color(v.color);
    float4 base = unpack_color(push.color) * in_color;
    float4 position = push.mvp * float4(in_position, 1.0f);
    float3 rgb = base.rgb;
    uint expand = push.mode & EXPAND_MASK;
    if (expand == EXPAND_LINE) {
        position = expand_line(push, position, push.mvp * float4(in_normal, 1.0f), in_uv.x);
    } else if (expand == EXPAND_POINT) {
        position = expand_point(push, position, in_uv);
    } else if (expand == EXPAND_INFLATE) {
        position = inflate_vertex(push, position, in_normal);
    } else {
        rgb = shade_vertex(push, rgb, in_normal);
    }
    position.z -= push.depth_bias * position.w;
    MeshVaryings out;
    out.color = float4(rgb, base.a);
    out.uv = in_uv;
    out.position = position;
    return out;
}

vertex MeshVaryings mesh3d_vertex(uint vertex_id [[vertex_id]],
                                  const device MeshVertex* vertices [[buffer(0)]],
                                  constant Push& push [[buffer(1)]]) {
    return vertex_stage(push, vertices[vertex_id]);
}

// What mesh3d_vertex_material gives the pixel shader of materials. The
// members have the names of `Varyings` in mesh3d.material.metal (made by
// rf-shadergen): Metal links the two stages by name.
struct MaterialVaryings {
    float4 position [[position]];
    float4 v_color;         // straight alpha (not used)
    float2 v_uv;
    float3 v_mesh_position; // the mesh's position (model space)
    float3 v_mesh_normal;   // the mesh's normal (model space)
};

// mesh3d.vert with MATERIAL: also the mesh's position and normal, as they are.
vertex MaterialVaryings mesh3d_vertex_material(uint vertex_id [[vertex_id]],
                                               const device MeshVertex* vertices [[buffer(0)]],
                                               constant Push& push [[buffer(1)]]) {
    MeshVertex v = vertices[vertex_id];
    MeshVaryings m = vertex_stage(push, v);
    MaterialVaryings out;
    out.position = m.position;
    out.v_color = m.color;
    out.v_uv = m.uv;
    out.v_mesh_position = float3(v.position);
    out.v_mesh_normal = float3(v.normal);
    return out;
}

// premultiplied
fragment float4 mesh3d_fragment(MeshVaryings in [[stage_in]]) {
    return float4(in.color.rgb * in.color.a, in.color.a);
}

// With a base color texture: premultiplied texels, smoothed between texels,
// repeated outside 0..1 (the sampler state says so).
fragment float4 mesh3d_fragment_textured(MeshVaryings in [[stage_in]],
                                         texture2d<float> base_color [[texture(0)]],
                                         sampler base_sampler [[sampler(0)]]) {
    return float4(in.color.rgb * in.color.a, in.color.a) * base_color.sample(base_sampler, in.uv);
}
