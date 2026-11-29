#version 450
// The built-in 3D pipeline (rf-vulkan/src/mesh3d.rs): the vertex stage of
// every draw style. It shades triangles (flat, lit, studio, matcap), turns
// the quads of lines and points to the screen, and inflates triangles for
// outlines. It gives the same picture as the CPU path: the same functions
// are in rf-render/src/mesh3d.rs (`vertex_stage`), which documents them.
//
// Translated by hand to MSL in shaders/msl/mesh3d.metal and to HLSL in
// shaders/hlsl: keep the functions there in sync with this file (the lists
// are at their heads; crates/rf-d3d12/tests/shader_sync.rs checks the HLSL).
// rf-shadergen makes the WGSL shader for WebGPU from this file
// (shaders/wgsl/mesh3d.vert.wgsl), so it uses only the part of GLSL that
// rf-shadergen knows (crates/rf-shadergen/src/lib.rs): no array, no
// assignment to a parameter or to a swizzle of more than one part.

// The push constants (rf_render::mesh3d::MeshPush). normal0 to normal2
// are three rows (the bytes of a vec4[3]); what they hold depends on `mode`:
// - shaded triangles: xyz is a row of the normal matrix (mesh normals to
//   view space); the three w are the light's unit direction in view space
// - inflated triangles: xyz is a row of the matrix from a mesh normal to
//   a direction in clip space (x, y, w); the three w are the target's
//   width, its height and the pixels to move
// - lines and points: the three w are the target's width, its height
//   and the line's width or the dot's size in pixels
layout(push_constant) uniform Push {
    mat4 mvp;       // model to clip space: y up, depth 0..1
    vec4 normal0;
    vec4 normal1;
    vec4 normal2;
    uint color;     // straight alpha, r in the lowest byte, then g, b, a
    uint ambient;   // the ambient color r g b; the top byte: the highlight's strength
    uint mode;      // SHADE_* or EXPAND_*
    float depth_bias; // z -= depth_bias * w
} push;

layout(location = 0) in vec3 in_position;
layout(location = 1) in vec3 in_normal; // lines: the other end
layout(location = 2) in vec2 in_uv;     // texture coordinates; lines: x is the side; points: the corner
layout(location = 3) in vec4 in_color;  // straight alpha

layout(location = 0) out vec4 v_color; // straight alpha
layout(location = 1) out vec2 v_uv;    // for the base color texture (triangles)
#ifdef MATERIAL
// Compiled with MATERIAL for draws with a material (mesh3d.material.frag):
// the mesh's position and normal, as they are, for the pixel shader.
layout(location = 2) out vec3 v_mesh_position;
layout(location = 3) out vec3 v_mesh_normal;
#endif

// The bits of `mode` (rf_render::mesh3d).
const uint SHADE_FLAT = 0u;
const uint SHADE_LIT = 1u;
const uint SHADE_STUDIO = 2u;
const uint SHADE_MATCAP = 3u;
const uint SHADE_MASK = 3u;
const uint EXPAND_LINE = 4u;
const uint EXPAND_POINT = 8u;
const uint EXPAND_INFLATE = 12u;
const uint EXPAND_MASK = 12u;

// Part of the light that reaches faces turned away from it
// (rf_render::scene3d::AMBIENT).
const float AMBIENT = 0.25;
// Studio: how strong the key and the fill light are, and where the fill
// light is (a unit vector in view space, towards the light).
const float STUDIO_KEY = 0.75;
const float STUDIO_FILL = 0.25;
const float FILL_X = -0.48;
const float FILL_Y = -0.36;
const float FILL_Z = 0.8;
// Matcap: the brightness at the bottom and at the top, at the rim, and the
// highlight (strength, and a unit vector towards it in view space).
const float MATCAP_LOW = 0.45;
const float MATCAP_HIGH = 1.0;
const float MATCAP_RIM = 0.5;
const float MATCAP_SHINE = 0.25;
const float MATCAP_X = -0.36;
const float MATCAP_Y = 0.48;
const float MATCAP_Z = 0.8;

// A color packed as r g b a bytes (r lowest) as four numbers 0..1.
vec4 unpack_color(uint c) {
    return vec4(float(c & 255u), float((c >> 8) & 255u), float((c >> 16) & 255u), float(c >> 24)) / 255.0;
}

// The three w of the rows: the light, or the target's size and a number of pixels.
vec3 push_w() {
    return vec3(push.normal0.w, push.normal1.w, push.normal2.w);
}

// The 3x3 matrix of the rows times v.
vec3 normal_rows(vec3 v) {
    return vec3(dot(push.normal0.xyz, v), dot(push.normal1.xyz, v), dot(push.normal2.xyz, v));
}

