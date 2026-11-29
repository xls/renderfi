//! The shared GPU test `lines` (crates/rf-render/tests/gpu/lines.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/lines.rs"]
mod suite;
