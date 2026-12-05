//! rf-d3d12: the Direct3D 12 backend of renderfi (Windows).
//!
//! [`D3d12Renderer`] is `rf_render::gpu::GpuRenderer` over [`D3d12Device`]:
//! the frame code (the order of uploads, target fills, effect layers and
//! passes, render targets, reading pixels back) is the one of every GPU
//! backend, in `rf-render::gpu`. This crate only maps its calls to
//! Direct3D (`rf_render::gpu::Device`).
//!
//! Requirements: **Windows 10** with a Direct3D 12 adapter (feature level
//! 11.0). No crates and no import libraries: COM interfaces are declared by
//! hand (`sys.rs`) and the DLLs are opened at run time (`loader.rs`), so a
//! program still starts without them and `D3d12Renderer::new` returns an
//! error. On other systems this crate is empty.
//!
//! - Headless: `render_to_surface` renders offscreen and reads the pixels
//!   back (tests, golden images).
//! - Windows: [`D3d12Device::create_hwnd_target`] takes the raw `HWND`
//!   from the host (this crate does not depend on rf-platform), then
//!   `present` draws and shows a frame (vsync).
//! - Render targets: named textures an image node shows, filled by a display
//!   list, by the built-in 3D pipeline or by app code with raw Direct3D
//!   pointers (`targets.rs`, `mesh3d.rs`).
//! - GPU times on the profiler's GPU lane (`timing.rs`).
//!
//! Environment:
//! - `RF_D3D12_DEBUG=1` turns on the Direct3D debug layer (the Windows
//!   feature "Graphics Tools") and prints its messages to stderr.
//! - `RF_D3D12_WARP=1` uses the software adapter (WARP).
//! - `RF_D3D12_SHADER_CACHE=0` turns the shader cache off.
//!
//! The shaders are `shaders/hlsl/*.hlsl`, made from the GLSL shaders. They
//! are compiled at run time and cached, or built in with the feature
//! `precompiled-shaders` (see `shaders.rs`).
// the items the docs above link to exist only on Windows
#![cfg_attr(not(windows), allow(rustdoc::broken_intra_doc_links))]
#![cfg(windows)]

mod device;
mod layers;
mod loader;
mod mesh3d;
mod renderer;
mod shaders;
mod swapchain;
#[rustfmt::skip] // mechanical bindings, laid out like the Windows headers
mod sys;
mod targets;
mod timing;

pub use device::Error;
pub use renderer::{D3d12Device, D3d12Options, D3d12Renderer};
pub use rf_render::Overlay;
pub use rf_render::gpu::{FrameStats, PresentHook};
pub use swapchain::SwapchainTarget;
pub use targets::{TargetPass, TargetRenderer};
