//! The shared GPU test `timing` (crates/rf-render/tests/gpu/timing.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/timing.rs"]
mod suite;
