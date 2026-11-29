#version 450
// The built-in 3D pipeline: the pixel shader of draws with a material
// (rf_render::scene3d::Material3d), a glTF metallic-roughness material lit
// per pixel. The vertex shader is mesh3d.vert compiled with MATERIAL.
//
// The CPU renderer runs the same functions, with the same names and
// constants, in Rust (rf-render/src/mesh3d.rs, `shade_material`), which
// documents them; scene3d.rs has the formula. Change them together
// (crates/rf-d3d12/tests/shader_sync.rs checks the names and constants).
//
// This file is the source of the material pixel shader in every language:
// rf-shadergen makes shaders/hlsl/mesh3d.material.ps.hlsl (Direct3D 12),
// shaders/msl/mesh3d.material.metal (Metal) and
// shaders/wgsl/mesh3d.material.frag.wgsl (WebGPU) from it
// (`cargo run -p rf-shadergen`). It uses only the part of GLSL that
// rf-shadergen knows: see crates/rf-shadergen/src/lib.rs.

// All outputs of mesh3d.vert with MATERIAL, in their order: Direct3D links
// the stages by position. v_color is not used.
layout(location = 0) in vec4 v_color;
layout(location = 1) in vec2 v_uv;
layout(location = 2) in vec3 v_mesh_position; // the mesh's position (model space)
layout(location = 3) in vec3 v_mesh_normal;   // the mesh's normal (model space)
layout(location = 0) out vec4 out_color; // premultiplied

// The push constants of mesh3d.vert (rf_render::mesh3d::MeshPush), the
// same bytes: mvp0 to mvp3 are the columns of its mvp, normal0 to normal2
// its normal[3]. For a draw with a material: xyz of the rows is the normal
// matrix, the three w are the light's unit direction in view space.
layout(push_constant) uniform Push {
    vec4 mvp0;
    vec4 mvp1;
    vec4 mvp2;
    vec4 mvp3;
    vec4 normal0;
    vec4 normal1;
    vec4 normal2;
    uint color;
    uint ambient;   // the ambient color r g b (sRGB), r in the lowest byte
    uint mode;
    float depth_bias;
} push;

// rf_render::mesh3d::MaterialUniforms
layout(set = 0, binding = 0) uniform Material {
    vec4 base_color;  // linear
    vec3 emissive;    // linear
    float alpha_cutoff;
    float metallic;
    float roughness;
    float normal_scale;
    float occlusion_strength;
    uint flags;       // MAT_*
} material;

// Premultiplied texels, read as the texture says (wrap, nearest): each map
// has a sampler of its own.
layout(set = 0, binding = 1) uniform sampler2D base_map;
layout(set = 0, binding = 2) uniform sampler2D metallic_roughness_map;
layout(set = 0, binding = 3) uniform sampler2D normal_map;
layout(set = 0, binding = 4) uniform sampler2D occlusion_map;
layout(set = 0, binding = 5) uniform sampler2D emissive_map;

// The bits of `material.flags`.
const uint MAT_BASE_MAP = 1u;
const uint MAT_MR_MAP = 2u;
const uint MAT_NORMAL_MAP = 4u;
const uint MAT_OCCLUSION_MAP = 8u;
const uint MAT_EMISSIVE_MAP = 16u;
const uint MAT_DOUBLE_SIDED = 32u;
const uint MAT_ALPHA_MASK = 64u;
const uint MAT_ALPHA_BLEND = 128u;
// The smallest width of the highlight (roughness squared), and how much
// light a surface that is not metal reflects straight back.
const float MATERIAL_MIN_A = 0.05;
const float DIELECTRIC_F0 = 0.04;
// The studio lights of mesh3d.vert.
const float STUDIO_KEY = 0.75;
const float STUDIO_FILL = 0.25;
const float FILL_X = -0.48;
const float FILL_Y = -0.36;
const float FILL_Z = 0.8;

// A color packed as r g b a bytes (r lowest) as four numbers 0..1.
vec4 unpack_color(uint c) {
    return vec4(float(c & 255u), float((c >> 8) & 255u), float((c >> 16) & 255u), float(c >> 24)) / 255.0;
}

// An sRGB value 0..1 as linear light (the exact sRGB curve).
float srgb_to_linear(float c) {
    return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}

