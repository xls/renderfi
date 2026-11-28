//! Writes the HLSL, MSL and WGSL UI shaders made from the GLSL ones.
//!
//!   cargo run -p rf-shadergen              write the files
//!   cargo run -p rf-shadergen -- --check   exit 1 if a file is not current
//!
//! See lib.rs for what it does.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let check = std::env::args().any(|a| a == "--check");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if check {
        return match rf_shadergen::stale(&root) {
            Ok(stale) if stale.is_empty() => {
                println!("rf-shadergen: every shader is current");
                ExitCode::SUCCESS
            }
            Ok(stale) => {
                for path in stale {
                    eprintln!("rf-shadergen: {path} is not current: run `cargo run -p rf-shadergen`");
                }
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("rf-shadergen: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let files = match rf_shadergen::generate(&root) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("rf-shadergen: {e}");
            return ExitCode::FAILURE;
        }
    };
    for (path, text) in files {
        let full = root.join(&path);
        if std::fs::read_to_string(&full).ok().as_deref() == Some(text.as_str()) {
            continue;
        }
        if let Err(e) = std::fs::write(&full, text) {
            eprintln!("rf-shadergen: {path}: {e}");
            return ExitCode::FAILURE;
        }
        println!("rf-shadergen: wrote {path}");
    }
    ExitCode::SUCCESS
}
