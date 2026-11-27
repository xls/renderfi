//! The shared GPU test `flip` (crates/rf-render/tests/gpu/flip.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/flip.rs"]
mod suite;
