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
