//! The shared GPU test `scene3d` (crates/rf-render/tests/gpu/scene3d.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/scene3d.rs"]
mod suite;
