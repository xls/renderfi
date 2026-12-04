//! The shared GPU test `filter_graph` (crates/rf-render/tests/gpu/filter_graph.rs) for this backend.
#![cfg(target_vendor = "apple")]

mod backend;
#[path = "../../rf-render/tests/gpu/filter_graph.rs"]
mod suite;
