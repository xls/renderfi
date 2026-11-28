//! The renderer: draws the frames made by `rf_render::gpu::Builder` with
//! Direct3D 12. See the crate text for the overview.

use crate::device::{DescriptorHeap, Error, Gpu, HostBuffer, blend_state, check, created, full_area, rasterizer_state, root_constants};
use crate::shaders::{self, Shader};
use crate::sys::*;
use crate::{layers, targets, timing};
use rf_render::gpu::{
    BuildStats, Builder, BuilderOptions, Clip, FRAMES_IN_FLIGHT, FrameRing, FrameStats, Instance, MAX_LAYER_TEXTURES, MAX_PAGE_TEXTURES, MAX_TARGETS, PageFormat,
    PageRef, PageUpload, PipelineKind, Step, as_bytes, clear_color, draws, pipelines_needed, plan_uploads, read_back,
};
use rf_render::{DisplayList, Surface};
use rf_text::FontCollection;
use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::Instant;

/// Format of the offscreen target, of render targets and of windows: the
/// bytes are B G R A like `Surface` pixels. A UNORM format: the shader
/// output is already sRGB-encoded and must be stored and blended as it is.
pub(crate) const TARGET_FORMAT: i32 = DXGI_FORMAT_B8G8R8A8_UNORM;

// The root signature of the UI pipelines: what the shaders read, by index.
// It is the descriptor layout of rf-vulkan in Direct3D's words.
/// b0: the root constants (the viewport size).
pub(crate) const ROOT_CONSTANTS: u32 = 0;
/// t0: the clip table, a buffer bound by its address.
pub(crate) const ROOT_CLIPS: u32 = 1;
/// t1: the mask page (R8).
pub(crate) const ROOT_MASK: u32 = 2;
/// t2: the color page or a render target (BGRA8).
pub(crate) const ROOT_COLOR: u32 = 3;

#[derive(Clone, Copy, Debug, Default)]
pub struct D3d12Options {
    /// Turn the debug layer on or off. `None`: on when the environment
    /// variable `RF_D3D12_DEBUG` is `1`.
    pub debug: Option<bool>,
    /// Atlas page size and budget.
    pub builder: BuilderOptions,
    /// LCD text (a blend per color channel). `None`: on. Direct3D 12 always
    /// has dual-source blending. `Some(false)`: LCD text is drawn gray.
    pub lcd_text: Option<bool>,
}

/// The texture of one atlas page.
struct PageTexture {
    texture: Com<ID3D12Resource>,
    format: PageFormat,
    /// Its slot in the heap of texture views.
    view: u32,
}

/// What one frame in flight owns. Reused when the GPU finished that frame.
struct FrameSlot {
    /// The memory of the frame's commands.
    allocator: Com<ID3D12CommandAllocator>,
    /// The fence value that says the GPU finished the frame.
    done: u64,
    instances: HostBuffer,
    clips: HostBuffer,
    /// Atlas texels on their way to the textures.
    staging: HostBuffer,
}

struct Offscreen {
    texture: Com<ID3D12Resource>,
    /// Its slot in the heap of render target views.
    view: u32,
    width: u32,
    height: u32,
    readback: HostBuffer,
}

/// Where a frame is drawn.
pub(crate) struct Attachment {
    pub texture: *const ID3D12Resource,
    pub view: D3D12_CPU_DESCRIPTOR_HANDLE,
    pub format: i32,
    pub width: u32,
    pub height: u32,
    /// The state the texture is in before and after the frame.
    pub state: u32,
}

