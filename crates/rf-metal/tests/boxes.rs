//! The shared GPU test `boxes` (crates/rf-render/tests/gpu/boxes.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/boxes.rs"]
mod suite;
