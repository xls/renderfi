//! The shared GPU test `feed` (crates/rf-render/tests/gpu/feed.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/feed.rs"]
mod suite;
