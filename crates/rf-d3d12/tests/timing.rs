//! The shared GPU test `timing` (crates/rf-render/tests/gpu/timing.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/timing.rs"]
mod suite;
