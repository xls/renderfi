//! The shared GPU test `targets` (crates/rf-render/tests/gpu/targets.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/targets.rs"]
mod suite;
