//! The shared GPU test `pictures` (crates/rf-render/tests/gpu/pictures.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/pictures.rs"]
mod suite;
