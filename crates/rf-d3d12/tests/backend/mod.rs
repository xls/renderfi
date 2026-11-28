//! The renderer the shared GPU tests (crates/rf-render/tests/gpu) run against.
#![allow(dead_code, unused_imports)]

pub use rf_d3d12::{D3d12Options as Options, D3d12Renderer as Gpu};

/// For messages.
pub const NAME: &str = "Direct3D 12";
/// In the names of the images a failed comparison writes.
pub const FILE: &str = "d3d12";
/// How the CPU zones of the shared frame code start in a trace ("gpu.record").
pub const ZONES: &str = "gpu";
/// The profiler gets a GPU zone for each part of a frame, not only for the frame.
pub const TIMES_PASSES: bool = true;
