//! The shared GPU test `modeler` (crates/rf-render/tests/gpu/modeler.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/modeler.rs"]
mod suite;
