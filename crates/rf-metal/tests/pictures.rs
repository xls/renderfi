//! The shared GPU test `pictures` (crates/rf-render/tests/gpu/pictures.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/pictures.rs"]
mod suite;
