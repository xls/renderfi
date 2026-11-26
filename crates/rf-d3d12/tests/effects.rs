//! The shared GPU test `effects` (crates/rf-render/tests/gpu/effects.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/effects.rs"]
mod suite;
