//! The shared GPU test `boxes` (crates/rf-render/tests/gpu/boxes.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/boxes.rs"]
mod suite;
