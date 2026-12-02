//! The shared GPU test `counts` (crates/rf-render/tests/gpu/counts.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/counts.rs"]
mod suite;
