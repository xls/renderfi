//! The renderer the shared GPU tests (crates/rf-render/tests/gpu) run against.
#![allow(dead_code, unused_imports)]

pub use rf_metal::{MetalOptions as Options, MetalRenderer as Gpu};

/// For messages.
pub const NAME: &str = "Metal";
/// In the names of the images a failed comparison writes.
pub const FILE: &str = "metal";
/// How the backend's CPU zones start in a trace ("mtl.record").
pub const ZONES: &str = "mtl";
/// The profiler gets a GPU zone for each part of a frame, not only for the frame.
pub const TIMES_PASSES: bool = false;