pub struct D3d12Renderer {
    pub(crate) gpu: Arc<Gpu>,
    pub(crate) builder: Builder,
    /// One command list records every frame, each time into the memory of
    /// the frame's slot.
    pub(crate) cmd: Com<ID3D12GraphicsCommandList>,
    pub(crate) root_signature: Com<ID3D12RootSignature>,
    /// One pipeline per target format and kind of batch.
    pipelines: Vec<(i32, PipelineKind, Com<ID3D12PipelineState>)>,
    /// Bytecode by `PipelineKind`, compiled when first needed; then the
    /// vertex shader.
    pixel_shaders: [Option<Vec<u8>>; PipelineKind::COUNT],
    vertex_shader: Vec<u8>,
    /// Views of the textures shaders read: atlas pages and render targets.
    pub(crate) texture_views: DescriptorHeap,
    /// Views of the textures we draw into: the offscreen image and render targets.
    pub(crate) target_views: DescriptorHeap,
    /// Bound for batches that use no page of a format: R8 then BGRA8. Views
    /// of no texture, which read as zeros.
    pub(crate) empty_views: [u32; 2],
    slots: Vec<FrameSlot>,
    /// Picks the slot of each new frame.
    ring: FrameRing,
    /// Scratch list: where the changed atlas regions go in the staging buffer.
    uploads: Vec<PageUpload>,
    /// By atlas page index.
    pages: Vec<PageTexture>,
    offscreen: Option<Offscreen>,
    pub(crate) targets: targets::Targets,
    /// The pool textures of effect layers.
    pub(crate) layers: layers::Layers,
    /// GPU timestamps for the profiler (off unless tracing is on).
    pub(crate) timing: timing::Timing,
    lcd: bool,
    pub(crate) stats: FrameStats,
}

// SAFETY: the renderer owns its Direct3D objects and they are not tied to a
// thread. All use goes through `&mut self`.
unsafe impl Send for D3d12Renderer {}

impl D3d12Renderer {
    /// Load Direct3D 12 and make a device. Needs no window.
    pub fn new(options: &D3d12Options) -> Result<D3d12Renderer, Error> {
        let debug = options.debug.unwrap_or_else(|| std::env::var("RF_D3D12_DEBUG").is_ok_and(|v| v == "1"));
        Self::with_gpu(Arc::new(Gpu::new(debug)?), options)
    }

    /// Another renderer on the same device, for another window: it has its
    /// own glyph atlas, frames and render targets, and shares the device
    /// and its queue. Use it from the same thread.
    pub fn share_device(&self, options: &D3d12Options) -> Result<D3d12Renderer, Error> {
        Self::with_gpu(self.gpu.clone(), options)
    }

