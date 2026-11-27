//! The shared GPU test `svg` (crates/rf-render/tests/gpu/svg.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/svg.rs"]
mod suite;
