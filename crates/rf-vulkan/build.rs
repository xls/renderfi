//! Packs the SPIR-V files of `shaders/` for the program: about 320 KB of
//! shader code is 90 KB packed. `src/spirv.rs` unpacks a shader when its
//! module is made.
//!
//! A packed file is the length of the SPIR-V in bytes (u32, little endian)
//! and then a raw deflate stream of the SPIR-V with its bytes in four
//! planes: the first byte of every word, then the second, the third and the
//! fourth. Most words of SPIR-V are small numbers, so three of the planes
//! are nearly all zero and pack well.

use std::path::Path;

// The compressor of rf-image, as a file: a build script that depends on the
// crate would build all of it a second time for the host.
#[allow(dead_code)]
#[path = "../rf-image/src/deflate.rs"]
mod deflate;

const SHADERS: [&str; 10] = [
    "ui.vert",
    "ui.frag",
    "ui.transform.frag",
    "ui.effects.frag",
    "ui.filters.frag",
    "mesh3d.vert",
    "mesh3d.frag",
    "mesh3d.textured.frag",
    "mesh3d.material.vert",
    "mesh3d.material.frag",
];

fn main() {
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../rf-image/src/deflate.rs");
    for name in SHADERS {
        let path = format!("../../shaders/{name}.spv");
        println!("cargo:rerun-if-changed={path}");
        let code = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(code.len().is_multiple_of(4), "{path}: SPIR-V is made of 32 bit words");
        let planes: Vec<u8> = (0..4).flat_map(|plane| code.iter().skip(plane).step_by(4).copied()).collect();
        let mut packed = (code.len() as u32).to_le_bytes().to_vec();
        packed.extend(deflate::compress(&planes));
        let to = Path::new(&out).join(format!("{name}.spv.z"));
        std::fs::write(&to, packed).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    }
}
