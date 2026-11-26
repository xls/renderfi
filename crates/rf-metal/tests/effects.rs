//! The shared GPU test `effects` (crates/rf-render/tests/gpu/effects.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/effects.rs"]
mod suite;
