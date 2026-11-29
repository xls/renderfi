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
// How light a surface that is not metal reflects straight back, and the
// smallest roughness (a smaller one makes a highlight thinner than a pixel).
const float DIELECTRIC_F0 = 0.04;
const float MIN_ROUGHNESS = 0.045;
// Specular anti-aliasing: where the normal turns fast from pixel to pixel,
// the highlight gets wider, so it does not break into hard bright spots.
const float AA_VARIANCE = 0.15;
const float AA_THRESHOLD = 0.2;
// The studio lights of mesh3d.vert: how strong the key and the fill light
// are, and where the fill light is (view space, towards the light).
const float STUDIO_KEY = 0.75;
const float STUDIO_FILL = 0.25;
const float FILL_X = -0.48;
const float FILL_Y = -0.36;
const float FILL_Z = 0.8;
// A soft light from above in the view, like the big soft box of a studio:
// it only shows in reflections, so metal has something to reflect.
const float STUDIO_SKY = 0.6;
// Khronos PBR Neutral tone mapping: colors up to TONE_START stay as they
// are, brighter ones roll off towards white.
const float TONE_START = 0.76;
const float TONE_DESATURATION = 0.15;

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
// 0..1, glTF: x along u, y up in the picture). The tangent frame is a
// cotangent frame: x follows u, y goes against v (v grows down the
// picture), from the changes dp_* of the position and duv_* of the texture
// coordinates between pixels. It does not depend on which way the screen's
// y axis points: when dp_dy and duv_dy change sign, `side` does too. Where
// the texture coordinates do not span an area (a seam, a triangle whose
// UVs lie on a line) the frame is not known, and n stays as it is.
vec3 bend_normal(vec3 n, vec3 dp_dx, vec3 dp_dy, vec2 duv_dx, vec2 duv_dy, vec3 t, float scale) {
    float uv_area = duv_dx.x * duv_dy.y - duv_dx.y * duv_dy.x;
    float uv_size = dot(duv_dx, duv_dx) + dot(duv_dy, duv_dy);
    if (abs(uv_area) <= 0.001 * uv_size || uv_size <= 0.0) {
        return n;
    }
    vec3 c1 = cross(n, dp_dx);
    vec3 c2 = cross(dp_dy, n);
    // its sign: whether the pixels run with or against the surface
    float det = dot(dp_dx, c2);
    float side = det < 0.0 ? -1.0 : 1.0;
    vec3 tangent = (c2 * duv_dx.x + c1 * duv_dy.x) * side;
    vec3 bitangent = -(c2 * duv_dx.y + c1 * duv_dy.y) * side;
    float len = max(dot(tangent, tangent), dot(bitangent, bitangent));
    if (len <= 1e-30) {
        return n;
    }
    float inv = 1.0 / sqrt(len);
    vec3 v = vec3((t.xy * 2.0 - 1.0) * scale * inv, t.z * 2.0 - 1.0);
    vec3 bent = tangent * v.x + bitangent * v.y + n * v.z;
    float bent_len = length(bent);
    if (bent_len <= 1e-6) {
        return n;
    }
    return bent / bent_len;
}

// The roughness made wider where the normal changes fast between pixels
// (dn_dx and dn_dy, the changes of the unit normal): specular
// anti-aliasing after Kaplanyan and Tokuyoshi, as in Filament.
float filter_roughness(float roughness, vec3 dn_dx, vec3 dn_dy) {
    float variance = AA_VARIANCE * (dot(dn_dx, dn_dx) + dot(dn_dy, dn_dy));
    float a2 = roughness * roughness * roughness * roughness;
    float wider = clamp(a2 + min(2.0 * variance, AA_THRESHOLD), 0.0, 1.0);
    return sqrt(sqrt(wider));
}

// The light (linear) one light from the unit direction l (towards the
// light) sends to the viewer: the glTF BRDF (Lambert diffuse, GGX
// distribution, height-correlated Smith visibility, Schlick Fresnel), as in
// the Khronos glTF Sample Viewer, times dot(n, l) and times pi (so a light
// of strength 1 lights a white surface that faces it to 1). nv = dot(n, v) > 0.
vec3 brdf(vec3 n, vec3 l, float nv, vec3 diffuse, vec3 f0, float a2) {
    float nl = dot(n, l);
    if (nl <= 0.0) {
        return vec3(0.0);
    }
    // the viewer looks along -z: v = (0, 0, 1)
    vec3 h = l + vec3(0.0, 0.0, 1.0);
    h /= max(length(h), 1e-12);
    float nh = max(dot(n, h), 0.0);
    float vh = max(h.z, 0.0);
    float k = 1.0 - vh;
    float k2 = k * k;
    vec3 fresnel = f0 + (vec3(1.0) - f0) * (k2 * k2 * k);
    float d = nh * nh * (a2 - 1.0) + 1.0;
    float distribution = a2 / (d * d);
    float gv = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    float gl = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    float visibility = 0.5 / max(gv + gl, 1e-12);
    return ((vec3(1.0) - fresnel) * diffuse + fresnel * (distribution * visibility)) * nl;
}

