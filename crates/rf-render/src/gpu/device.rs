//! The [`Device`] trait: what a GPU API gives the shared frame code.
//!
//! [`GpuRenderer`](super::GpuRenderer) holds everything that is the same
//! for every GPU API: the builder, the frame slots, the atlas page table,
//! the pool textures of effect layers, the render targets, the reads of
//! target pixels, the offscreen picture, and the order of the work in a
//! frame (`record`). A backend (rf-vulkan, rf-d3d12, rf-metal, rf-webgpu)
//! implements `Device`: it makes textures and buffers, records passes,
//! draws, copies, and submits and presents frames. So a feature of a frame
//! exists on every backend or on none.
//!
//! The words used here:
//! - **slot**: one of the `FRAMES_IN_FLIGHT` frames the CPU may record
//!   while the GPU still draws the others. A device keeps per-slot data
//!   (command buffers, instance buffers) and gets the slot with each call.
//! - **attachment**: where a frame draws: a window image, the offscreen
//!   image, or the texture of a render target.
//! - **binding**: what a draw binds for one of its two texture slots
//!   (0: the mask page, 1: the color page). Bindings are compared to skip
//!   binds that change nothing.

use super::{Atlas, BuilderOptions, PageFormat, PageUpload, PipelineKind, Step, TargetFill};
use crate::scene3d::Scene3d;
use rf_trace::Site;

