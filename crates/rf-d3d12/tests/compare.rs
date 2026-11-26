//! The shared GPU test `compare` (crates/rf-render/tests/gpu/compare.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/compare.rs"]
mod suite;
