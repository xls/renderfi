//! The shared GPU test `view_transition` (crates/rf-render/tests/gpu/view_transition.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/view_transition.rs"]
mod suite;
