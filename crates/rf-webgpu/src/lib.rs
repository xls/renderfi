//! rf-webgpu: the WebGPU backend of renderfi, for the web (WebAssembly).
//!
//! It draws the frames made by [`rf_render::gpu::Builder`], like rf-vulkan,
//! rf-metal and rf-d3d12: the instance and clip tables go into buffers, the
//! changed atlas regions into textures, and each batch is one instanced
//! draw call. All the API-neutral work (batching, atlas, clips, the rules
//! of render targets) is in `rf-render::gpu`; this crate only talks to WebGPU.
//!
//! - The window: [`WebGpuRenderer::create_canvas_target`] (the page's
//!   canvas), then [`WebGpuRenderer::present`] draws and shows a frame.
//! - Render targets: named textures an image node shows, filled by a
//!   display list or by app code (`targets.rs`; the API is
//!   [`rf_render::gpu::RenderTargets`]).
//! - Effect layers (filters, blend modes, masks, opacity, backdrops): the
//!   steps of the frame (`rf_render::gpu::Step`) are render passes into
//!   pool textures and copies between them, all in one list of commands
//!   (`layers.rs`). Each pass picks the size of its target from the
//!   viewport buffer with a dynamic offset.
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
//!   canvas from JavaScript.
//! - No 3D scenes yet (`set_target_scene` draws nothing), and a render
//!   target has one mip level: shown smaller than it is, it is filtered
//!   from its full size.
//!
//! The shaders are in `shaders/wgsl/` (see [`shaders`]).

pub mod shaders;

#[cfg(target_arch = "wasm32")]
mod js;
#[cfg(target_arch = "wasm32")]
mod layers;
#[cfg(target_arch = "wasm32")]
mod renderer;
#[cfg(target_arch = "wasm32")]
mod targets;

#[cfg(target_arch = "wasm32")]
pub use renderer::{CanvasTarget, Error, WebGpuOptions, WebGpuRenderer};
#[cfg(target_arch = "wasm32")]
pub use rf_render::gpu::FrameStats;
#[cfg(target_arch = "wasm32")]
pub use targets::{TargetPass, TargetRenderer};
