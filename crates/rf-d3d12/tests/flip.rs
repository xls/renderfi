//! The shared GPU test `flip` (crates/rf-render/tests/gpu/flip.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/flip.rs"]
mod suite;