    fn with_gpu(gpu: Arc<Gpu>, options: &D3d12Options) -> Result<D3d12Renderer, Error> {
        let device = &gpu.device;

        let mut slots = Vec::new();
        for _ in 0..FRAMES_IN_FLIGHT {
            let mut ptr = null_mut();
            let hr = unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, &ID3D12CommandAllocator::IID, &mut ptr) };
            let allocator = unsafe { created("ID3D12Device::CreateCommandAllocator", hr, ptr) }?;
            slots.push(FrameSlot { allocator, done: 0, instances: HostBuffer::EMPTY, clips: HostBuffer::EMPTY, staging: HostBuffer::EMPTY });
        }
        let mut ptr = null_mut();
        let hr = unsafe {
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, slots[0].allocator.as_ptr(), null(), &ID3D12GraphicsCommandList::IID, &mut ptr)
        };
        let cmd: Com<ID3D12GraphicsCommandList> = unsafe { created("ID3D12Device::CreateCommandList", hr, ptr) }?;
        // a new list is open; every frame starts with a closed one
        check("ID3D12GraphicsCommandList::Close", unsafe { cmd.Close() })?;

        // pages, the two empty views, render targets (with a view of each
        // mip level), the pool textures of effect layers
        let per_target = 1 + targets::MOST_MIP_VIEWS;
        let most_views = MAX_PAGE_TEXTURES + 2 + MAX_TARGETS * per_target + MAX_LAYER_TEXTURES;
        let mut texture_views = gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, most_views, true)?;
        // the offscreen image, render targets (with a view of each mip level), pool textures
        let target_views = gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1 + MAX_TARGETS * per_target + MAX_LAYER_TEXTURES, false)?;
        let mut empty_views = [0; 2];
        for (view, format) in empty_views.iter_mut().zip([DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM]) {
            *view = texture_views.allocate()?;
            gpu.write_srv(&texture_views, *view, None, format);
        }
        let timing = timing::Timing::new(&gpu, FRAMES_IN_FLIGHT);
        Ok(D3d12Renderer {
            root_signature: ui_root_signature(&gpu)?,
            vertex_shader: shaders::UI_VERTEX.bytecode(gpu.debug)?,
            gpu,
            builder: Builder::new(options.builder),
            cmd,
            pipelines: Vec::new(),
            pixel_shaders: [const { None }; PipelineKind::COUNT],
            texture_views,
            target_views,
            empty_views,
            slots,
            ring: FrameRing::default(),
            uploads: Vec::new(),
            pages: Vec::new(),
            offscreen: None,
            targets: targets::Targets::default(),
            layers: layers::Layers::default(),
            timing,
            lcd: options.lcd_text.unwrap_or(true),
            stats: FrameStats::default(),
        })
    }

    /// Name of the GPU in use.
    pub fn device_name(&self) -> &str {
        &self.gpu.device_name
    }

    /// True when LCD text is drawn as such (on opaque targets). Otherwise
    /// it is drawn with gray smoothing.
    pub fn lcd_text(&self) -> bool {
        self.lcd
    }

    /// True when the debug layer is on and prints messages.
    pub fn validation_enabled(&self) -> bool {
        self.gpu.debug
    }

    /// Errors the debug layer reported so far (0 when it is off). Tests
    /// check that this stays 0.
    pub fn debug_errors(&self) -> u64 {
        self.gpu.print_debug_messages();
        self.gpu.debug_errors()
    }

    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// How GPU work is timed for the profiler (rf-trace) while tracing is
    /// on: `None` when the GPU has no timestamps, `Some(true)` when GPU
    /// times are mapped to the CPU clock with `GetClockCalibration`,
    /// `Some(false)` when each frame is placed at its submit time.
    pub fn gpu_timing(&self) -> Option<bool> {
        self.timing.calibrated()
    }

    /// Make all GPU work of this renderer a tool's: it draws a tool's own
    /// window (the profiler's). Its GPU time then goes to the lane "GPU
    /// tools" and never counts as the app's.
    pub fn set_tool_timing(&mut self, on: bool) {
        self.timing.set_tool(on);
    }

    /// Read the GPU timestamps of finished frames now (it never waits).
    /// Each new frame does this itself; call it when no frame follows.
    pub fn collect_gpu_timing(&mut self) {
        self.timing.collect(&self.gpu);
    }

    /// Drop sprites made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.builder.clear_fonts();
    }

    /// Render `list` offscreen into a new `width x height` surface (device
    /// pixels). `scale` = device pixels per logical pixel; `clear` is straight
    /// alpha 0xAARRGGBB. Waits for the GPU, so use it for tests and images.
    pub fn render_to_surface(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<Surface, Error> {
        let mut surface = Surface::new(width, height); // also checks the size
        self.draw_offscreen(list, fonts, width, height, scale, clear, true)?;
        let t0 = Instant::now();
        let source = self.offscreen.as_ref().expect("made by draw_offscreen").readback.bytes();
        read_back(&mut surface, source, readback_pitch(width));
        self.stats.readback_micros = t0.elapsed().as_micros();
        Ok(surface)
    }

    /// Render `list` into the offscreen image and wait until the GPU is done.
    /// With `read_back` the pixels are also copied to a CPU-visible buffer.
    /// Without it this is what a window frame costs: use it to measure.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_offscreen(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
        read_back: bool,
    ) -> Result<(), Error> {
        let slot = self.begin_frame()?;
        let gpu = self.gpu.clone();
        if self.offscreen.as_ref().is_none_or(|o| (o.width, o.height) != (width, height)) {
            gpu.wait_idle(); // no frame may still use the old image
            let state = D3D12_RESOURCE_STATE_COPY_SOURCE;
            let texture = gpu.create_texture(width, height, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 1, state, None)?;
            let view = match &self.offscreen {
                Some(old) => old.view,
                None => self.target_views.allocate()?,
            };
            gpu.write_rtv(&self.target_views, view, &texture);
            self.offscreen = Some(Offscreen { texture, view, width, height, readback: HostBuffer::EMPTY });
        }
        let offscreen = self.offscreen.as_mut().expect("made above");
        let pitch = readback_pitch(width);
        if read_back {
            gpu.grow_host_buffer(&mut offscreen.readback, pitch * height as usize, true)?;
        }
        let (texture, readback) = (offscreen.texture.as_ptr(), offscreen.readback.raw());
        let target = Attachment {
            texture,
            view: self.target_views.cpu(offscreen.view),
            format: TARGET_FORMAT,
            width,
            height,
            state: D3D12_RESOURCE_STATE_COPY_SOURCE,
        };
        self.record(slot, &target, list, fonts, scale, clear)?;
        if read_back {
            // the buffer gets the rows `pitch` bytes apart
            let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: TARGET_FORMAT, Width: width, Height: height, Depth: 1, RowPitch: pitch as u32 };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: readback,
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint },
            };
            unsafe { self.cmd.CopyTextureRegion(&to, 0, 0, 0, &whole_texture(texture), null()) };
        }
        let t0 = Instant::now();
        self.submit(slot)?;
        self.wait(slot)?;
        self.stats.gpu_micros = t0.elapsed().as_micros();
        Ok(())
    }

    // ---- frame steps, shared by offscreen and window rendering ------------------

    /// Wait until the GPU finished the frame that used `slot`.
    pub(crate) fn wait(&self, slot: usize) -> Result<(), Error> {
        rf_trace::zone!("d3d12.wait_gpu");
        self.gpu.wait_for(self.slots[slot].done)
    }

    /// Pick the slot for a new frame. Its buffers are free to reuse after this.
    pub(crate) fn begin_frame(&mut self) -> Result<usize, Error> {
        let slot = self.ring.advance();
        self.wait(slot)?;
        self.timing.collect(&self.gpu);
        Ok(slot)
    }

    /// Build the frame and record all of it into the command list: uploads,
    /// then the draw calls into `target`. The list is left open so the
    /// caller can add its own commands before `submit`.
    pub(crate) fn record(&mut self, slot: usize, target: &Attachment, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        rf_trace::zone!("d3d12.record");
        // LCD text needs a blend per channel and an opaque target
        self.builder.set_lcd(self.lcd && clear >> 24 == 0xFF);
        self.builder.set_clear(clear);
        self.builder.build(list, fonts, target.width, target.height, scale);
        let build = self.builder.stats();
        // The plain pipeline, and the ones for batches with a transform,
        // with LCD text or of effect instances. Those are only made when a
        // frame first needs them. `[0]`: for the frame's target, `[1]`: for
        // the pool textures of effect layers.
        let needed = pipelines_needed(&self.builder.frame());
        let mut pipelines = [[null(); PipelineKind::COUNT]; 2];
        for kind in PipelineKind::ALL {
            if needed[0][kind as usize] {
                pipelines[0][kind as usize] = self.pipeline(target.format, kind)?;
            }
            if needed[1][kind as usize] {
                pipelines[1][kind as usize] = self.pipeline(TARGET_FORMAT, kind)?;
            }
        }
        if self.builder.frame().steps.len() > 1 || !self.layers.textures.is_empty() {
            self.prepare_layers()?;
        }
        let t0 = Instant::now();
        let shows_targets = !self.builder.targets().is_empty();
        if shows_targets {
            self.prepare_targets()?;
        }
        // The GPU finished the slot's last frame, so its command memory can
        // be used again.
        unsafe {
            check("ID3D12CommandAllocator::Reset", self.slots[slot].allocator.Reset())?;
            check("ID3D12GraphicsCommandList::Reset", self.cmd.Reset(self.slots[slot].allocator.as_ptr(), null()))?;
        }
        // From here an error must close the list, or the next frame cannot open it.
        let recorded = self.record_commands(slot, target, clear, &pipelines);
        match recorded {
            Ok((atlas_bytes, target_fills)) => {
                self.stats = FrameStats::recorded(build, &self.builder.frame(), atlas_bytes, target_fills, t0);
                if rf_util::mem::watched() {
                    self.gpu.report_memory();
                }
                Ok(())
            }
            Err(e) => {
                unsafe { self.cmd.Close() };
                Err(e)
            }
        }
    }

    /// The commands of a frame. Returns the atlas bytes uploaded and the
    /// number of render targets filled.
    fn record_commands(&mut self, slot: usize, target: &Attachment, clear: u32, pipelines: &[[*const ID3D12PipelineState; PipelineKind::COUNT]; 2]) -> Result<(usize, usize), Error> {
        let gpu = self.gpu.clone();
        let cmd = self.cmd.clone();
        self.timing.begin_frame(&gpu, slot, &cmd, rf_trace::site!("gpu.frame"));
        self.timing.begin(slot, &cmd, rf_trace::site!("gpu.upload"));
        let atlas_bytes = self.upload_atlas(slot)?;
        self.timing.end(slot, &cmd);
        let target_fills = if self.builder.targets().is_empty() { 0 } else { self.fill_targets(slot, target.texture)? };

        // The frame borrows the builder; it was built by `record`, so this is only a view.
        let frame = self.builder.frame();
        let s = &mut self.slots[slot];
        let (instances, clips) = (as_bytes(frame.instances), as_bytes(frame.clips));
        gpu.grow_host_buffer(&mut s.instances, instances.len().max(1), false)?;
        gpu.grow_host_buffer(&mut s.clips, clips.len(), false)?;
        s.instances.write(0, instances);
        s.clips.write(0, clips);

        // One instance is one "vertex": the buffer is stepped per instance.
        let vertices =
            D3D12_VERTEX_BUFFER_VIEW { BufferLocation: s.instances.address, SizeInBytes: instances.len() as u32, StrideInBytes: size_of::<Instance>() as u32 };
        let views = &self.texture_views;
        let view_of = |page: PageRef, empty: usize| match page {
            PageRef::None => views.gpu(self.empty_views[empty]),
            PageRef::Layer(index) => self.layers.textures.get(index).map_or(views.gpu(self.empty_views[empty]), |t| views.gpu(t.shader_view)),
            PageRef::Target(index) => self.targets.frame_views[index],
            PageRef::Page(index) => views.gpu(self.pages[index].view),
        };
        unsafe {
            // a render target's own renderer may have set other heaps
            cmd.SetDescriptorHeaps(1, &views.raw());
            cmd.SetGraphicsRootSignature(self.root_signature.as_ptr());
            cmd.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            cmd.IASetVertexBuffers(0, 1, &vertices);
            cmd.SetGraphicsRootShaderResourceView(ROOT_CLIPS, s.clips.address);
        }
        // The steps of the frame, in order. Without effect layers there is
        // one: all batches into the target.
        let effects = frame.steps.len() > 1;
        if effects {
            self.timing.begin(slot, &cmd, rf_trace::site!("gpu.layers"));
        }
        for step in frame.steps {
            let (to, first, count, clear_to, size) = match *step {
                Step::Copy { from, to, rect, at } => {
                    layers::copy(&gpu, &cmd, &self.layers.textures, from, to, rect, at);
                    continue;
                }
                Step::Draw { target, first, count, clear, size } => (target, first, count, clear, size),
            };
            // where the step draws: the texture, its view, the state it is in before and after, its pipelines
            let (texture, view, state, pipelines) = match to {
                None => {
                    if effects {
                        self.timing.end(slot, &cmd);
                    }
                    self.timing.begin(slot, &cmd, rf_trace::site!("gpu.ui_pass"));
                    (target.texture, target.view, target.state, &pipelines[0])
                }
                Some(pool_slot) => {
                    let Some(pool) = self.layers.textures.get(pool_slot as usize) else { continue };
                    (pool.texture.as_ptr(), self.target_views.cpu(pool.target_view), D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, &pipelines[1])
                }
            };
            let (viewport, area) = full_area(size[0], size[1]);
            let size = [size[0] as f32, size[1] as f32];
            unsafe {
                gpu.transition(&cmd, texture, state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                cmd.OMSetRenderTargets(1, &view, 0, null());
                if let Some(color) = clear_color(clear_to, clear) {
                    cmd.ClearRenderTargetView(view, &color, 0, null());
                }
                cmd.RSSetViewports(1, &viewport);
                cmd.RSSetScissorRects(1, &area);
                cmd.SetGraphicsRoot32BitConstants(ROOT_CONSTANTS, 2, size.as_ptr() as *const c_void, 0);
                // what is bound now: the mask and the color texture. A
                // texture cannot be bound while it is drawn into, so each
                // step binds its textures anew.
                let mut bound = [D3D12_GPU_DESCRIPTOR_HANDLE { ptr: u64::MAX }; 2];
                for draw in draws(&frame.batches[first as usize..(first + count) as usize]) {
                    if draw.bind_pipeline {
                        cmd.SetPipelineState(pipelines[draw.pipeline as usize]);
                    }
                    for (i, (page, root)) in [(draw.mask, ROOT_MASK), (draw.color, ROOT_COLOR)].into_iter().enumerate() {
                        let view = view_of(page, i);
                        if bound[i] != view {
                            cmd.SetGraphicsRootDescriptorTable(root, view);
                            bound[i] = view;
                        }
                    }
                    cmd.DrawInstanced(4, draw.count, 0, draw.first);
                }
                gpu.transition(&cmd, texture, D3D12_RESOURCE_STATE_RENDER_TARGET, state);
            }
        }
        self.timing.end(slot, &cmd);
        Ok((atlas_bytes, target_fills))
    }

    /// Close the command list and give it to the GPU.
    pub(crate) fn submit(&mut self, slot: usize) -> Result<(), Error> {
        let t0 = Instant::now();
        rf_trace::zone!("d3d12.submit");
        self.timing.end_frame(slot, &self.cmd);
        unsafe {
            check("ID3D12GraphicsCommandList::Close", self.cmd.Close())?;
            self.gpu.queue.ExecuteCommandLists(1, &self.cmd.as_ptr());
        }
        self.slots[slot].done = self.gpu.signal()?;
        self.timing.submitted(slot, self.slots[slot].done);
        if self.gpu.debug {
            self.gpu.print_debug_messages();
        }
        self.stats.submit_micros = t0.elapsed().as_micros();
        Ok(())
    }

    /// Copy the changed atlas regions into the page textures.
    /// Returns the number of texel bytes uploaded.
    fn upload_atlas(&mut self, slot: usize) -> Result<usize, Error> {
        let gpu = self.gpu.clone();
        // Direct3D wants rows 256 bytes apart and regions at multiples of 512
        let total = plan_uploads(self.builder.atlas(), D3D12_TEXTURE_DATA_PITCH_ALIGNMENT, D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, &mut self.uploads);
        if total == 0 {
            return Ok(0);
        }
        // make the textures first: this can need the GPU to be idle
        for i in 0..self.uploads.len() {
            let index = self.uploads[i].page;
            let page = &self.builder.atlas().pages()[index];
            let (format, size) = (page.format(), page.size());
            if self.pages.get(index).is_some_and(|t| t.format == format) {
                continue;
            }
            if index >= self.pages.len() && self.pages.len() as u32 >= MAX_PAGE_TEXTURES {
                return Err(Error::Unsupported(format!("more than {MAX_PAGE_TEXTURES} atlas pages")));
            }
            // a page that changed its format after an atlas reset keeps its view slot
            let view = match self.pages.get(index) {
                Some(old) => old.view,
                None => self.texture_views.allocate()?,
            };
            let texture = gpu.create_texture(size, size, page_format(format), 0, 1, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, None)?;
            gpu.write_srv(&self.texture_views, view, Some(&texture), page_format(format));
            let new = PageTexture { texture, format, view };
            match self.pages.get_mut(index) {
                Some(old) => {
                    gpu.wait_idle(); // no frame may still use the old texture
                    *old = new;
                }
                None => self.pages.push(new),
            }
        }

        let s = &mut self.slots[slot];
        gpu.grow_host_buffer(&mut s.staging, total, false)?;
        let mut bytes = 0;
        for upload in &self.uploads {
            let page = &self.builder.atlas().pages()[upload.page];
            let texture = &self.pages[upload.page];
            upload.write(page, s.staging.bytes_mut());
            bytes += (upload.width() * upload.height()) as usize * page.format().bytes_per_pixel();
            let footprint = D3D12_SUBRESOURCE_FOOTPRINT {
                Format: page_format(texture.format),
                Width: upload.width(),
                Height: upload.height(),
                Depth: 1,
                RowPitch: upload.row_pitch as u32,
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: s.staging.raw(),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: upload.offset as u64, Footprint: footprint },
            };
            let texture = texture.texture.as_ptr();
            gpu.transition(&self.cmd, texture, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
            unsafe { self.cmd.CopyTextureRegion(&whole_texture(texture), upload.rect[0], upload.rect[1], 0, &from, null()) };
            gpu.transition(&self.cmd, texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        }
        self.builder.uploads_done();
        Ok(bytes)
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    pub(crate) fn pipeline(&mut self, format: i32, kind: PipelineKind) -> Result<*const ID3D12PipelineState, Error> {
        if let Some((_, _, p)) = self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            return Ok(p.as_ptr());
        }
        let source: &Shader = match kind {
            PipelineKind::Plain => &shaders::UI_PIXEL,
            PipelineKind::Transforms => &shaders::UI_PIXEL_TRANSFORMS,
            PipelineKind::Lcd => &shaders::UI_PIXEL_LCD,
            PipelineKind::Effects | PipelineKind::Replace => &shaders::UI_PIXEL_EFFECTS,
        };
        if self.pixel_shaders[kind as usize].is_none() {
            self.pixel_shaders[kind as usize] = Some(source.bytecode(self.gpu.debug)?);
        }
        let pixel_shader = self.pixel_shaders[kind as usize].as_ref().expect("made above");
        // The fields of `Instance`, see shaders/hlsl/ui.vs.hlsl.
        let element = |name: &'static std::ffi::CStr, index, format, offset: usize| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: name.as_ptr(),
            SemanticIndex: index,
            Format: format,
            InputSlot: 0,
            AlignedByteOffset: offset as u32,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
            InstanceDataStepRate: 1,
        };
        let elements = [
            element(c"RECT", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, offset_of!(Instance, rect)),
            element(c"SHAPE", 0, DXGI_FORMAT_R32G32_FLOAT, offset_of!(Instance, radius)), // radius, border_width
            element(c"COLOR", 0, DXGI_FORMAT_B8G8R8A8_UNORM, offset_of!(Instance, color0)),
            element(c"COLOR", 1, DXGI_FORMAT_B8G8R8A8_UNORM, offset_of!(Instance, color1)),
            element(c"BORDER", 0, DXGI_FORMAT_B8G8R8A8_UNORM, offset_of!(Instance, border_color)),
            element(c"CLIPKIND", 0, DXGI_FORMAT_R32G32_UINT, offset_of!(Instance, clip)), // clip, kind
            element(c"UV", 0, DXGI_FORMAT_R16G16_UINT, offset_of!(Instance, uv)),
        ];
        let mut blend = blend_state(kind == PipelineKind::Lcd);
        if kind == PipelineKind::Replace {
            // the instance writes the final pixel
            blend.RenderTarget[0].BlendEnable = 0;
        }
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: self.root_signature.as_ptr(),
            VS: bytecode(&self.vertex_shader),
            PS: bytecode(pixel_shader),
            BlendState: blend,
            SampleMask: u32::MAX,
            RasterizerState: rasterizer_state(false),
            InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: elements.as_ptr(), NumElements: elements.len() as u32 },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        desc.RTVFormats[0] = format;
        let pipeline = self.gpu.create_pipeline(&desc)?;
        let raw = pipeline.as_ptr();
        self.pipelines.push((format, kind, pipeline));
        Ok(raw)
    }
}

