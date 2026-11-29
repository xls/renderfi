// The built-in 3D pipeline for Direct3D 12 (rf-d3d12/src/mesh3d.rs): the
// vertex stage of every draw style. It shades triangles (flat, lit, studio,
// matcap), turns the quads of lines and points to the screen, and inflates
// triangles for outlines. It gives the same picture as the CPU path
// (rf-render/src/mesh3d.rs, `vertex_stage`).
//
// This is shaders/mesh3d.vert, translated by hand. Keep the two in sync
// (`cargo test -p rf-d3d12` checks the function and constant names).
//
//   GLSL (mesh3d.vert)    HLSL (this file)
//   unpack_color          unpack_color
//   push_w                push_w
//   normal_rows           normal_rows
//   shade_vertex          shade_vertex
//   expand_line           expand_line
//   expand_point          expand_point
//   inflate_vertex        inflate_vertex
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

struct VsIn {
    float3 in_position : POSITION;
    float3 in_normal : NORMAL;   // lines: the other end
    float2 in_uv : TEXCOORD0;    // texture coordinates; lines: x is the side; points: the corner
    float4 in_color : COLOR0;    // straight alpha
};

// The semantics are the ones rf-shadergen gives the inputs of the material
// pixel shader (mesh3d.material.ps.hlsl): the name without `v_`, in capitals.
struct VsOut {
    float4 v_color : COLOR; // straight alpha
    float2 v_uv : UV;       // for the base color texture (triangles)
#ifdef MATERIAL
    // Compiled with MATERIAL for draws with a material: the mesh's position
    // and normal, as they are, for the pixel shader.
    float3 v_mesh_position : MESHPOSITION;
    float3 v_mesh_normal : MESHNORMAL;
#endif
    float4 position : SV_Position;
};

// The bits of `mode` (rf_render::mesh3d).
static const uint SHADE_FLAT = 0u;
static const uint SHADE_LIT = 1u;
static const uint SHADE_STUDIO = 2u;
static const uint SHADE_MATCAP = 3u;
static const uint SHADE_MASK = 3u;
static const uint EXPAND_LINE = 4u;
static const uint EXPAND_POINT = 8u;
static const uint EXPAND_INFLATE = 12u;
static const uint EXPAND_MASK = 12u;

// Part of the light that reaches faces turned away from it
// (rf_render::scene3d::AMBIENT).
static const float AMBIENT = 0.25;
// Studio: how strong the key and the fill light are, and where the fill
// light is (a unit vector in view space, towards the light).
static const float STUDIO_KEY = 0.75;
static const float STUDIO_FILL = 0.25;
static const float FILL_X = -0.48;
static const float FILL_Y = -0.36;
static const float FILL_Z = 0.8;
// Matcap: the brightness at the bottom and at the top, at the rim, and the
// highlight (strength, and a unit vector towards it in view space).
static const float MATCAP_LOW = 0.45;
static const float MATCAP_HIGH = 1.0;
static const float MATCAP_RIM = 0.5;
static const float MATCAP_SHINE = 0.25;
static const float MATCAP_X = -0.36;
static const float MATCAP_Y = 0.48;
static const float MATCAP_Z = 0.8;

// A color packed as r g b a bytes (r lowest) as four numbers 0..1.
float4 unpack_color(uint c) {
    return float4(float(c & 255u), float((c >> 8) & 255u), float((c >> 16) & 255u), float(c >> 24)) / 255.0;
}

// The three w of the rows: the light, or the target's size and a number of pixels.
float3 push_w() {
    return float3(normal[0].w, normal[1].w, normal[2].w);
}

// The 3x3 matrix of the rows times v.
float3 normal_rows(float3 v) {
    return float3(dot(normal[0].xyz, v), dot(normal[1].xyz, v), dot(normal[2].xyz, v));
}

