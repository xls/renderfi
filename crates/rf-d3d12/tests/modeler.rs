//! The shared GPU test `modeler` (crates/rf-render/tests/gpu/modeler.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/modeler.rs"]
mod suite;
