//! The shared GPU test `view_transition` (crates/rf-render/tests/gpu/view_transition.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/view_transition.rs"]
mod suite;
