//! Small shaders through the translator: what each language spells out.

use rf_shadergen::ast::Stage;
use rf_shadergen::emit::{Emitter, Target};
use rf_shadergen::{check::check, parse::parse, ui_config};

fn emit(source: &str, t: Target) -> Result<String, String> {
    let c = check(parse(source, "test.frag", Stage::Fragment)?)?;
    let cfg = ui_config();
    let mut e = Emitter::new(t, &c, &cfg, "test");
    e.module()?;
    Ok(e.out.text)
}

const SHADER: &str = "#version 450
layout(location = 0) flat in vec4 v_a;
layout(location = 0) out vec4 o;

float f(float x, int i) {
    vec3 v = min(vec3(x), 1.0);
    vec2 w = vec2(1.0, 2.0);
    if (w != vec2(0.0)) {
        v = step(0.5, v);
    }
    return (i >> 1) == 0 ? v.x : x;
}

void main() {
    o = vec4(f(v_a.x, 2));
}
";

#[test]
fn wgsl_spells_what_glsl_leaves_implicit() {
    let wgsl = emit(SHADER, Target::Wgsl).unwrap();
    assert!(wgsl.contains("var v: vec3f = min(vec3f(x), vec3f(1.0));"), "{wgsl}");
    assert!(wgsl.contains("let w: vec2f = vec2f(1.0, 2.0);"), "{wgsl}");
    assert!(wgsl.contains("if (any(w != vec2f(0.0))) {"), "{wgsl}");
    assert!(wgsl.contains("v = step(vec3f(0.5), v);"), "{wgsl}");
    assert!(wgsl.contains("return select(x, v.x, (i >> 1u) == 0);"), "{wgsl}");
    assert!(wgsl.contains("@fragment\nfn main(in: Varyings) -> @location(0) vec4f {"), "{wgsl}");
    assert!(wgsl.contains("o = vec4f(f(v_a.x, 2));\n    return o;"), "{wgsl}");
}

#[test]
fn hlsl_names_every_part_of_a_vector() {
    let hlsl = emit(SHADER, Target::Hlsl).unwrap();
    assert!(hlsl.contains("float3 v = min(float3(x, x, x), 1.0);"), "{hlsl}");
    assert!(hlsl.contains("if (any(w != float2(0.0, 0.0))) {"), "{hlsl}");
    assert!(hlsl.contains("v = step(float3(0.5, 0.5, 0.5), v);"), "{hlsl}");
    assert!(hlsl.contains("return (i >> 1) == 0 ? v.x : x;"), "{hlsl}");
    assert!(hlsl.contains("output.o = float4(f(v_a.x, 2), f(v_a.x, 2), f(v_a.x, 2), f(v_a.x, 2));") || hlsl.contains("output.o = ((float4)(f(v_a.x, 2)));"), "{hlsl}");
}

#[test]
fn msl_gives_globals_as_parameters() {
    let msl = emit(SHADER, Target::Msl).unwrap();
    assert!(msl.contains("static float f(float x, int i) {"), "{msl}");
    assert!(msl.contains("out.o = float4(f(in.v_a.x, 2));"), "{msl}");
    assert!(msl.contains("fragment FragmentOut test_fragment("), "{msl}");
}

#[test]
fn the_subset_says_what_it_does_not_know() {
    let bad = [
        ("float g(float x) { return x > 0.0 ? g2(x) : x; }", "unknown function"),
        ("float h(int i) { return float(i) + i; }", "conversion"),
        ("float k(float x) { x = 1.0; return x; }", "parameter"),
        ("float m(float x) { return x > 0.0 ? n(x) : x; }\nfloat n(float x) { return x; }", "unknown function"),
    ];
    for (body, want) in bad {
        let source = format!("#version 450\nlayout(location = 0) out vec4 o;\n{body}\nvoid main() {{\n    o = vec4(0.0);\n}}\n");
        let err = emit(&source, Target::Wgsl).unwrap_err();
        assert!(err.contains(want), "{body}: {err}");
    }
    // a branch of ?: that calls a function of the shader
    let source = "#version 450\nlayout(location = 0) out vec4 o;\nfloat n(float x) {\n    return x;\n}\nfloat m(float x) {\n    return x > 0.0 ? n(x) : x;\n}\nvoid main() {\n    o = vec4(m(1.0));\n}\n";
    assert!(emit(source, Target::Wgsl).unwrap_err().contains("if and else"));
}