// Linear light 0..1 as an sRGB value (the exact sRGB curve).
float linear_to_srgb(float c) {
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

// A texel with straight alpha (the textures hold premultiplied texels).
vec4 straight_alpha(vec4 t) {
    return t.a > 0.0 ? vec4(t.rgb / t.a, t.a) : vec4(0.0);
}

// The unit normal n bent by the texel t of a normal map (tangent space,
// 0..1). The tangent frame is a cotangent frame: x follows u, y goes
// against v (up in the picture), from the changes dp_* of the position and
// duv_* of the texture coordinates between pixels.
vec3 bend_normal(vec3 n, vec3 dp_dx, vec3 dp_dy, vec2 duv_dx, vec2 duv_dy, vec3 t, float scale) {
    vec3 c1 = cross(n, dp_dx);
    vec3 c2 = cross(dp_dy, n);
    // its sign: whether the pixels run with or against the surface
    float det = dot(dp_dx, c2);
    float side = det < 0.0 ? -1.0 : 1.0;
    vec3 tangent = (c2 * duv_dx.x + c1 * duv_dy.x) * side;
    vec3 bitangent = -(c2 * duv_dx.y + c1 * duv_dy.y) * side;
    float len = max(dot(tangent, tangent), dot(bitangent, bitangent));
    if (len <= 1e-20) {
        return n;
    }
    float inv = 1.0 / sqrt(len);
    vec3 v = vec3((t.xy * 2.0 - 1.0) * scale * inv, t.z * 2.0 - 1.0);
    vec3 bent = tangent * v.x + bitangent * v.y + n * v.z;
    return bent / max(length(bent), 1e-12);
}

// The light (linear) a surface with the unit view space normal n sends to
// the viewer. `ambient_light` is the ambient light after the occlusion.
vec3 light_material(vec3 n, vec3 base, float metallic, float roughness, vec3 ambient_light, vec3 light) {
    float key = max(-dot(n, light), 0.0);
    float fill = max(dot(n, vec3(FILL_X, FILL_Y, FILL_Z)), 0.0);
    // the direction half way between the light and the viewer (0, 0, 1)
    vec3 half_way = vec3(-light.x, -light.y, 1.0 - light.z);
    half_way /= max(length(half_way), 1e-12);
    float a = max(roughness * roughness, MATERIAL_MIN_A);
    float power = max(2.0 / (a * a) - 2.0, 1.0);
    float highlight = key > 0.0 ? (power + 2.0) / 8.0 * pow(max(dot(n, half_way), 0.0), power) * STUDIO_KEY * key : 0.0;
    float lights = STUDIO_KEY * key + STUDIO_FILL * fill;
    vec3 diffuse = base * (1.0 - metallic);
    vec3 f0 = mix(vec3(DIELECTRIC_F0), base, metallic);
    return diffuse * (ambient_light + lights) + f0 * (ambient_light + STUDIO_FILL * fill + highlight);
}

void main() {
    uint flags = material.flags;
    vec4 base = material.base_color;
    if ((flags & MAT_BASE_MAP) != 0u) {
        vec4 t = straight_alpha(texture(base_map, v_uv));
        base *= vec4(srgb_to_linear(t.r), srgb_to_linear(t.g), srgb_to_linear(t.b), t.a);
    }
    float alpha = 1.0;
    if ((flags & MAT_ALPHA_MASK) != 0u) {
        if (base.a < material.alpha_cutoff) {
            discard;
        }
    } else if ((flags & MAT_ALPHA_BLEND) != 0u) {
        alpha = clamp(base.a, 0.0, 1.0);
    }
    float metallic = material.metallic;
    float roughness = material.roughness;
    if ((flags & MAT_MR_MAP) != 0u) {
        vec4 t = straight_alpha(texture(metallic_roughness_map, v_uv));
        roughness *= t.g;
        metallic *= t.b;
    }
    vec3 n = v_mesh_normal / max(length(v_mesh_normal), 1e-12);
    if (!gl_FrontFacing && (flags & MAT_DOUBLE_SIDED) != 0u) {
        n = -n;
    }
    // Derivatives are taken here, where every pixel of the quad runs
    // (not inside a branch that depends on the pixel).
    vec3 dp_dx = dFdx(v_mesh_position);
    vec3 dp_dy = dFdy(v_mesh_position);
    vec2 duv_dx = dFdx(v_uv);
    vec2 duv_dy = dFdy(v_uv);
    if ((flags & MAT_NORMAL_MAP) != 0u) {
        n = bend_normal(n, dp_dx, dp_dy, duv_dx, duv_dy, straight_alpha(texture(normal_map, v_uv)).rgb, material.normal_scale);
    }
    n = vec3(dot(push.normal0.xyz, n), dot(push.normal1.xyz, n), dot(push.normal2.xyz, n));
    n /= max(length(n), 1e-12);
    float occlusion = 1.0;
    if ((flags & MAT_OCCLUSION_MAP) != 0u) {
        occlusion = 1.0 + (straight_alpha(texture(occlusion_map, v_uv)).r - 1.0) * material.occlusion_strength;
    }
    vec4 ambient_color = unpack_color(push.ambient);
    vec3 ambient_light = vec3(srgb_to_linear(ambient_color.r), srgb_to_linear(ambient_color.g), srgb_to_linear(ambient_color.b)) * occlusion;
    vec3 light = vec3(push.normal0.w, push.normal1.w, push.normal2.w);
    vec3 rgb = light_material(n, base.rgb, metallic, roughness, ambient_light, light);
    vec3 emissive = material.emissive;
    if ((flags & MAT_EMISSIVE_MAP) != 0u) {
        vec4 t = straight_alpha(texture(emissive_map, v_uv));
        emissive *= vec3(srgb_to_linear(t.r), srgb_to_linear(t.g), srgb_to_linear(t.b));
    }
    rgb = clamp(rgb + emissive, 0.0, 1.0);
    rgb = vec3(linear_to_srgb(rgb.r), linear_to_srgb(rgb.g), linear_to_srgb(rgb.b));
    out_color = vec4(rgb * alpha, alpha);
}
