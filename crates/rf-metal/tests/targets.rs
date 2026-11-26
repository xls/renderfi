//! The shared GPU test `targets` (crates/rf-render/tests/gpu/targets.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/targets.rs"]
mod suite;