/// A uniform block, textures read with `texture()` (each with a sampler of
/// its own), derivatives and gl_FrontFacing, as the 3D material shader uses
/// them.
const MATERIAL_LIKE: &str = "#version 450
layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 o;
layout(set = 0, binding = 0) uniform Mat {
    vec4 tint;
    vec3 glow;
    float cut;
} material;
layout(set = 0, binding = 1) uniform sampler2D map;

void main() {
    vec4 t = texture(map, v_uv) * material.tint;
    vec2 d = dFdx(v_uv);
    if (!gl_FrontFacing) {
        t.x = d.x;
    }
    o = vec4(t.rgb + material.glow, material.cut);
}
";

fn emit_material(t: Target) -> String {
    let c = check(parse(MATERIAL_LIKE, "test.frag", Stage::Fragment).unwrap()).unwrap();
    let cfg = rf_shadergen::material_config();
    let mut e = Emitter::new(t, &c, &cfg, "test");
    e.module().unwrap();
    e.out.text
}

#[test]
fn uniform_blocks_samplers_and_derivatives_in_every_language() {
    let hlsl = emit_material(Target::Hlsl);
    assert!(hlsl.contains("cbuffer MatBuffer : register(b1) {\n    Mat material;\n};"), "{hlsl}");
    assert!(hlsl.contains("SamplerState map_sampler : register(s0);"), "{hlsl}");
    assert!(hlsl.contains("map.Sample(map_sampler, v_uv) * material.tint"), "{hlsl}");
    assert!(hlsl.contains("ddx(v_uv)") && hlsl.contains("bool front_facing : SV_IsFrontFace;") && hlsl.contains("!input.front_facing"), "{hlsl}");
    let msl = emit_material(Target::Msl);
    assert!(msl.contains("packed_float3 glow;"), "{msl}");
    assert!(msl.contains(", bool front_facing [[front_facing]]") && msl.contains(", sampler map_sampler [[sampler(0)]]"), "{msl}");
    assert!(msl.contains("map.sample(map_sampler, in.v_uv)") && msl.contains("dfdx(in.v_uv)"), "{msl}");
    let wgsl = emit_material(Target::Wgsl);
    assert!(wgsl.contains("@group(0) @binding(0) var<uniform> material: Mat;"), "{wgsl}");
    assert!(wgsl.contains("@group(0) @binding(6) var map_sampler: sampler;"), "{wgsl}");
    assert!(wgsl.contains("textureSample(map, map_sampler, v_uv)") && wgsl.contains("dpdx(v_uv)") && wgsl.contains("@builtin(front_facing) front_facing: bool,"), "{wgsl}");
}

/// A push block with a mat4, as the 3D vertex shader (mesh3d.vert) has it:
/// `mat4 * vec4` is the one thing a matrix does, and only WGSL gets it.
const MATRIX: &str = "#version 450
layout(push_constant) uniform Push {
    mat4 mvp;
    vec4 tint;
} push;
layout(location = 0) in vec4 v_a;
layout(location = 0) out vec4 o;

void main() {
    o = push.mvp * v_a + push.tint;
}
";

#[test]
fn a_matrix_turns_a_vector_in_wgsl_only() {
    let wgsl = emit(MATRIX, Target::Wgsl).unwrap();
    assert!(wgsl.contains("    mvp: mat4x4f,"), "{wgsl}");
    assert!(wgsl.contains("o = push.mvp * v_a + push.tint;"), "{wgsl}");
    for t in [Target::Hlsl, Target::Msl] {
        assert!(emit(MATRIX, t).unwrap_err().contains("only translated to WGSL"), "{t:?}");
    }
    // nothing else of a matrix
    for body in ["o = push.tint * push.mvp;", "o = vec4(push.mvp + push.mvp);"] {
        let source = MATRIX.replace("o = push.mvp * v_a + push.tint;", body);
        assert!(emit(&source, Target::Wgsl).unwrap_err().contains("only for mat4 * vec4"), "{body}");
    }
}
