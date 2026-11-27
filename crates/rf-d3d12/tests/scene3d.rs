//! The shared GPU test `scene3d` (crates/rf-render/tests/gpu/scene3d.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/scene3d.rs"]
mod suite;
