//! The device: the Direct3D 12 calls of the shared frame code
//! (`rf_render::gpu::Device`). See the crate text for the overview.

use crate::device::{DescriptorHeap, Error, Gpu, HostBuffer, blend_state, check, created, full_area, rasterizer_state, root_constants};
use crate::mesh3d::Mesh3d;
use crate::shaders::{self, Shader};
use crate::swapchain::SwapchainTarget;
use crate::sys::*;
use crate::targets::{self, TargetPass, TargetTexture};
use crate::{layers, timing};
use rf_render::gpu::{
    Atlas, BuilderOptions, Clip, CopySource, FRAMES_IN_FLIGHT, GpuRenderer, Instance, MAX_LAYER_TEXTURES, MAX_PAGE_TEXTURES, MAX_TARGETS, PageFormat, PageUpload,
    PassTarget, PipelineKind, PresentHook, Step, TargetFill,
};
use rf_render::scene3d::Scene3d;
use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::{null, null_mut};
use std::sync::Arc;

/// The renderer of this backend: the shared frame code over Direct3D 12.
pub type D3d12Renderer = GpuRenderer<D3d12Device>;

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

/// An atlas page or a pool texture of effect layers.
pub struct Texture {
    pub(crate) texture: Com<ID3D12Resource>,
    /// Its slot in the heap of texture views, and how that slot is bound.
    shader_view: u32,
    binding: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// A pool texture's slot in the heap of render target views.
    pub(crate) target_view: Option<u32>,
}

/// A pipeline state (null: none yet).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pipeline(pub(crate) *const ID3D12PipelineState);

impl Default for Pipeline {
    fn default() -> Pipeline {
        Pipeline(null())
    }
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
}

/// Where a frame is drawn.
pub struct Attachment {
    pub(crate) texture: *const ID3D12Resource,
    pub(crate) view: D3D12_CPU_DESCRIPTOR_HANDLE,
    pub(crate) format: i32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// The state the texture is in before and after the frame.
    pub(crate) state: u32,
}

/// The Direct3D 12 calls of [`D3d12Renderer`] (see [`rf_render::gpu::Device`]).
pub struct D3d12Device {
    pub(crate) gpu: Arc<Gpu>,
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
    offscreen: Option<Offscreen>,
    /// Made with the first scene.
    pub(crate) mesh3d: Option<Mesh3d>,
    /// The texture the open pass draws into, and its state.
    pass: (*const ID3D12Resource, u32),
    /// GPU timestamps for the profiler (off unless tracing is on).
    pub(crate) timing: timing::Timing,
    lcd: bool,
}

