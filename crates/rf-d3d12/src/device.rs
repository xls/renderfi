//! The Direct3D 12 device and queue, and small helpers to make buffers,
//! textures and descriptor heaps. Shared (by `Arc`) between the renderer and
//! its window targets, so the device lives until the last of them is dropped.

use crate::loader::{D3d12Dll, DxgiDll};
use crate::sys::*;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug)]
pub enum Error {
    /// A Direct3D DLL or one of its functions is missing on this machine.
    NoLibrary(String),
    /// No adapter with Direct3D 12 (feature level 11.0).
    NoDevice(String),
    /// The device or window cannot do what was asked.
    Unsupported(String),
    /// An HLSL shader did not compile. The text is the compiler's.
    Shader(String),
    /// A Direct3D or DXGI call failed.
    Direct3D { call: &'static str, hresult: HRESULT },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoLibrary(s) | Error::NoDevice(s) | Error::Unsupported(s) | Error::Shader(s) => f.write_str(s),
            Error::Direct3D { call, hresult } => write!(f, "{call} failed with HRESULT 0x{:08X}", *hresult as u32),
        }
    }
}

impl std::error::Error for Error {}

/// Turn an `HRESULT` into a `Result`. Success codes are not errors.
pub fn check(call: &'static str, hresult: HRESULT) -> Result<HRESULT, Error> {
    if succeeded(hresult) { Ok(hresult) } else { Err(Error::Direct3D { call, hresult }) }
}

/// The object a "create" call returned through its `void**` argument.
///
/// # Safety
/// `ptr` must be what the call wrote: null or an owned reference to a `T`.
pub unsafe fn created<T: Interface>(call: &'static str, hresult: HRESULT, ptr: *mut c_void) -> Result<Com<T>, Error> {
    check(call, hresult)?;
    // a success with a null result does not happen; treat it as a failure
    unsafe { Com::from_raw(ptr) }.ok_or(Error::Direct3D { call, hresult: -1 })
}

/// A buffer the CPU writes (uploads) or reads (read-back). It stays mapped.
pub struct HostBuffer {
    pub resource: Option<Com<ID3D12Resource>>,
    pub size: usize,
    /// Where the GPU finds it: for vertex and index buffer views and root
    /// descriptors.
    pub address: u64,
    ptr: *mut u8,
}

impl HostBuffer {
    pub const EMPTY: HostBuffer = HostBuffer { resource: None, size: 0, address: 0, ptr: null_mut() };

    /// Copy `data` to `offset`. The buffer must be large enough.
    pub fn write(&mut self, offset: usize, data: &[u8]) {
        assert!(offset + data.len() <= self.size);
        // SAFETY: the range is inside the mapping, checked above.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.ptr.add(offset), data.len()) }
    }

    /// The whole mapping, to write into.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        if self.ptr.is_null() {
            return &mut [];
        }
        // SAFETY: the mapping is `size` bytes, lives as long as the buffer,
        // and `&mut self` makes this the only view of it.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.size) }
    }

    pub fn bytes(&self) -> &[u8] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: the mapping is `size` bytes and lives as long as the buffer.
        unsafe { std::slice::from_raw_parts(self.ptr, self.size) }
    }

    /// The resource pointer for a COM call (null when empty).
    pub fn raw(&self) -> *const ID3D12Resource {
        self.resource.as_ref().map_or(null(), |r| r.as_ptr())
    }
}

/// A descriptor heap with a simple allocator: slots are handed out in order
/// and freed slots are used again.
pub struct DescriptorHeap {
    heap: Com<ID3D12DescriptorHeap>,
    cpu_start: usize,
    gpu_start: u64,
    increment: u32,
    capacity: u32,
    next: u32,
    free: Vec<u32>,
}

impl DescriptorHeap {
    pub fn raw(&self) -> *const ID3D12DescriptorHeap {
        self.heap.as_ptr()
    }

