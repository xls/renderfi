//! The shared GPU test `feed` (crates/rf-render/tests/gpu/feed.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/feed.rs"]
mod suite;
