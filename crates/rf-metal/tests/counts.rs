//! The shared GPU test `counts` (crates/rf-render/tests/gpu/counts.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/counts.rs"]
mod suite;
