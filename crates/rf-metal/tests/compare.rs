//! The shared GPU test `compare` (crates/rf-render/tests/gpu/compare.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/compare.rs"]
mod suite;
