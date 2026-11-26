//! rf-gen: spec/renderfi.rfspec -> C header, Rust FFI types, reflection tables, JSON schema.
//!
//!   cargo run -p rf-gen            regenerate all outputs
//!   cargo run -p rf-gen -- --check exit 1 if any output is stale (CI)
//!
//! Zero dependencies. The spec syntax is documented at the top of the spec file.

mod emit_c;
mod emit_cpp;
mod emit_json;
mod emit_python;
mod emit_rust;
mod spec;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let check = std::env::args().any(|a| a == "--check");
    let root = workspace_root();
    let spec_path = root.join("spec/renderfi.rfspec");
    let text = match std::fs::read_to_string(&spec_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("rf-gen: cannot read {}: {e}", spec_path.display());
            return ExitCode::FAILURE;
        }
    };
    let spec = match spec::parse(&text).and_then(|s| spec::validate(&s).map(|_| s)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("rf-gen: {}:{e}", spec_path.display());
            return ExitCode::FAILURE;
        }
    };

    let outputs: Vec<(PathBuf, String)> = vec![
        (root.join("include/renderfi/renderfi.h"), emit_c::header(&spec)),
        (root.join("include/renderfi/renderfi.hpp"), emit_cpp::header(&spec)),
        (root.join("crates/rf-capi/src/generated.rs"), emit_rust::capi(&spec)),
        (root.join("crates/rf-core/src/builtin.rs"), emit_rust::builtin(&spec)),
        (root.join("docs/api.json"), emit_json::schema(&spec)),
        (root.join("bindings/python/renderfi.py"), emit_python::binding(&spec)),
    ];

    let mut stale = false;
    for (path, content) in outputs {
        let old = std::fs::read_to_string(&path).ok();
        if old.as_deref() == Some(content.as_str()) {
            continue;
        }
        if check {
            eprintln!("rf-gen: stale: {}", rel(&root, &path));
            stale = true;
        } else {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).expect("create output dir");
            }
            std::fs::write(&path, content).expect("write output");
            println!("rf-gen: wrote {}", rel(&root, &path));
        }
    }
    if stale {
        eprintln!("rf-gen: run `cargo run -p rf-gen` to regenerate");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("workspace root")
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}
