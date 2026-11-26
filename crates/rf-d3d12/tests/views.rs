//! The shared GPU test `views` (crates/rf-render/tests/gpu/views.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/views.rs"]
mod suite;
