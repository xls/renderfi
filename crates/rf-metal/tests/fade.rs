//! The shared GPU test `fade` (crates/rf-render/tests/gpu/fade.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/fade.rs"]
mod suite;