    /// A free slot.
    pub fn allocate(&mut self) -> Result<u32, Error> {
        if let Some(slot) = self.free.pop() {
            return Ok(slot);
        }
        if self.next >= self.capacity {
            return Err(Error::Unsupported(format!("more than {} descriptors", self.capacity)));
        }
        self.next += 1;
        Ok(self.next - 1)
    }

    /// Give a slot back. Nothing the GPU still draws may use it.
    pub fn release(&mut self, slot: u32) {
        self.free.push(slot);
    }

    /// Where the CPU writes the descriptor of a slot.
    pub fn cpu(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.cpu_start + (slot * self.increment) as usize }
    }

    /// How a shader-visible heap's slot is bound.
    pub fn gpu(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.gpu_start + (slot * self.increment) as u64 }
    }
}

pub struct Gpu {
    pub device: Com<ID3D12Device>,
    pub queue: Com<ID3D12CommandQueue>,
    pub factory: Com<IDXGIFactory4>,
    /// Name of the adapter (the GPU).
    pub device_name: String,
    /// The debug layer is on and its messages are printed.
    pub debug: bool,
    info_queue: Option<Com<ID3D12InfoQueue>>,
    /// Counts work given to the queue: see `signal` and `wait_for`.
    fence: Com<ID3D12Fence>,
    fence_value: AtomicU64,
    /// Errors the debug layer reported so far.
    debug_errors: AtomicU64,
    /// The adapter, to ask for its memory use (Windows 10 and later).
    adapter: Option<Com<IDXGIAdapter3>>,
}

/// What the adapter says this process uses (`QueryVideoMemoryInfo`).
static LOCAL: rf_util::mem::Counter = rf_util::mem::Counter::new("gpu/d3d12/local");
static NON_LOCAL: rf_util::mem::Counter = rf_util::mem::Counter::new("gpu/d3d12/shared");
static USAGE: std::sync::Mutex<Option<[rf_util::mem::Gauge; 2]>> = std::sync::Mutex::new(None);

/// Messages of the debug layer we do not print: a target is cleared to a
/// color that is not the one it was made with. Our clear color is the
/// caller's and changes, so this is expected (the clear is only a bit slower).
const QUIET_MESSAGES: [i32; 2] = [820, 821];

impl Gpu {
    /// Load Direct3D 12, pick an adapter and make a device and a queue.
    /// `debug` turns on the debug layer when it is installed.
    pub fn new(debug: bool) -> Result<Gpu, Error> {
        let d3d = D3d12Dll::get().map_err(Error::NoLibrary)?;
        let dxgi = DxgiDll::get().map_err(Error::NoLibrary)?;
        // The debug layer must be turned on before the device is made. It is
        // an optional part of Windows ("Graphics Tools").
        let mut debug_on = false;
        if debug {
            let mut ptr = null_mut();
            let hr = unsafe { (d3d.D3D12GetDebugInterface)(&ID3D12Debug::IID, &mut ptr) };
            match unsafe { created::<ID3D12Debug>("D3D12GetDebugInterface", hr, ptr) } {
                Ok(layer) => {
                    unsafe { layer.EnableDebugLayer() };
                    debug_on = true;
                }
                Err(e) => eprintln!("[d3d12] the debug layer is not installed ({e}); add the Windows feature \"Graphics Tools\""),
            }
        }
        let factory = Self::factory(dxgi, debug_on).or_else(|_| Self::factory(dxgi, false))?;
        let (device, device_name, adapter) = Self::device(d3d, &factory)?;

        let desc = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
        let mut ptr = null_mut();
        let hr = unsafe { device.CreateCommandQueue(&desc, &ID3D12CommandQueue::IID, &mut ptr) };
        let queue = unsafe { created("ID3D12Device::CreateCommandQueue", hr, ptr) }?;
        let mut ptr = null_mut();
        let hr = unsafe { device.CreateFence(0, 0, &ID3D12Fence::IID, &mut ptr) };
        let fence = unsafe { created("ID3D12Device::CreateFence", hr, ptr) }?;
        let info_queue = if debug_on { device.cast::<ID3D12InfoQueue>() } else { None };
        Ok(Gpu {
            device,
            queue,
            factory,
            device_name,
            debug: debug_on && info_queue.is_some(),
            info_queue,
            fence,
            fence_value: AtomicU64::new(0),
            debug_errors: AtomicU64::new(0),
            adapter,
        })
    }

