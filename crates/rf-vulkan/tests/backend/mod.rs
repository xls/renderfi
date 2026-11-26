//! The renderer the shared GPU tests (crates/rf-render/tests/gpu) run against.
#![allow(dead_code, unused_imports)]

pub use rf_vulkan::{VulkanOptions as Options, VulkanRenderer as Gpu};

/// For messages.
pub const NAME: &str = "Vulkan";
/// In the names of the images a failed comparison writes.
pub const FILE: &str = "vulkan";
/// How the backend's CPU zones start in a trace ("vk.record").
pub const ZONES: &str = "vk";
/// The profiler gets a GPU zone for each part of a frame, not only for the frame.
pub const TIMES_PASSES: bool = true;
