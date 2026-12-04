//! Sets `rf_metallib` when the precompiled shader libraries are there
//! (made on a Mac by scripts/compile_metal_shaders.sh). Without them the
//! MSL sources are compiled when the renderer starts.

use std::path::Path;

fn main() {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../shaders/msl");
    let names = ["ui.metallib", "ui.transform.metallib", "ui.effects.metallib", "ui.filters.metallib", "ui.lcd.metallib", "mesh3d.metallib", "mesh3d.material.metallib"];
    for name in names {
        println!("cargo:rerun-if-changed={}", dir.join(name).display());
    }
    if names.iter().all(|name| dir.join(name).is_file()) {
        println!("cargo:rustc-cfg=rf_metallib");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