    /// The bytes of the GPU's own memory that Windows lets this process
    /// use now (`QueryVideoMemoryInfo`, the budget of the local group).
    pub fn memory_budget(&self) -> Option<u64> {
        let adapter = self.adapter.as_ref()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let hr = unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) };
        (succeeded(hr) && info.Budget > 0).then_some(info.Budget)
    }

    /// Set the memory counters from the adapter (once someone looks at memory).
    pub fn report_memory(&self) {
        let Some(adapter) = &self.adapter else { return };
        let read = |group| {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let hr = unsafe { adapter.QueryVideoMemoryInfo(0, group, &mut info) };
            if succeeded(hr) { info.CurrentUsage as usize } else { 0 }
        };
        let (local, shared) = (read(DXGI_MEMORY_SEGMENT_GROUP_LOCAL), read(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL));
        let mut usage = USAGE.lock().unwrap_or_else(|e| e.into_inner());
        let [l, s] = usage.get_or_insert_with(|| [rf_util::mem::Gauge::new(&LOCAL), rf_util::mem::Gauge::new(&NON_LOCAL)]);
        l.set(local, 1);
        s.set(shared, 1);
    }

    fn factory(dxgi: &DxgiDll, debug: bool) -> Result<Com<IDXGIFactory4>, Error> {
        let mut ptr = null_mut();
        let flags = if debug { DXGI_CREATE_FACTORY_DEBUG } else { 0 };
        let hr = unsafe { (dxgi.CreateDXGIFactory2)(flags, &IDXGIFactory4::IID, &mut ptr) };
        unsafe { created("CreateDXGIFactory2", hr, ptr) }
    }

    /// The device of the best adapter: the fastest GPU first, the software
    /// adapter (WARP) last. `RF_D3D12_WARP=1` picks WARP at once (for tests
    /// on machines without a GPU, and to tell driver bugs from ours).
    #[allow(clippy::type_complexity)]
    fn device(d3d: &D3d12Dll, factory: &Com<IDXGIFactory4>) -> Result<(Com<ID3D12Device>, String, Option<Com<IDXGIAdapter3>>), Error> {
        let try_adapter = |adapter: &Com<IDXGIAdapter1>| -> Option<(Com<ID3D12Device>, String, bool, Option<Com<IDXGIAdapter3>>)> {
            // SAFETY: all zeros is a valid value of this plain struct.
            let mut desc: DXGI_ADAPTER_DESC1 = unsafe { std::mem::zeroed() };
            unsafe { adapter.GetDesc1(&mut desc) };
            let length = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..length]);
            let mut ptr = null_mut();
            let hr = unsafe { (d3d.D3D12CreateDevice)(adapter.as_raw(), D3D_FEATURE_LEVEL_11_0, &ID3D12Device::IID, &mut ptr) };
            let device = unsafe { created::<ID3D12Device>("D3D12CreateDevice", hr, ptr) }.ok()?;
            Some((device, name, desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE != 0, adapter.cast::<IDXGIAdapter3>()))
        };
        let warp = || {
            let mut ptr = null_mut();
            let hr = unsafe { factory.EnumWarpAdapter(&IDXGIAdapter1::IID, &mut ptr) };
            let adapter = unsafe { created::<IDXGIAdapter1>("IDXGIFactory4::EnumWarpAdapter", hr, ptr) }.ok()?;
            try_adapter(&adapter)
        };
        if rf_util::env::on("RF_D3D12_WARP")
            && let Some((device, name, _, adapter)) = warp()
        {
            return Ok((device, name, adapter));
        }
        // By GPU preference where Windows knows it (1803 and later).
        let by_preference = factory.cast::<IDXGIFactory6>();
        let mut seen = Vec::new();
        for index in 0.. {
            let mut ptr = null_mut();
            let hr = unsafe {
                match &by_preference {
                    Some(f) => f.EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, &IDXGIAdapter1::IID, &mut ptr),
                    None => factory.EnumAdapters1(index, &mut ptr),
                }
            };
            let Ok(adapter) = (unsafe { created::<IDXGIAdapter1>("EnumAdapters", hr, ptr) }) else { break };
            match try_adapter(&adapter) {
                Some((device, name, false, adapter)) => return Ok((device, name, adapter)),
                Some((_, name, true, _)) => seen.push(format!("{name} (software)")),
                None => seen.push("an adapter without Direct3D 12".to_string()),
            }
        }
        match warp() {
            Some((device, name, _, adapter)) => Ok((device, name, adapter)),
            None => Err(Error::NoDevice(format!("no adapter with Direct3D 12 (found: {seen:?})"))),
        }
    }

    // ---- fence -----------------------------------------------------------------

    /// Mark this point in the queue's work. [`wait_for`](Self::wait_for) with
    /// the returned value waits until the GPU has done everything given to
    /// the queue before.
    pub fn signal(&self) -> Result<u64, Error> {
        let value = self.fence_value.fetch_add(1, Ordering::Relaxed) + 1;
        check("ID3D12CommandQueue::Signal", unsafe { self.queue.Signal(self.fence.as_ptr(), value) })?;
        Ok(value)
    }

    /// True when the GPU reached the point `value` (see `signal`).
    pub fn reached(&self, value: u64) -> bool {
        unsafe { self.fence.GetCompletedValue() >= value }
    }

    /// Wait until the GPU reached the point `value`.
    pub fn wait_for(&self, value: u64) -> Result<(), Error> {
        if self.reached(value) {
            return Ok(());
        }
        // with a null event the call itself waits
        check("ID3D12Fence::SetEventOnCompletion", unsafe { self.fence.SetEventOnCompletion(value, null_mut()) }).map(drop)
    }

    /// Wait until the GPU has finished all submitted work.
    pub fn wait_idle(&self) {
        if let Ok(value) = self.signal() {
            let _ = self.wait_for(value);
        }
    }

    // ---- debug layer -----------------------------------------------------------

    /// Print the debug layer's new warnings and errors to stderr. Called
    /// after each frame while the layer is on.
    pub fn print_debug_messages(&self) {
        let Some(queue) = &self.info_queue else { return };
        let count = unsafe { queue.GetNumStoredMessages() };
        let mut buffer: Vec<u64> = Vec::new(); // u64: a message starts with aligned fields
        for index in 0..count {
            let mut length = 0usize;
            unsafe { queue.GetMessage(index, null_mut(), &mut length) };
            buffer.resize(length.div_ceil(8).max(1), 0);
            let message = buffer.as_mut_ptr() as *mut D3D12_MESSAGE;
            if !succeeded(unsafe { queue.GetMessage(index, message, &mut length) }) {
                continue;
            }
            // SAFETY: GetMessage filled a D3D12_MESSAGE whose text follows it in the buffer.
            let m = unsafe { &*message };
            if m.Severity > D3D12_MESSAGE_SEVERITY_WARNING || QUIET_MESSAGES.contains(&m.ID) {
                continue;
            }
            let text = unsafe { std::slice::from_raw_parts(m.pDescription as *const u8, m.DescriptionByteLength.saturating_sub(1)) };
            let level = if m.Severity == D3D12_MESSAGE_SEVERITY_WARNING {
                "warning"
            } else {
                self.debug_errors.fetch_add(1, Ordering::Relaxed);
                "error"
            };
            eprintln!("[d3d12 {level}] {}", String::from_utf8_lossy(text));
        }
        unsafe { queue.ClearStoredMessages() };
    }

    /// Errors the debug layer reported since the device was made.
    pub fn debug_errors(&self) -> u64 {
        self.debug_errors.load(Ordering::Relaxed)
    }

    // ---- buffers and textures --------------------------------------------------

    /// A mapped buffer the CPU writes (uploads) or, with `read_back`, reads.
    pub fn create_host_buffer(&self, size: usize, read_back: bool) -> Result<HostBuffer, Error> {
        let heap = D3D12_HEAP_PROPERTIES { Type: if read_back { D3D12_HEAP_TYPE_READBACK } else { D3D12_HEAP_TYPE_UPLOAD }, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        // these are the states buffers of the two heap types must be in
        let state = if read_back { D3D12_RESOURCE_STATE_COPY_DEST } else { D3D12_RESOURCE_STATE_GENERIC_READ };
        let mut ptr = null_mut();
        let hr = unsafe { self.device.CreateCommittedResource(&heap, 0, &desc, state, null(), &ID3D12Resource::IID, &mut ptr) };
        let resource: Com<ID3D12Resource> = unsafe { created("ID3D12Device::CreateCommittedResource", hr, ptr) }?;
        let mut data = null_mut();
        // an empty read range: we do not read what we upload
        let no_read = D3D12_RANGE { Begin: 0, End: 0 };
        let range = if read_back { null() } else { &no_read as *const D3D12_RANGE };
        check("ID3D12Resource::Map", unsafe { resource.Map(0, range, &mut data) })?;
        let address = unsafe { resource.GetGPUVirtualAddress() };
        Ok(HostBuffer { resource: Some(resource), size, address, ptr: data as *mut u8 })
    }

    /// Make `buffer` hold at least `size` bytes. A grown buffer is new and
    /// empty; the old one is freed, so the GPU must not be using it.
    /// Returns true when the buffer was replaced.
    pub fn grow_host_buffer(&self, buffer: &mut HostBuffer, size: usize, read_back: bool) -> Result<bool, Error> {
        if buffer.size >= size {
            return Ok(false);
        }
        *buffer = self.create_host_buffer(size.next_power_of_two().max(4096), read_back)?;
        Ok(true)
    }

    /// A 2D texture in GPU memory with one mip level, in the state `state`.
    /// `flags`: `D3D12_RESOURCE_FLAG_*`. `clear`: the value a render target
    /// or depth buffer is cleared to most of the time, when known.
    #[allow(clippy::too_many_arguments)]
    pub fn create_texture(
        &self,
        width: u32,
        height: u32,
        format: i32,
        flags: u32,
        samples: u32,
        state: u32,
        clear: Option<&D3D12_CLEAR_VALUE>,
    ) -> Result<Com<ID3D12Resource>, Error> {
        self.create_texture_with(width, height, format, flags, samples, 1, state, clear)
    }

    /// `create_texture` with `levels` mip levels.
    #[allow(clippy::too_many_arguments)]
    pub fn create_texture_with(
        &self,
        width: u32,
        height: u32,
        format: i32,
        flags: u32,
        samples: u32,
        levels: u32,
        state: u32,
        clear: Option<&D3D12_CLEAR_VALUE>,
    ) -> Result<Com<ID3D12Resource>, Error> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: width as u64,
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: levels as u16,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: samples, Quality: 0 },
            Flags: flags,
            ..Default::default()
        };
        let clear = clear.map_or(null(), |c| c as *const D3D12_CLEAR_VALUE);
        let mut ptr = null_mut();
        let hr = unsafe { self.device.CreateCommittedResource(&heap, 0, &desc, state, clear, &ID3D12Resource::IID, &mut ptr) };
        unsafe { created("ID3D12Device::CreateCommittedResource", hr, ptr) }
    }

    /// A descriptor heap of `kind` (`D3D12_DESCRIPTOR_HEAP_TYPE_*`) with
    /// `capacity` slots. `shader_visible`: shaders read it (textures).
    pub fn create_descriptor_heap(&self, kind: i32, capacity: u32, shader_visible: bool) -> Result<DescriptorHeap, Error> {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: capacity,
            Flags: if shader_visible { D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE } else { 0 },
            NodeMask: 0,
        };
        let mut ptr = null_mut();
        let hr = unsafe { self.device.CreateDescriptorHeap(&desc, &ID3D12DescriptorHeap::IID, &mut ptr) };
        let heap: Com<ID3D12DescriptorHeap> = unsafe { created("ID3D12Device::CreateDescriptorHeap", hr, ptr) }?;
        let (mut cpu, mut gpu) = (D3D12_CPU_DESCRIPTOR_HANDLE::default(), D3D12_GPU_DESCRIPTOR_HANDLE::default());
        unsafe {
            heap.GetCPUDescriptorHandleForHeapStart(&mut cpu);
            if shader_visible {
                heap.GetGPUDescriptorHandleForHeapStart(&mut gpu);
            }
        }
        let increment = unsafe { self.device.GetDescriptorHandleIncrementSize(kind) };
        Ok(DescriptorHeap { heap, cpu_start: cpu.ptr, gpu_start: gpu.ptr, increment, capacity, next: 0, free: Vec::new() })
    }

    /// Make the render target view of a texture in a heap slot: its first
    /// mip level, which is the whole of a texture with one level.
    pub fn write_rtv(&self, heap: &DescriptorHeap, slot: u32, texture: &Com<ID3D12Resource>) {
        // a null description: the format and size of the texture
        unsafe { self.device.CreateRenderTargetView(texture.as_ptr(), null(), heap.cpu(slot)) };
    }

    /// Make the render target view of one mip level of a texture in a heap slot.
    pub fn write_level_rtv(&self, heap: &DescriptorHeap, slot: u32, texture: &Com<ID3D12Resource>, format: i32, level: u32) {
        let desc = D3D12_RENDER_TARGET_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
            Texture2D: D3D12_TEX2D_RTV { MipSlice: level, PlaneSlice: 0 },
            _union: [0; 2],
        };
        unsafe { self.device.CreateRenderTargetView(texture.as_ptr(), &desc as *const D3D12_RENDER_TARGET_VIEW_DESC as *const c_void, heap.cpu(slot)) };
    }

    /// Make the view a shader reads a texture with one mip level through in
    /// a heap slot. `None`: a view of no texture, which reads as zeros.
    pub fn write_srv(&self, heap: &DescriptorHeap, slot: u32, texture: Option<&Com<ID3D12Resource>>, format: i32) {
        self.write_levels_srv(heap, slot, texture, format, 0, 1)
    }

    /// Make the view a shader reads `count` mip levels of a texture
    /// through, from level `first`, in a heap slot.
    pub fn write_levels_srv(&self, heap: &DescriptorHeap, slot: u32, texture: Option<&Com<ID3D12Resource>>, format: i32, first: u32, count: u32) {
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: first, MipLevels: count, ..Default::default() },
        };
        let texture = texture.map_or(null(), |t| t.as_ptr());
        unsafe { self.device.CreateShaderResourceView(texture, &desc, heap.cpu(slot)) };
    }

    /// Record a state change of a whole resource.
    pub fn transition(&self, cmd: &ID3D12GraphicsCommandList, resource: *const ID3D12Resource, before: u32, after: u32) {
        self.transition_part(cmd, resource, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after)
    }

    /// Record a state change of one part of a resource: for a 2D texture,
    /// `subresource` is the mip level.
    pub fn transition_part(&self, cmd: &ID3D12GraphicsCommandList, resource: *const ID3D12Resource, subresource: u32, before: u32, after: u32) {
        if before == after {
            return;
        }
        let barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: 0,
            pResource: resource,
            Subresource: subresource,
            StateBefore: before,
            StateAfter: after,
            _pad: 0,
        };
        unsafe { cmd.ResourceBarrier(1, &barrier) };
    }

    /// A pipeline state from its description.
    pub fn create_pipeline(&self, desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC) -> Result<Com<ID3D12PipelineState>, Error> {
        let mut ptr = null_mut();
        let hr = unsafe { self.device.CreateGraphicsPipelineState(desc, &ID3D12PipelineState::IID, &mut ptr) };
        unsafe { created("ID3D12Device::CreateGraphicsPipelineState", hr, ptr) }
    }

    /// A root signature (version 1.0) from its description.
    pub fn create_root_signature(&self, desc: &D3D12_ROOT_SIGNATURE_DESC) -> Result<Com<ID3D12RootSignature>, Error> {
        let d3d = D3d12Dll::get().map_err(Error::NoLibrary)?;
        let (mut blob, mut errors) = (null_mut(), null_mut());
        let hr = unsafe { (d3d.D3D12SerializeRootSignature)(desc, D3D_ROOT_SIGNATURE_VERSION_1_0, &mut blob, &mut errors) };
        // the error text, if any, is only freed here: the HRESULT says enough
        drop(unsafe { Com::<ID3DBlob>::from_raw(errors) });
        let blob: Com<ID3DBlob> = unsafe { created("D3D12SerializeRootSignature", hr, blob) }?;
        let mut ptr = null_mut();
        let hr = unsafe { self.device.CreateRootSignature(0, blob.GetBufferPointer(), blob.GetBufferSize(), &ID3D12RootSignature::IID, &mut ptr) };
        unsafe { created("ID3D12Device::CreateRootSignature", hr, ptr) }
    }
}

