//! The shared GPU test `native` (crates/rf-render/tests/gpu/native.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/native.rs"]
mod suite;
