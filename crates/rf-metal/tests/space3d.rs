//! The shared GPU test `space3d` (crates/rf-render/tests/gpu/space3d.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/space3d.rs"]
mod suite;