/// The root signature of the UI pipelines (see the `ROOT_*` constants).
fn ui_root_signature(gpu: &Gpu) -> Result<Com<ID3D12RootSignature>, Error> {
    let texture = |register| D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 1, BaseShaderRegister: register, ..Default::default() };
    let ranges = [texture(1), texture(2)];
    let table = |range: &D3D12_DESCRIPTOR_RANGE| D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        u: D3D12_ROOT_PARAMETER_u { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: range } },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
    };
    // in the order of the ROOT_* constants
    let parameters = [
        root_constants(2, D3D12_SHADER_VISIBILITY_VERTEX),
        // the vertex shader reads the clip table; the pixel shader too for transformed instances
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            u: D3D12_ROOT_PARAMETER_u { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        table(&ranges[0]),
        table(&ranges[1]),
    ];
    // s0: linear filtering for render targets, between their mipmaps too
    // (trilinear; the shader reads the first level alone unless the target
    // is shown smaller than it is). Sprites are read texel by texel
    // (`Load`), which needs no sampler.
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        ComparisonFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        MaxLOD: D3D12_FLOAT32_MAX,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
        ..Default::default()
    };
    gpu.create_root_signature(&D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: 1,
        pStaticSamplers: &sampler,
        Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
    })
}

/// Shader bytecode as a pipeline description wants it.
pub(crate) fn bytecode(code: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr() as *const c_void, BytecodeLength: code.len() }
}

