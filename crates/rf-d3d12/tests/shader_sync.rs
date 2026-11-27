//! The HLSL shaders (shaders/hlsl) are hand translations of the GLSL
//! shaders (shaders). This test runs on every system and fails when the two
//! drift apart in a way a program can see:
//!
//! - both files of a pair define the same functions, in the same order;
//! - both define the same constants with the same values;
//! - the table at the top of the HLSL file lists every function;
//! - the vertex stage of the 3D pipeline has the same functions and
//!   constants in MSL and in Rust too (the CPU renderer runs it).
//!
//! It does not compare what the functions do. For that,
//! `scripts/check_hlsl_on_vulkan.sh --run` draws the rf-vulkan test pictures
//! with the HLSL shaders, and `cargo test -p rf-d3d12` on Windows draws them
//! with Direct3D.

use std::path::PathBuf;

fn read(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The lines of a shader that are code at the top level: no comments, no
/// preprocessor lines, nothing indented.
fn top_level(source: &str) -> impl Iterator<Item = &str> {
    source.lines().filter(|l| !l.is_empty() && !l.starts_with([' ', '\t', '/', '#', '}', '[']))
}

/// Names of the functions a shader defines: lines like `float name(...) {`.
fn functions(source: &str) -> Vec<String> {
    let not_functions = ["layout", "struct", "cbuffer", "const", "static"];
    top_level(source)
        .filter(|l| l.trim_end().ends_with('{') && l.contains('(') && !not_functions.iter().any(|w| l.starts_with(w)))
        .filter_map(|l| l.split('(').next()?.split_whitespace().last().map(str::to_string))
        .collect()
}

/// The constants a shader defines, as (type, name, value): lines like
/// `const uint KIND_RECT = 0u;` (GLSL) or `static const uint ...` (HLSL).
fn constants(source: &str) -> Vec<(String, String, String)> {
    top_level(source)
        .filter_map(|l| l.strip_prefix("static ").unwrap_or(l).strip_prefix("const "))
        .filter_map(|l| {
            let (declaration, value) = l.split_once('=')?;
            let mut words = declaration.split_whitespace();
            let (kind, name) = (words.next()?, words.next()?);
            Some((kind.to_string(), name.to_string(), value.split(';').next()?.trim().to_string()))
        })
        .collect()
}

/// The function names in the table of the HLSL header: the comment lines
/// with two columns, `//   glsl_name   hlsl_name   (note)`, from the line
/// with the column titles (`GLSL (...)   HLSL (...)`) to the next empty
/// comment line.
fn listed(hlsl: &str) -> Vec<(String, String)> {
    hlsl.lines()
        .skip_while(|l| !l.contains("GLSL ("))
        .skip(1)
        .take_while(|l| l.trim() != "//")
        .filter_map(|l| {
            let mut words = l.trim_start_matches('/').split_whitespace();
            let (glsl, hlsl) = (words.next()?, words.next()?);
            let is_name = |w: &str| w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            let rest = words.next();
            (is_name(glsl) && is_name(hlsl) && rest.is_none_or(|r| r.starts_with('('))).then(|| (glsl.to_string(), hlsl.to_string()))
        })
        .collect()
}

#[test]
fn glsl_and_hlsl_have_the_same_functions_and_constants() {
    for (glsl_name, hlsl_name) in [("ui.vert", "hlsl/ui.vs.hlsl"), ("ui.frag", "hlsl/ui.ps.hlsl"), ("mesh3d.vert", "hlsl/mesh3d.vs.hlsl"), ("mesh3d.frag", "hlsl/mesh3d.ps.hlsl")] {
        let (glsl, hlsl) = (read(glsl_name), read(hlsl_name));
        let (glsl_functions, hlsl_functions) = (functions(&glsl), functions(&hlsl));
        assert!(glsl_functions.contains(&"main".to_string()), "{glsl_name}: no functions found; did the code style change?");
        assert_eq!(glsl_functions, hlsl_functions, "{glsl_name} and {hlsl_name} define different functions");
        let float_types = |list: Vec<(String, String, String)>| list;
        assert_eq!(float_types(constants(&glsl)), float_types(constants(&hlsl)), "{glsl_name} and {hlsl_name} define different constants");
        let table = listed(&hlsl);
        let pairs: Vec<(String, String)> = hlsl_functions.iter().map(|f| (f.clone(), f.clone())).collect();
        assert_eq!(table, pairs, "the table at the top of {hlsl_name} does not list its functions");
    }
}

/// The vertex stage of the 3D pipeline exists four times: in GLSL, HLSL
/// (checked above), MSL and Rust (`rf_render::mesh3d::vertex_stage`).
#[test]
fn the_3d_vertex_stage_is_the_same_in_every_language() {
    let glsl = read("mesh3d.vert");
    let msl = read("msl/mesh3d.metal");
    let rust = read("../crates/rf-render/src/mesh3d.rs") + &read("../crates/rf-render/src/scene3d.rs");
    let constants = constants(&glsl);
    assert!(constants.len() > 10, "mesh3d.vert: no constants found; did the code style change?");
    for (kind, name, value) in constants {
        assert!(msl.contains(&format!("constant {kind} {name} = {value};")), "mesh3d.metal: {name} is missing or differs");
        let (rust_kind, rust_value) = if kind == "uint" { ("u32", value.trim_end_matches('u')) } else { ("f32", value.as_str()) };
        assert!(rust.contains(&format!("const {name}: {rust_kind} = {rust_value};")), "rf-render mesh3d.rs: {name} is missing or differs");
    }
    for function in functions(&glsl).iter().filter(|f| *f != "main") {
        assert!(msl.contains(&format!(" {function}(")), "mesh3d.metal: no function {function}");
        assert!(rust.contains(&format!("\nfn {function}(")), "rf-render mesh3d.rs: no function {function}");
    }
}

#[test]
fn the_variants_of_the_ui_pixel_shader_are_the_ones_the_scripts_build() {
    // the defines the HLSL source knows, and the ones the script compiles
    let hlsl = read("hlsl/ui.ps.hlsl");
    let script = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/compile_shaders_hlsl.ps1")).expect("the script");
    for define in ["TRANSFORMS", "EFFECTS", "LCD"] {
        assert!(hlsl.contains(&format!("#ifdef {define}")), "ui.ps.hlsl has no variant {define}");
        assert!(script.contains(define), "compile_shaders_hlsl.ps1 does not build the variant {define}");
    }
    for name in ["ui.vs", "ui.ps", "ui.transforms.ps", "ui.effects.ps", "ui.lcd.ps", "mesh3d.vs", "mesh3d.ps"] {
        assert!(script.contains(&format!("\"{name}\"")), "compile_shaders_hlsl.ps1 does not build {name}.cso");
    }
}
