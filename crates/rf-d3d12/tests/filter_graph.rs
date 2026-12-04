//! The shared GPU test `filter_graph` (crates/rf-render/tests/gpu/filter_graph.rs) for this backend.
//! It runs on Windows only: elsewhere this file is empty.
#![cfg(windows)]

mod backend;
#[path = "../../rf-render/tests/gpu/filter_graph.rs"]
mod suite;