/// The whole of a texture with one mip level, as the end of a copy.
pub(crate) fn whole_texture(texture: *const ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    // the subresource index 0 is the first field of the union
    D3D12_TEXTURE_COPY_LOCATION { pResource: texture, Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, PlacedFootprint: Default::default() }
}

fn page_format(format: PageFormat) -> i32 {
    match format {
        PageFormat::A8 => DXGI_FORMAT_R8_UNORM,
        PageFormat::Bgra8 => DXGI_FORMAT_B8G8R8A8_UNORM,
    }
}

/// Bytes from one row to the next in the read-back buffer of an image
/// `width` pixels wide.
fn readback_pitch(width: u32) -> usize {
    (width as usize * 4).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT)
}

const _: () = assert!(size_of::<Clip>() == 112, "the clip table layout in shaders/hlsl/ui.vs.hlsl");

impl Drop for D3d12Renderer {
    fn drop(&mut self) {
        // The GPU must be done with everything before the fields release it.
        self.gpu.wait_idle();
        if self.gpu.debug {
            self.gpu.print_debug_messages();
        }
    }
}

impl rf_render::gpu::Renderer for D3d12Renderer {
    type Error = Error;
    type Target = crate::SwapchainTarget;

    fn render_to_surface(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<Surface, Error> {
        D3d12Renderer::render_to_surface(self, list, fonts, width, height, scale, clear)
    }
    fn present(
        &mut self,
        target: &mut crate::SwapchainTarget,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<(), Error> {
        D3d12Renderer::present(self, target, list, fonts, width, height, scale, clear)
    }
    fn build_stats(&self) -> BuildStats {
        self.stats.build
    }
}