// The lit color of a vertex. All in view space: the viewer looks along -z.
vec3 shade_vertex(vec3 albedo, vec3 mesh_normal) {
    uint shade = push.mode & SHADE_MASK;
    if (shade == SHADE_FLAT) {
        return albedo;
    }
    vec3 n = normal_rows(mesh_normal);
    n /= max(length(n), 1e-12);
    if (shade == SHADE_MATCAP) {
        float top = n.y * 0.5 + 0.5;
        float facing = max(n.z, 0.0);
        float body = (MATCAP_LOW + (MATCAP_HIGH - MATCAP_LOW) * top) * (MATCAP_RIM + (1.0 - MATCAP_RIM) * facing);
        float s = max(dot(n, vec3(MATCAP_X, MATCAP_Y, MATCAP_Z)), 0.0);
        s *= s;
        s *= s;
        s *= s;
        return clamp(albedo * body + vec3(MATCAP_SHINE * s), 0.0, 1.0);
    }
    vec3 light = push_w();
    float key = max(-dot(n, light), 0.0);
    if (shade == SHADE_LIT) {
        return albedo * (AMBIENT + (1.0 - AMBIENT) * key);
    }
    // SHADE_STUDIO
    vec4 ambient = unpack_color(push.ambient);
    float fill = max(dot(n, vec3(FILL_X, FILL_Y, FILL_Z)), 0.0);
    // the direction half way between the light and the viewer (0, 0, 1)
    vec3 half_way = vec3(-light.x, -light.y, 1.0 - light.z);
    half_way /= max(length(half_way), 1e-12);
    float s = max(dot(n, half_way), 0.0);
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    s *= s;
    float shine = key > 0.0 ? ambient.a * s : 0.0;
    return clamp(albedo * (ambient.rgb + vec3(STUDIO_KEY * key + STUDIO_FILL * fill)) + vec3(shine), 0.0, 1.0);
}

// A corner of the quad of a line segment. `here_end` is this end and `there_end`
// the other end, in clip space; `side` is 1 or -1.
vec4 expand_line(vec4 here_end, vec4 there_end, float side) {
    vec3 view = push_w();
    vec4 here = here_end;
    vec4 there = there_end;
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
    vec2 half_size = view.xy * 0.5;
    vec2 dir = there.xy / max(there.w, 1e-6) * half_size - here.xy / max(here.w, 1e-6) * half_size;
    float len = length(dir);
    dir = len > 1e-6 ? dir / len : vec2(1.0, 0.0);
    // half the width across the line
    float across = side * view.z * 0.5;
    vec2 shift = vec2(-dir.y, dir.x) * across / half_size * here.w;
    here.x += shift.x;
    here.y += shift.y;
    return here;
}

// A corner of the square of a dot. `corner` is 1 or -1 each way.
vec4 expand_point(vec4 here, vec2 corner) {
    vec3 view = push_w();
    vec2 shift = corner * view.z / view.xy * here.w;
    return vec4(here.x + shift.x, here.y + shift.y, here.z, here.w);
}

// Move a vertex along its normal as it shows on the screen.
vec4 inflate_vertex(vec4 here, vec3 mesh_normal) {
    vec3 view = push_w();
    // the normal in clip space: x, y and w
    vec3 d = normal_rows(mesh_normal);
    // where the vertex moves on the screen (in pixels) when it moves along the normal
    vec2 half_size = view.xy * 0.5;
    vec2 dir = (d.xy * here.w - here.xy * d.z) * half_size;
    float len = length(dir);
    if (len > 1e-12 && here.w > 0.0) {
        vec2 shift = dir / len * view.z / half_size * here.w;
        return vec4(here.x + shift.x, here.y + shift.y, here.z, here.w);
    }
    return here;
}

void main() {
    vec4 base = unpack_color(push.color) * in_color;
    vec4 position = push.mvp * vec4(in_position, 1.0);
    vec3 rgb = base.rgb;
    uint expand = push.mode & EXPAND_MASK;
    if (expand == EXPAND_LINE) {
        position = expand_line(position, push.mvp * vec4(in_normal, 1.0), in_uv.x);
    } else if (expand == EXPAND_POINT) {
        position = expand_point(position, in_uv);
    } else if (expand == EXPAND_INFLATE) {
        position = inflate_vertex(position, in_normal);
    } else {
        rgb = shade_vertex(rgb, in_normal);
    }
    position.z -= push.depth_bias * position.w;
    v_color = vec4(rgb, base.a);
    v_uv = in_uv;
#ifdef MATERIAL
    v_mesh_position = in_position;
    v_mesh_normal = in_normal;
#endif
    gl_Position = position;
    gl_Position.y = -gl_Position.y; // Vulkan's y points down
}
