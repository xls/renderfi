//! The shared GPU test `lines` (crates/rf-render/tests/gpu/lines.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/lines.rs"]
mod suite;
