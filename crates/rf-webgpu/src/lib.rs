//! rf-webgpu: the WebGPU backend of renderfi, for the web (WebAssembly).
//!
//! `WebGpuRenderer` is `rf_render::gpu::GpuRenderer` over `WebGpuDevice`,
//! as the renderers of rf-vulkan, rf-metal and rf-d3d12 are: the frame code
//! (the order of uploads, target fills, effect layers and passes, render
//! targets, reading pixels back) is the one of every GPU backend, in
//! `rf-render::gpu`. This crate only maps its calls to WebGPU
//! (`rf_render::gpu::Device`).
//!
//! - The window: `WebGpuDevice::create_canvas_target` (the page's canvas),
//!   then `present` draws and shows a frame.
//! - Render targets: named textures an image node shows, filled by a
//!   display list or by app code (`targets.rs`; the API is
//!   [`rf_render::gpu::RenderTargets`]).
//! - Effect layers (filters, blend modes, masks, opacity, backdrops): the
//!   steps of the frame (`rf_render::gpu::Step`) are render passes into
//!   pool textures and copies between them, all in one list of commands.
//!   Each pass picks the size of its target from the viewport buffer with
//!   a dynamic offset.
//!
//! # How WebGPU is called
//!
//! With no crates: through C functions that the page's loader
//! (`web/renderfi.js`) gives to the program (see `js.rs`). The loader asks
//! the browser for the GPU device before the program starts, because that
//! takes a promise and Rust code here cannot wait for one. A browser
//! without WebGPU never starts the program: the loader shows a message.
//!
//! # What differs from the other backends
//!
//! - The browser orders everything: a write to a buffer or a texture
//!   happens after the frames that were given to the GPU before it. So one
//!   set of buffers is enough (no slots per frame in flight, no waiting).
//! - Atlas texels go from the CPU page into the texture with one call
//!   (`writeTexture`, no staging buffer).
//! - No LCD text: it needs dual-source blending, which is an optional
//!   feature of WebGPU, and a browser does not tell the layout of the
//!   screen's color stripes.
//! - No pixels can be read back at once (a browser gives them through a
//!   promise), so there is no `render_to_surface`. The tests read the
//!   canvas from JavaScript. Pixels of render targets are read back
//!   (`request_target_pixels`): their buffers are mapped after the
//!   frame, and `take_target_pixels` gives them once the page mapped them.
//! - A render target has one mip level: shown smaller than it is, it is
//!   filtered from its full size.
//! - 3D scenes (`set_target_scene`, `mesh3d.rs`): one pipeline for each
//!   culling and depth state (WebGPU has no dynamic states), and the
//!   multisampled and depth textures are made per target size (all
//!   attachments of a WebGPU pass have one size).
//!
//! The shaders are in `shaders/wgsl/` (see [`shaders`]).

pub mod shaders;

#[cfg(target_arch = "wasm32")]
mod js;
#[cfg(target_arch = "wasm32")]
mod mesh3d;
#[cfg(target_arch = "wasm32")]
mod renderer;
#[cfg(target_arch = "wasm32")]
mod targets;

#[cfg(target_arch = "wasm32")]
pub use renderer::{CanvasTarget, Error, WebGpuDevice, WebGpuOptions, WebGpuRenderer};
#[cfg(target_arch = "wasm32")]
pub use rf_render::Overlay;
#[cfg(target_arch = "wasm32")]
pub use rf_render::gpu::{FrameStats, PresentHook};
#[cfg(target_arch = "wasm32")]
pub use targets::{TargetPass, TargetRenderer};
