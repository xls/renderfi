//! The shared GPU test `svg` (crates/rf-render/tests/gpu/svg.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/svg.rs"]
mod suite;
