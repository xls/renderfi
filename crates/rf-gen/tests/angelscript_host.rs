//! The AngelScript example host (examples/angelscript) builds against the
//! generated bindings (bindings/angelscript) and passes its headless test:
//! a script UI, native widgets written in script, a forced script exception
//! that becomes a diagnostic, hot reload that keeps state, and a plugin that
//! is unloaded and loaded again. No window is opened.
//!
//! It needs a C++ compiler, AngelScript in third_party/angelscript
//! (scripts/bootstrap_angelscript.sh) and the C library
//! (cargo build --release -p rf-capi). Without one of them it is skipped
//! with a message: it never downloads anything and never runs cargo.

use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The newest change to what the C library is built from.
fn newest_source(root: &Path) -> Option<SystemTime> {
    let mut newest = mtime(&root.join("spec/renderfi.rfspec"))?;
    for e in std::fs::read_dir(root.join("crates/rf-capi/src")).ok()?.flatten() {
        if let Some(t) = mtime(&e.path()) {
            newest = newest.max(t);
        }
    }
    Some(newest)
}

#[test]
fn angelscript_example_host() {
    if !cfg!(target_os = "linux") {
        eprintln!("skipped: scripts/build_angelscript_example.sh is for Linux (docs/guide/scripting.md has the other systems)");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let target = std::env::var_os("CARGO_TARGET_DIR").map(Into::into).unwrap_or_else(|| root.join("target"));
    let lib = target.join("release/librenderfi_c.a");
    match (mtime(&lib), newest_source(&root)) {
        (None, _) => {
            eprintln!("skipped: {} is not built (cargo build --release -p rf-capi)", lib.display());
            return;
        }
        (Some(built), Some(source)) if built < source => {
            eprintln!("skipped: {} is older than its sources (cargo build --release -p rf-capi)", lib.display());
            return;
        }
        _ => {}
    }
    let out = Command::new("sh").arg(root.join("scripts/build_angelscript_example.sh")).args(["--no-cargo", "--no-fetch"]).current_dir(&root).output();
    let out = match out {
        Ok(o) => o,
        Err(e) => {
            eprintln!("skipped: cannot run sh ({e})");
            return;
        }
    };
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.code() == Some(77) {
        eprintln!("{}", text.trim());
        return;
    }
    assert!(out.status.success(), "the AngelScript example failed:\n{text}");
    assert!(text.contains("PASSED"), "the AngelScript test did not pass:\n{text}");
    eprintln!("{text}");
}
