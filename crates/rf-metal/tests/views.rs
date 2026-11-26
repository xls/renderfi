//! The shared GPU test `views` (crates/rf-render/tests/gpu/views.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/views.rs"]
mod suite;
