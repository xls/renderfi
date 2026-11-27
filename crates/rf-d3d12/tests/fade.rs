//! The shared GPU test `fade` (crates/rf-render/tests/gpu/fade.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/fade.rs"]
mod suite;
