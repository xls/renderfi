//! The generated shaders in the repository are the ones the GLSL makes now
//! (the same as `cargo run -p rf-shadergen -- --check`).

use std::path::PathBuf;

#[test]
fn every_generated_shader_is_current() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let stale = rf_shadergen::stale(&root).unwrap_or_else(|e| panic!("{e}"));
    assert!(stale.is_empty(), "not current (run `cargo run -p rf-shadergen`): {stale:?}");
}

#[test]
fn hlsl_has_no_vector_made_from_one_number() {
    // the rule of crates/rf-d3d12/tests/hlsl_rules.rs, for the generator
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, text) in rf_shadergen::generate(&root).unwrap() {
        if path.ends_with(".hlsl") {
            for ty in ["float", "int", "uint", "bool"] {
                for n in 2..=4 {
                    for zero in ["0.0", "1.0", "0", "1"] {
                        assert!(!text.contains(&format!("{ty}{n}({zero})")), "{path}: {ty}{n}({zero})");
                    }
                }
            }
        }
    }
}