// The light (linear, before the tone mapping) a surface with the unit
// view space normal n sends to the viewer. `ambient_light` is the ambient
// light after the occlusion; it lights the surface from all around (the
// diffuse part, and the specular part with the split-sum approximation of
// Karis). The specular part also reflects the soft light from above
// (STUDIO_SKY, after the occlusion too).
vec3 light_material(vec3 n, vec3 base, float metallic, float roughness, vec3 ambient_light, float occlusion, vec3 light) {
    vec3 diffuse = base * (1.0 - metallic);
    vec3 f0 = mix(vec3(DIELECTRIC_F0), base, metallic);
    float a = roughness * roughness;
    float a2 = a * a;
    float nv = clamp(n.z, 0.0001, 1.0);
    vec3 rgb = brdf(n, -light, nv, diffuse, f0, a2) * STUDIO_KEY;
    rgb += brdf(n, vec3(FILL_X, FILL_Y, FILL_Z), nv, diffuse, f0, a2) * STUDIO_FILL;
    // the light from all around: how much of it the specular lobe reflects
    vec4 r = vec4(-1.0, -0.0275, -0.572, 0.022) * roughness + vec4(1.0, 0.0425, 1.04, -0.04);
    float a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    vec2 ab = vec2(-1.04, 1.04) * a004 + r.zw;
    // the reflected direction r = reflect(-v, n) points up as far as
    // r.y = 2 n.y n.z; a rough surface sees the mean of the sky (0.5)
    float up = clamp(n.y * n.z + 0.5, 0.0, 1.0);
    float sky = STUDIO_SKY * occlusion * (up + (0.5 - up) * roughness);
    rgb += diffuse * ambient_light + (f0 * ab.x + vec3(ab.y)) * (ambient_light + vec3(sky));
    return rgb;
}

// Linear light (any brightness) as linear light 0..1: the Khronos PBR
// Neutral tone mapping. Base colors stay as they are; highlights roll off
// to white instead of clipping.
vec3 tone_map(vec3 c) {
    float low = min(c.r, min(c.g, c.b));
    float offset = low < 0.08 ? low - 6.25 * low * low : 0.04;
    vec3 x = c - vec3(offset);
    float peak = max(x.r, max(x.g, x.b));
    if (peak < TONE_START) {
        return x;
    }
    float d = 1.0 - TONE_START;
    float new_peak = 1.0 - d * d / (peak + d - TONE_START);
    float g = 1.0 - 1.0 / (TONE_DESATURATION * (peak - new_peak) + 1.0);
    return mix(x * (new_peak / peak), vec3(new_peak), g);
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
    float normal_len = length(v_mesh_normal);
    vec3 n = v_mesh_normal / max(normal_len, 1e-12);
    if (!gl_FrontFacing && (flags & MAT_DOUBLE_SIDED) != 0u) {
        n = -n;
    }
    // Derivatives are taken here, where every pixel of the quad runs
    // (not inside a branch that depends on the pixel).
    vec3 dp_dx = dFdx(v_mesh_position);
    vec3 dp_dy = dFdy(v_mesh_position);
    vec2 duv_dx = dFdx(v_uv);
    vec2 duv_dy = dFdy(v_uv);
    vec3 dn_dx = dFdx(v_mesh_normal) / max(normal_len, 1e-12);
    vec3 dn_dy = dFdy(v_mesh_normal) / max(normal_len, 1e-12);
    roughness = filter_roughness(clamp(roughness, MIN_ROUGHNESS, 1.0), dn_dx, dn_dy);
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
    vec3 rgb = light_material(n, base.rgb, clamp(metallic, 0.0, 1.0), roughness, ambient_light, occlusion, light);
    vec3 emissive = material.emissive;
    if ((flags & MAT_EMISSIVE_MAP) != 0u) {
        vec4 t = straight_alpha(texture(emissive_map, v_uv));
        emissive *= vec3(srgb_to_linear(t.r), srgb_to_linear(t.g), srgb_to_linear(t.b));
    }
    rgb = clamp(tone_map(max(rgb + emissive, vec3(0.0))), 0.0, 1.0);
    rgb = vec3(linear_to_srgb(rgb.r), linear_to_srgb(rgb.g), linear_to_srgb(rgb.b));
    out_color = vec4(rgb * alpha, alpha);
}