/// Where a pass of a frame draws.
pub enum PassTarget<'a, D: Device> {
    /// The frame's attachment.
    Frame(&'a D::Attachment),
    /// A pool texture of effect layers.
    Pool(&'a mut D::Texture),
}

/// What a copy into a [`Device::ReadBuffer`] reads.
pub enum CopySource<'a, D: Device> {
    /// The frame's attachment, after the frame's passes (the offscreen
    /// picture).
    Frame(&'a D::Attachment),
    /// The first mip level of a render target.
    Target(&'a D::TargetTexture),
    /// A pool texture of effect layers, after the frame's passes (the
    /// numbers of the frame's glass, `glass.rs`).
    Layer(&'a D::Texture),
}

/// What [`GpuRenderer::present_frame`](super::GpuRenderer::present_frame)
/// does right before the frame goes to the window system.
///
/// Why: on Wayland the window must say how the compositor shows a buffer
/// (`wp_viewport`) and which configure the frame answers
/// (`xdg_surface.ack_configure`) before the commit, and the commit happens
/// inside the present call. With `wait`, the GPU has finished the frame
/// when `before` runs: the compositor (which holds a commit until its
/// buffer is drawn) then applies the ack and the new buffer together, and
/// never shows the old frame in a window of the new size.
#[derive(Default)]
pub struct PresentHook<'a> {
    /// Wait until the GPU has drawn the frame before `before` and the present.
    pub wait: bool,
    /// Called with the size of the window image (device pixels) right
    /// before the present. Not called when no image came in time: then
    /// nothing is presented.
    pub before: Option<&'a mut dyn FnMut(u32, u32)>,
}

impl PresentHook<'_> {
    /// Call `before` with the size of the window image.
    pub fn run_before(&mut self, width: u32, height: u32) {
        if let Some(before) = self.before.as_mut() {
            before(width, height);
        }
    }
}

/// The calls of one GPU API that the shared frame code needs. See the
/// module text.
///
/// # Safety
///
/// The renderer that holds a device is `Send`. An implementation promises
/// that the device and the objects of its associated types belong to it
/// and are not tied to the thread that made them (the GPU APIs here allow
/// that when the objects are used from one thread at a time).
pub unsafe trait Device: Sized {
    type Error: std::fmt::Debug + std::fmt::Display;
    /// What [`GpuRenderer::new`](super::GpuRenderer::new) takes.
    type Options;
    /// The texture of an atlas page or a pool texture of effect layers.
    type Texture;
    /// The texture of a render target: all mip levels, the first one is
    /// drawn into; the UI reads it with linear filtering.
    type TargetTexture;
    /// What a draw binds for one of its two texture slots.
    type Binding: Copy + PartialEq;
    /// A pipeline of the UI shader (`Default`: none yet).
    type Pipeline: Copy + Default;
    /// The pixel format of an attachment.
    type Format: Copy + PartialEq;
    /// Where a frame draws.
    type Attachment;
    /// A buffer the CPU can read, that the GPU copies pixels into.
    type ReadBuffer;
    /// A window the device presents to (a swapchain, a layer, a canvas).
    type Window;
    /// What a custom renderer of a render target gets: the native handles.
    type TargetPass;
    /// Held while the renderer works for a call of the app ([`Device::scope`]).
    type Scope;

    /// The CPU can wait for a frame (the web cannot): reads of target
    /// pixels finish when a slot is used again, and frames can be drawn
    /// offscreen and read back at once.
    const WAITS: bool = true;
    /// An object that is freed while a frame in flight uses it lives until
    /// that frame is done (Metal, WebGPU). Else the shared code waits for
    /// the GPU before it frees one.
    const KEEPS_ALIVE: bool = false;
    /// What [`plan_uploads`](super::plan_uploads) needs: rows of atlas
    /// texels at multiples of `.0` bytes, regions at multiples of `.1`.
    const UPLOAD_ALIGN: (usize, usize) = (1, 1);
    /// Rows in a read buffer start at multiples of this many bytes.
    const READ_ROW_ALIGN: usize = 1;
    /// The device can draw a part of the frame's attachment and keep the
    /// rest of the picture: [`Device::retained`] and [`Device::begin_part`]
    /// do their work, and `begin_pass` with no clear color keeps what the
    /// frame's attachment holds. Without it every frame is drawn in full.
    const KEEPS_PICTURES: bool = false;
    /// `copy_to_buffer` can read the image of a window after its frame
    /// (for tests of the window path: `GpuRenderer::present_and_read`).
    const READS_WINDOWS: bool = false;

    // ---- the device --------------------------------------------------------------

    /// Make a device. Needs no window.
    fn new(options: &Self::Options) -> Result<Self, Self::Error>;
    /// Another device on the same GPU, for another window.
    fn share(&self, options: &Self::Options) -> Result<Self, Self::Error>;
    /// The builder options in `options`.
    fn builder_options(options: &Self::Options) -> BuilderOptions;
    /// An error with a message (too many pages, no such target).
    fn error(message: String) -> Self::Error;
    /// The name of the GPU.
    fn name(&self) -> &str;
    /// The bytes of memory the GPU has for this app, when the API says it
    /// (the working set Metal recommends, the memory of the video card,
    /// the budget of the adapter). The picture budget comes from it
    /// (`picture_budget_for`).
    fn memory(&self) -> Option<u64> {
        None
    }
    /// LCD text can be drawn (dual-source blending) and was not turned off.
    fn lcd(&self) -> bool;
    /// The API's validation or debug layer is on.
    fn validation(&self) -> bool {
        false
    }
    /// The format of pool textures, render targets and the offscreen image.
    fn texture_format(&self) -> Self::Format;
    fn attachment_format(attachment: &Self::Attachment) -> Self::Format;
    fn attachment_size(attachment: &Self::Attachment) -> (u32, u32);
    /// Log the GPU memory (when `rf_util::mem` watches it).
    fn report_memory(&self) {}
    /// What the API needs around the work of one call of the app (Metal:
    /// an autorelease pool). Dropped at the end of the call.
    fn scope(&self) -> Self::Scope;

    // ---- frames ------------------------------------------------------------------

    /// Wait until the GPU finished the last frame of `slot`.
    fn wait_slot(&mut self, slot: usize) -> Result<(), Self::Error>;
    /// The GPU finished the last frame of `slot` (it does not wait).
    fn slot_done(&self, slot: usize) -> bool;
    /// Wait until the GPU finished every frame.
    fn wait_idle(&mut self);
    /// Start recording the frame of `slot`.
    fn begin_commands(&mut self, slot: usize) -> Result<(), Self::Error>;
    /// The frame of `slot` failed while it was recorded: end what was begun
    /// so the next frame can start.
    fn abandon(&mut self, _slot: usize) {}
    /// Give the frame of `slot` to the GPU (an offscreen or target frame).
    fn submit(&mut self, slot: usize) -> Result<(), Self::Error>;

    // ---- windows -----------------------------------------------------------------

    /// Get the window's next image as the attachment of the frame of
    /// `slot`; `size` is the window size in device pixels, `scale` the
    /// device pixels per logical pixel and `clear` the frame's clear color
    /// (straight alpha 0xAARRGGBB: opaque or not). `None`: no image came
    /// in time and the frame is left out.
    fn acquire(&mut self, window: &mut Self::Window, slot: usize, size: (u32, u32), scale: f32, clear: u32) -> Result<Option<Self::Attachment>, Self::Error>;
    /// Give the frame of `slot` to the GPU and show it in the window, with
    /// the hook at its place (see [`PresentHook`]).
    fn present(&mut self, slot: usize, window: &mut Self::Window, attachment: &Self::Attachment, hook: &mut PresentHook) -> Result<(), Self::Error>;
    /// The offscreen image of this size (made again when the size changes)
    /// as an attachment that can be copied into a read buffer after the frame.
    fn offscreen(&mut self, width: u32, height: u32) -> Result<Self::Attachment, Self::Error>;
    /// The image behind `attachment`, when it still holds the picture that
    /// was last drawn into it: `(surface, image)`. `surface` is a number
    /// that changes when the images are made again (a new swapchain, an
    /// offscreen image of another size) and that no other surface of the
    /// device has; `image` names one image of the surface (a swapchain has
    /// several, and each holds the picture of another frame). `None` (the
    /// default): the picture may be gone, and the frame draws everything.
    fn retained(&self, _attachment: &Self::Attachment) -> Option<(u64, u32)> {
        None
    }
    /// The pixels of the window that differ from the frame shown before
    /// (x0, y0, x1, y1 each; none: the same picture), told before `present`
    /// for a frame that did not change everything. A device may pass them
    /// on to the window system, which then composes less.
    fn present_damage(&mut self, _window: &mut Self::Window, _rects: &[[u32; 4]]) {}

    // ---- textures ----------------------------------------------------------------

    /// A `size x size` texture for an atlas page.
    fn create_page(&mut self, format: PageFormat, size: u32) -> Result<Self::Texture, Self::Error>;
    /// A pool texture of effect layers: drawn into, read by the UI
    /// shader, copied from and into.
    fn create_layer(&mut self, width: u32, height: u32) -> Result<Self::Texture, Self::Error>;
    /// Free a page or pool texture. The GPU is idle, or `KEEPS_ALIVE`.
    fn destroy_texture(&mut self, texture: Self::Texture);
    /// Record the copies of the changed atlas regions into the page
    /// textures (`pages` by page index). `total` is what `plan_uploads`
    /// returned. `reset`: the atlas was reset since the last upload, so
    /// texels that frames in flight read may be written now.
    fn upload(&mut self, slot: usize, atlas: &Atlas, uploads: &[PageUpload], pages: &mut [Self::Texture], total: usize, reset: bool) -> Result<(), Self::Error>;
    /// The texture of a render target.
    fn create_target(&mut self, width: u32, height: u32) -> Result<Self::TargetTexture, Self::Error>;
    /// Free it. The GPU is idle, or `KEEPS_ALIVE`.
    fn destroy_target(&mut self, texture: Self::TargetTexture);
    /// The target's first mip level as the attachment of a frame.
    fn target_attachment(&self, texture: &Self::TargetTexture, width: u32, height: u32) -> Self::Attachment;
    /// The frame that draws into `attachment` draws into this target (a
    /// target cannot show itself).
    fn draws_into(texture: &Self::TargetTexture, attachment: &Self::Attachment) -> bool;
    /// The binding of a page or pool texture in texture slot `index`.
    fn binding(texture: &Self::Texture, index: usize) -> Self::Binding;
    /// The binding of a render target (in the color slot).
    fn target_binding(texture: &Self::TargetTexture) -> Self::Binding;
    /// The binding of an empty texture in slot `index` (reads as zeros).
    fn empty_binding(&self, index: usize) -> Self::Binding;

    // ---- render targets ----------------------------------------------------------

    /// Before the frame's commands: get the 3D pipeline ready for the
    /// scenes this frame draws (scene, width, height).
    fn prepare_scenes(&mut self, scenes: &mut dyn Iterator<Item = (&Scene3d, u32, u32)>) -> Result<(), Self::Error>;
    /// Record the pass that fills a target with its scene or its custom
    /// renderer. The target's texture is read by the UI shader before and
    /// after. `ready`: it has content (else nothing it holds is needed).
    fn fill_target(&mut self, slot: usize, texture: &Self::TargetTexture, width: u32, height: u32, ready: bool, fill: &mut TargetFill<Self::TargetPass>) -> Result<(), Self::Error>;
    /// Record the commands that make the smaller mip levels of a target
    /// from its first one.
    fn make_mipmaps(&mut self, slot: usize, texture: &Self::TargetTexture, width: u32, height: u32) -> Result<(), Self::Error>;

    // ---- reading pixels back -------------------------------------------------------

    fn create_read_buffer(&mut self, bytes: usize) -> Result<Self::ReadBuffer, Self::Error>;
    fn read_buffer_size(buffer: &Self::ReadBuffer) -> usize;
    fn destroy_read_buffer(&mut self, buffer: Self::ReadBuffer);
    /// Record a copy of the texels `rect` (x, y, width, height) into
    /// `buffer`, rows `pitch` bytes apart (B G R A bytes).
    fn copy_to_buffer(&mut self, slot: usize, from: CopySource<Self>, rect: [u32; 4], buffer: &mut Self::ReadBuffer, pitch: usize);
    /// The first `len` bytes of a buffer whose copy is done.
    fn read_buffer<'a>(&'a mut self, buffer: &'a mut Self::ReadBuffer, len: usize) -> &'a [u8];

    // ---- passes --------------------------------------------------------------------

    /// The pipeline that draws batches of `kind` into an attachment of `format`.
    fn pipeline(&mut self, format: Self::Format, kind: PipelineKind) -> Result<Self::Pipeline, Self::Error>;
    /// Put the frame's instances and clips where the passes read them.
    /// `steps` are the frame's steps (a device can need the size of each pass).
    fn write_frame(&mut self, slot: usize, instances: &[u8], clips: &[u8], steps: &[Step]) -> Result<(), Self::Error>;
    /// [`Device::write_frame`] for a slot whose buffers were last written
    /// by a frame that differs from this one only in the byte ranges
    /// `changed` (of `instances`, then of `clips`; `start..end`). A device
    /// that kept the slot's buffers writes only those bytes; when it made
    /// a buffer again, it writes all of it. Returns the bytes written.
    /// The default writes everything.
    fn write_frame_part(&mut self, slot: usize, instances: &[u8], clips: &[u8], _changed: [(usize, usize); 2], steps: &[Step]) -> Result<usize, Self::Error> {
        self.write_frame(slot, instances, clips, steps)?;
        Ok(instances.len() + clips.len())
    }
    /// Begin a render pass: cleared to `clear` (premultiplied r g b a), or
    /// keeping what is there for `None`. `step` is the index of the pass's
    /// step in the frame's steps, `size` the target's size.
    /// False: there is nothing to draw into (a hidden window); the pass is
    /// left out and `end_pass` is not called.
    fn begin_pass(&mut self, slot: usize, step: usize, to: PassTarget<Self>, clear: Option<[f32; 4]>, size: [u32; 2]) -> Result<bool, Self::Error>;
    /// Inside a pass on the frame's attachment that keeps what is there:
    /// from now on draw only inside `rect` (x0, y0, x1, y1), and first set
    /// its pixels to `clear` (premultiplied r g b a). Only called on a
    /// device with [`Device::KEEPS_PICTURES`].
    fn begin_part(&mut self, _slot: usize, _rect: [u32; 4], _clear: [f32; 4]) {}
    fn set_pipeline(&mut self, slot: usize, pipeline: Self::Pipeline);
    /// Bind `binding` to texture slot `index` (0: mask, 1: color).
    fn bind(&mut self, slot: usize, index: usize, binding: Self::Binding);
    /// Draw `count` instances (4 vertices each, a triangle strip) from
    /// instance `first`.
    fn draw(&mut self, slot: usize, first: u32, count: u32);
    fn end_pass(&mut self, slot: usize);
    /// `Step::Copy`: the texels `rect` (x0 y0 x1 y1) of one pool texture
    /// into another at `at`.
    fn copy(&mut self, slot: usize, from: &Self::Texture, to: &mut Self::Texture, rect: [u32; 4], at: [u32; 2]);

    // ---- the profiler's GPU zones (nothing by default) ------------------------------

    /// Start a GPU zone in the frame of `slot`.
    fn zone_begin(&mut self, _slot: usize, _site: &'static Site) {}
    /// Start a zone of a tool's work (the overlay): its GPU time goes to
    /// the lane "GPU tools".
    fn zone_begin_tool(&mut self, _slot: usize, _site: &'static Site) {}
    fn zone_end(&mut self, _slot: usize) {}
    /// Read the GPU times of finished frames (it never waits).
    fn collect_timing(&mut self) {}
    /// `None`: no GPU times. `Some(true)`: on the CPU clock by a comparison
    /// of the clocks; `Some(false)`: placed by the submit times.
    fn gpu_timing(&self) -> Option<bool> {
        None
    }
    /// All GPU work of this device is a tool's (see `zone_begin_tool`).
    fn set_tool_timing(&mut self, _on: bool) {}
}