impl D3d12Device {
    fn with_gpu(gpu: Arc<Gpu>, options: &D3d12Options) -> Result<D3d12Device, Error> {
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
        // mip level), the pool textures of effect layers, and room for one
        // more page and target: a new texture is made before the one it
        // replaces is freed
        let per_target = 1 + targets::MOST_MIP_VIEWS;
        let most_views = MAX_PAGE_TEXTURES + 1 + 2 + (MAX_TARGETS + 1) * per_target + MAX_LAYER_TEXTURES;
        let mut texture_views = gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, most_views, true)?;
        // the offscreen image, render targets (with a view of each mip level), pool textures
        let target_views = gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1 + (MAX_TARGETS + 1) * per_target + MAX_LAYER_TEXTURES, false)?;
        let mut empty_views = [0; 2];
        for (view, format) in empty_views.iter_mut().zip([DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM]) {
            *view = texture_views.allocate()?;
            gpu.write_srv(&texture_views, *view, None, format);
        }
        let timing = timing::Timing::new(&gpu, FRAMES_IN_FLIGHT);
        Ok(D3d12Device {
            root_signature: ui_root_signature(&gpu)?,
            vertex_shader: shaders::UI_VERTEX.bytecode(gpu.debug)?,
            gpu,
            cmd,
            pipelines: Vec::new(),
            pixel_shaders: [const { None }; PipelineKind::COUNT],
            texture_views,
            target_views,
            empty_views,
            slots,
            offscreen: None,
            mesh3d: None,
            pass: (null(), 0),
            timing,
            lcd: options.lcd_text.unwrap_or(true),
        })
    }

    /// Errors the debug layer reported so far (0 when it is off). Tests
    /// check that this stays 0.
    pub fn debug_errors(&self) -> u64 {
        self.gpu.print_debug_messages();
        self.gpu.debug_errors()
    }

    /// A texture the UI shader reads, with a slot in the heap of texture views.
    pub(crate) fn shader_texture(&mut self, texture: Com<ID3D12Resource>, format: i32, target_view: Option<u32>) -> Result<Texture, Error> {
        let shader_view = self.texture_views.allocate()?;
        self.gpu.write_srv(&self.texture_views, shader_view, Some(&texture), format);
        Ok(Texture { texture, shader_view, binding: self.texture_views.gpu(shader_view), target_view })
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    fn create_pipeline(&mut self, format: i32, kind: PipelineKind) -> Result<Pipeline, Error> {
        let source: &Shader = match kind {
            PipelineKind::Plain => &shaders::UI_PIXEL,
            PipelineKind::Transforms => &shaders::UI_PIXEL_TRANSFORMS,
            PipelineKind::Lcd => &shaders::UI_PIXEL_LCD,
            PipelineKind::Effects | PipelineKind::Replace => &shaders::UI_PIXEL_EFFECTS,
            PipelineKind::Filter => &shaders::UI_PIXEL_FILTERS,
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
        if matches!(kind, PipelineKind::Replace | PipelineKind::Filter) {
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
        Ok(Pipeline(raw))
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

/// The whole of a texture with one mip level, or the first mip level of
/// one with more, as the end of a copy.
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

const _: () = assert!(size_of::<Clip>() == 128, "the clip table layout in shaders/hlsl/ui.vs.hlsl");

impl Drop for D3d12Device {
    fn drop(&mut self) {
        // The GPU must be done with everything before the fields release it.
        self.gpu.wait_idle();
        if self.gpu.debug {
            self.gpu.print_debug_messages();
        }
    }
}

// SAFETY: the device owns its Direct3D objects and they are not tied to a
// thread; all use goes through `&mut` of the renderer.
unsafe impl rf_render::gpu::Device for D3d12Device {
    type Error = Error;
    type Options = D3d12Options;
    type Texture = Texture;
    type TargetTexture = TargetTexture;
    type Binding = D3D12_GPU_DESCRIPTOR_HANDLE;
    type Pipeline = Pipeline;
    type Format = i32;
    type Attachment = Attachment;
    type ReadBuffer = HostBuffer;
    type Window = SwapchainTarget;
    type TargetPass = TargetPass;
    type Scope = ();

    /// Direct3D wants rows 256 bytes apart and regions at multiples of 512.
    const UPLOAD_ALIGN: (usize, usize) = (D3D12_TEXTURE_DATA_PITCH_ALIGNMENT, D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT);
    const READ_ROW_ALIGN: usize = D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;

    fn new(options: &D3d12Options) -> Result<D3d12Device, Error> {
        let debug = options.debug.unwrap_or_else(|| rf_util::env::on("RF_D3D12_DEBUG"));
        Self::with_gpu(Arc::new(Gpu::new(debug)?), options)
    }

    /// Shares the device and its queue.
    fn share(&self, options: &D3d12Options) -> Result<D3d12Device, Error> {
        Self::with_gpu(self.gpu.clone(), options)
    }

    fn builder_options(options: &D3d12Options) -> BuilderOptions {
        options.builder
    }

    fn error(message: String) -> Error {
        Error::Unsupported(message)
    }

    fn name(&self) -> &str {
        &self.gpu.device_name
    }

    fn memory(&self) -> Option<u64> {
        self.gpu.memory_budget()
    }

    fn lcd(&self) -> bool {
        self.lcd
    }

    fn validation(&self) -> bool {
        self.gpu.debug
    }

    fn texture_format(&self) -> i32 {
        TARGET_FORMAT
    }

    fn attachment_format(attachment: &Attachment) -> i32 {
        attachment.format
    }

    fn attachment_size(attachment: &Attachment) -> (u32, u32) {
        (attachment.width, attachment.height)
    }

    fn scope(&self) {}

    fn report_memory(&self) {
        self.gpu.report_memory();
    }

    // ---- frames ----

    fn wait_slot(&mut self, slot: usize) -> Result<(), Error> {
        self.gpu.wait_for(self.slots[slot].done)
    }

    fn slot_done(&self, slot: usize) -> bool {
        self.gpu.reached(self.slots[slot].done)
    }

    fn wait_idle(&mut self) {
        self.gpu.wait_idle();
    }

    fn begin_commands(&mut self, slot: usize) -> Result<(), Error> {
        // The GPU finished the slot's last frame, so its command memory can
        // be used again.
        unsafe {
            check("ID3D12CommandAllocator::Reset", self.slots[slot].allocator.Reset())?;
            check("ID3D12GraphicsCommandList::Reset", self.cmd.Reset(self.slots[slot].allocator.as_ptr(), null()))?;
        }
        self.timing.begin_frame(&self.gpu, slot, &self.cmd, rf_trace::site!("gpu.frame"));
        Ok(())
    }

    /// An error must close the list, or the next frame cannot open it.
    fn abandon(&mut self, _slot: usize) {
        unsafe { self.cmd.Close() };
    }

    fn submit(&mut self, slot: usize) -> Result<(), Error> {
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
        Ok(())
    }

    // ---- windows (swapchain.rs) ----

    fn acquire(&mut self, window: &mut SwapchainTarget, _slot: usize, size: (u32, u32), _scale: f32, _clear: u32) -> Result<Option<Attachment>, Error> {
        window.acquire(size).map(Some)
    }

    fn present(&mut self, slot: usize, window: &mut SwapchainTarget, attachment: &Attachment, hook: &mut PresentHook) -> Result<(), Error> {
        self.submit(slot)?;
        if hook.wait {
            // the frame is drawn before the window system hears of it
            self.gpu.wait_idle();
        }
        hook.run_before(attachment.width, attachment.height);
        window.show()
    }

    fn offscreen(&mut self, width: u32, height: u32) -> Result<Attachment, Error> {
        if self.offscreen.as_ref().is_none_or(|o| (o.width, o.height) != (width, height)) {
            self.gpu.wait_idle(); // no frame may still use the old image
            let state = D3D12_RESOURCE_STATE_COPY_SOURCE;
            let texture = self.gpu.create_texture(width, height, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 1, state, None)?;
            let view = match &self.offscreen {
                Some(old) => old.view,
                None => self.target_views.allocate()?,
            };
            self.gpu.write_rtv(&self.target_views, view, &texture);
            self.offscreen = Some(Offscreen { texture, view, width, height });
        }
        let offscreen = self.offscreen.as_ref().expect("made above");
        Ok(Attachment {
            texture: offscreen.texture.as_ptr(),
            view: self.target_views.cpu(offscreen.view),
            format: TARGET_FORMAT,
            width,
            height,
            state: D3D12_RESOURCE_STATE_COPY_SOURCE,
        })
    }

    // ---- textures ----

    fn create_page(&mut self, format: PageFormat, size: u32) -> Result<Texture, Error> {
        let texture = self.gpu.create_texture(size, size, page_format(format), 0, 1, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, None)?;
        self.shader_texture(texture, page_format(format), None)
    }

    fn create_layer(&mut self, width: u32, height: u32) -> Result<Texture, Error> {
        layers::create(self, width, height)
    }

    fn destroy_texture(&mut self, texture: Texture) {
        self.texture_views.release(texture.shader_view);
        if let Some(view) = texture.target_view {
            self.target_views.release(view);
        }
    }

    fn upload(&mut self, slot: usize, atlas: &Atlas, uploads: &[PageUpload], pages: &mut [Texture], total: usize, _reset: bool) -> Result<(), Error> {
        let gpu = &self.gpu;
        let s = &mut self.slots[slot];
        gpu.grow_host_buffer(&mut s.staging, total, false)?;
        for upload in uploads {
            let page = &atlas.pages()[upload.page];
            upload.write(page, s.staging.bytes_mut());
            let footprint = D3D12_SUBRESOURCE_FOOTPRINT {
                Format: page_format(page.format()),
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
            let texture = pages[upload.page].texture.as_ptr();
            gpu.transition(&self.cmd, texture, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
            unsafe { self.cmd.CopyTextureRegion(&whole_texture(texture), upload.rect[0], upload.rect[1], 0, &from, null()) };
            gpu.transition(&self.cmd, texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        }
        Ok(())
    }

    fn create_target(&mut self, width: u32, height: u32) -> Result<TargetTexture, Error> {
        TargetTexture::new(self, width, height)
    }

    fn destroy_target(&mut self, texture: TargetTexture) {
        texture.release(&mut self.texture_views, &mut self.target_views);
    }

    fn target_attachment(&self, texture: &TargetTexture, width: u32, height: u32) -> Attachment {
        Attachment {
            texture: texture.texture.as_ptr(),
            view: self.target_views.cpu(texture.target_view),
            format: TARGET_FORMAT,
            width,
            height,
            state: D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        }
    }

    fn draws_into(texture: &TargetTexture, attachment: &Attachment) -> bool {
        texture.texture.as_ptr() == attachment.texture
    }

    fn binding(texture: &Texture, _index: usize) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        texture.binding
    }

    fn target_binding(texture: &TargetTexture) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        texture.binding
    }

    fn empty_binding(&self, index: usize) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        self.texture_views.gpu(self.empty_views[index])
    }

    // ---- render targets (targets.rs) ----

    fn prepare_scenes(&mut self, scenes: &mut dyn Iterator<Item = (&Scene3d, u32, u32)>) -> Result<(), Error> {
        // the largest scene of this frame
        let Some((width, height)) = scenes.map(|(_, w, h)| (w, h)).reduce(|a, b| (a.0.max(b.0), a.1.max(b.1))) else { return Ok(()) };
        let gpu = self.gpu.clone();
        if self.mesh3d.is_none() {
            self.mesh3d = Some(Mesh3d::new(&gpu)?);
        }
        self.mesh3d.as_mut().expect("made above").prepare(&gpu, width, height)
    }

    fn fill_target(&mut self, slot: usize, texture: &TargetTexture, width: u32, height: u32, _ready: bool, fill: &mut TargetFill<TargetPass>) -> Result<(), Error> {
        targets::fill(self, slot, texture, width, height, fill)
    }

    fn make_mipmaps(&mut self, _slot: usize, texture: &TargetTexture, _width: u32, _height: u32) -> Result<(), Error> {
        // mipmaps are drawn with the plain UI pipeline
        let pipeline = self.pipeline(TARGET_FORMAT, PipelineKind::Plain)?;
        texture.make_mipmaps(self, pipeline);
        Ok(())
    }

    // ---- reading pixels back ----

    fn create_read_buffer(&mut self, bytes: usize) -> Result<HostBuffer, Error> {
        self.gpu.create_host_buffer(bytes, true)
    }

    fn read_buffer_size(buffer: &HostBuffer) -> usize {
        buffer.size
    }

    fn destroy_read_buffer(&mut self, _buffer: HostBuffer) {
        // the buffer is released when it is dropped
    }

    fn copy_to_buffer(&mut self, _slot: usize, from: CopySource<Self>, rect: [u32; 4], buffer: &mut HostBuffer, pitch: usize) {
        // the texture and the state it is in
        let (texture, state) = match from {
            CopySource::Frame(attachment) => (attachment.texture, attachment.state),
            CopySource::Target(texture) => (texture.texture.as_ptr(), D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
            // (a pool texture rests in the state for reading)
            CopySource::Layer(texture) => (texture.texture.as_ptr(), D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
        };
        let copy_state = D3D12_RESOURCE_STATE_COPY_SOURCE;
        // the buffer gets the rows `pitch` bytes apart
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: TARGET_FORMAT, Width: rect[2], Height: rect[3], Depth: 1, RowPitch: pitch as u32 };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: buffer.raw(),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint },
        };
        let texels = D3D12_BOX { left: rect[0], top: rect[1], front: 0, right: rect[0] + rect[2], bottom: rect[1] + rect[3], back: 1 };
        if state != copy_state {
            self.gpu.transition(&self.cmd, texture, state, copy_state);
        }
        // the first mip level (subresource 0) is what was drawn
        unsafe { self.cmd.CopyTextureRegion(&to, 0, 0, 0, &whole_texture(texture), &texels) };
        if state != copy_state {
            self.gpu.transition(&self.cmd, texture, copy_state, state);
        }
    }

    fn read_buffer<'a>(&'a mut self, buffer: &'a mut HostBuffer, len: usize) -> &'a [u8] {
        &buffer.bytes()[..len]
    }

    // ---- passes ----

    fn pipeline(&mut self, format: i32, kind: PipelineKind) -> Result<Pipeline, Error> {
        match self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            Some((_, _, p)) => Ok(Pipeline(p.as_ptr())),
            None => self.create_pipeline(format, kind),
        }
    }

    fn write_frame(&mut self, slot: usize, instances: &[u8], clips: &[u8], _steps: &[Step]) -> Result<(), Error> {
        let (gpu, cmd) = (&self.gpu, &self.cmd);
        let s = &mut self.slots[slot];
        gpu.grow_host_buffer(&mut s.instances, instances.len().max(1), false)?;
        gpu.grow_host_buffer(&mut s.clips, clips.len(), false)?;
        s.instances.write(0, instances);
        s.clips.write(0, clips);
        // One instance is one "vertex": the buffer is stepped per instance.
        let vertices =
            D3D12_VERTEX_BUFFER_VIEW { BufferLocation: s.instances.address, SizeInBytes: instances.len() as u32, StrideInBytes: size_of::<Instance>() as u32 };
        unsafe {
            // a render target's own renderer may have set other heaps
            cmd.SetDescriptorHeaps(1, &self.texture_views.raw());
            cmd.SetGraphicsRootSignature(self.root_signature.as_ptr());
            cmd.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            cmd.IASetVertexBuffers(0, 1, &vertices);
            cmd.SetGraphicsRootShaderResourceView(ROOT_CLIPS, s.clips.address);
        }
        Ok(())
    }

    fn begin_pass(&mut self, _slot: usize, _step: usize, to: PassTarget<Self>, clear: Option<[f32; 4]>, size: [u32; 2]) -> Result<bool, Error> {
        // the texture, its view, the state it is in before and after
        let (texture, view, state) = match to {
            PassTarget::Frame(target) => (target.texture, target.view, target.state),
            PassTarget::Pool(pool) => {
                let view = self.target_views.cpu(pool.target_view.expect("a pool texture has a render target view"));
                (pool.texture.as_ptr(), view, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)
            }
        };
        self.pass = (texture, state);
        let (viewport, area) = full_area(size[0], size[1]);
        let size = [size[0] as f32, size[1] as f32];
        let cmd = &self.cmd;
        self.gpu.transition(cmd, texture, state, D3D12_RESOURCE_STATE_RENDER_TARGET);
        unsafe {
            cmd.OMSetRenderTargets(1, &view, 0, null());
            if let Some(color) = clear {
                cmd.ClearRenderTargetView(view, &color, 0, null());
            }
            cmd.RSSetViewports(1, &viewport);
            cmd.RSSetScissorRects(1, &area);
            cmd.SetGraphicsRoot32BitConstants(ROOT_CONSTANTS, 2, size.as_ptr() as *const c_void, 0);
        }
        Ok(true)
    }

    fn set_pipeline(&mut self, _slot: usize, pipeline: Pipeline) {
        unsafe { self.cmd.SetPipelineState(pipeline.0) };
    }

    fn bind(&mut self, _slot: usize, index: usize, binding: D3D12_GPU_DESCRIPTOR_HANDLE) {
        let root = if index == 0 { ROOT_MASK } else { ROOT_COLOR };
        unsafe { self.cmd.SetGraphicsRootDescriptorTable(root, binding) };
    }

    fn draw(&mut self, _slot: usize, first: u32, count: u32) {
        unsafe { self.cmd.DrawInstanced(4, count, 0, first) };
    }

    fn end_pass(&mut self, _slot: usize) {
        let (texture, state) = self.pass;
        self.gpu.transition(&self.cmd, texture, D3D12_RESOURCE_STATE_RENDER_TARGET, state);
    }

    fn copy(&mut self, _slot: usize, from: &Texture, to: &mut Texture, rect: [u32; 4], at: [u32; 2]) {
        layers::copy(&self.gpu, &self.cmd, from, to, rect, at);
    }

    // ---- the profiler ----

    fn zone_begin(&mut self, slot: usize, site: &'static rf_trace::Site) {
        self.timing.begin(slot, &self.cmd, site);
    }

    fn zone_begin_tool(&mut self, slot: usize, site: &'static rf_trace::Site) {
        self.timing.begin_tool(slot, &self.cmd, site);
    }

    fn zone_end(&mut self, slot: usize) {
        self.timing.end(slot, &self.cmd);
    }

    fn collect_timing(&mut self) {
        self.timing.collect(&self.gpu);
    }

    fn gpu_timing(&self) -> Option<bool> {
        self.timing.calibrated()
    }

    fn set_tool_timing(&mut self, on: bool) {
        self.timing.set_tool(on);
    }
}