// The lit color of a vertex. All in view space: the viewer looks along -z.
float3 shade_vertex(float3 albedo, float3 mesh_normal) {
    uint shade = mode & SHADE_MASK;
    if (shade == SHADE_FLAT) {
        return albedo;
    }
    float3 n = normal_rows(mesh_normal);
    n /= max(length(n), 1e-12);
    if (shade == SHADE_MATCAP) {
        float top = n.y * 0.5 + 0.5;
        float facing = max(n.z, 0.0);
        float body = (MATCAP_LOW + (MATCAP_HIGH - MATCAP_LOW) * top) * (MATCAP_RIM + (1.0 - MATCAP_RIM) * facing);
        float s = max(dot(n, float3(MATCAP_X, MATCAP_Y, MATCAP_Z)), 0.0);
        s *= s;
        s *= s;
        s *= s;
        return clamp(albedo * body + MATCAP_SHINE * s, 0.0, 1.0);
    }
    float3 light = push_w();
    float key = max(-dot(n, light), 0.0);
    if (shade == SHADE_LIT) {
        return albedo * (AMBIENT + (1.0 - AMBIENT) * key);
    }
    // SHADE_STUDIO
    float4 ambient_color = unpack_color(ambient);
    float fill = max(dot(n, float3(FILL_X, FILL_Y, FILL_Z)), 0.0);
    // the direction half way between the light and the viewer (0, 0, 1)
    float3 half_way = float3(-light.x, -light.y, 1.0 - light.z);
    half_way /= max(length(half_way), 1e-12);
    float s = max(dot(n, half_way), 0.0);
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    float shine = key > 0.0 ? ambient_color.a * s : 0.0;
    return clamp(albedo * (ambient_color.rgb + (STUDIO_KEY * key + STUDIO_FILL * fill)) + shine, 0.0, 1.0);
}

// A corner of the quad of a line segment. `here` is this end and `there`
// the other end, in clip space; `side` is 1 or -1.
float4 expand_line(float4 here, float4 there, float side) {
    float3 view = push_w();
    // The part of the line behind the near plane has no place on the
    // screen: cut the line there first.
    if (here.z < 0.0 && there.z < 0.0) {
        return here; // all of it is behind: the rasterizer drops it
    }
    if (here.z < 0.0) {
        here = here + (there - here) * (here.z / (here.z - there.z));
    } else if (there.z < 0.0) {
        there = there + (here - there) * (there.z / (there.z - here.z));
    }
    // both ends in pixels
    float2 half_size = view.xy * 0.5;
    float2 dir = there.xy / max(there.w, 1e-6) * half_size - here.xy / max(here.w, 1e-6) * half_size;
    float len = length(dir);
    dir = len > 1e-6 ? dir / len : float2(1.0, 0.0);
    // half the width across the line
    float across = side * view.z * 0.5;
    here.xy += float2(-dir.y, dir.x) * across / half_size * here.w;
    return here;
}

// A corner of the square of a dot. `corner` is 1 or -1 each way.
float4 expand_point(float4 here, float2 corner) {
    float3 view = push_w();
    here.xy += corner * view.z / view.xy * here.w;
    return here;
}

// Move a vertex along its normal as it shows on the screen.
float4 inflate_vertex(float4 here, float3 mesh_normal) {
    float3 view = push_w();
    // the normal in clip space: x, y and w
    float3 d = normal_rows(mesh_normal);
    // where the vertex moves on the screen (in pixels) when it moves along the normal
    float2 half_size = view.xy * 0.5;
    float2 dir = (d.xy * here.w - here.xy * d.z) * half_size;
    float len = length(dir);
    if (len > 1e-12 && here.w > 0.0) {
        here.xy += dir / len * view.z / half_size * here.w;
    }
    return here;
}

VsOut main(VsIn input) {
    VsOut output;
    float4 base = unpack_color(color) * input.in_color;
    float4 position = mul(mvp, float4(input.in_position, 1.0));
    float3 rgb = base.rgb;
    uint expand = mode & EXPAND_MASK;
    if (expand == EXPAND_LINE) {
        position = expand_line(position, mul(mvp, float4(input.in_normal, 1.0)), input.in_uv.x);
    } else if (expand == EXPAND_POINT) {
        position = expand_point(position, input.in_uv);
    } else if (expand == EXPAND_INFLATE) {
        position = inflate_vertex(position, input.in_normal);
    } else {
        rgb = shade_vertex(rgb, input.in_normal);
    }
    position.z -= depth_bias * position.w;
    output.v_color = float4(rgb, base.a);
    output.v_uv = input.in_uv;
#ifdef MATERIAL
    output.v_mesh_position = input.in_position;
    output.v_mesh_normal = input.in_normal;
#endif
    output.position = position;
#ifdef VULKAN_CHECK
    output.position.y = -output.position.y; // Vulkan's y points down
#endif
    return output;
}