/// Premultiplied source-over, for color and alpha. `lcd`: dual-source
/// blending, where the shader's second output says how much of the target
/// each channel loses (LCD text has one coverage per channel).
pub fn blend_state(lcd: bool) -> D3D12_BLEND_DESC {
    let (color, alpha) = if lcd { (D3D12_BLEND_INV_SRC1_COLOR, D3D12_BLEND_INV_SRC1_ALPHA) } else { (D3D12_BLEND_INV_SRC_ALPHA, D3D12_BLEND_INV_SRC_ALPHA) };
    let mut blend = D3D12_BLEND_DESC::default();
    blend.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
        BlendEnable: 1,
        LogicOpEnable: 0,
        SrcBlend: D3D12_BLEND_ONE,
        DestBlend: color,
        BlendOp: D3D12_BLEND_OP_ADD,
        SrcBlendAlpha: D3D12_BLEND_ONE,
        DestBlendAlpha: alpha,
        BlendOpAlpha: D3D12_BLEND_OP_ADD,
        LogicOp: 0,
        RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL,
    };
    blend
}

/// Solid triangles. `cull_back`: only front faces (counter-clockwise on the
/// target) are drawn.
pub fn rasterizer_state(cull_back: bool) -> D3D12_RASTERIZER_DESC {
    D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_SOLID,
        CullMode: if cull_back { D3D12_CULL_MODE_BACK } else { D3D12_CULL_MODE_NONE },
        FrontCounterClockwise: 1,
        DepthClipEnable: 1,
        ..Default::default()
    }
}

/// A viewport and a scissor rectangle for a whole `width x height` target.
pub fn full_area(width: u32, height: u32) -> (D3D12_VIEWPORT, D3D12_RECT) {
    (
        D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: width as f32, Height: height as f32, MinDepth: 0.0, MaxDepth: 1.0 },
        D3D12_RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 },
    )
}

/// A root parameter of 32 bit constants at register b0.
pub fn root_constants(count: u32, visibility: i32) -> D3D12_ROOT_PARAMETER {
    D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
        u: D3D12_ROOT_PARAMETER_u { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: count } },
        ShaderVisibility: visibility,
    }
}
