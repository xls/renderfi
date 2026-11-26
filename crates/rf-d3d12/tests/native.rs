//! The shared GPU test `native` (crates/rf-render/tests/gpu/native.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/native.rs"]
mod suite;
