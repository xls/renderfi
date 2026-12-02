//! The Vulkan instance and device, and small helpers to make buffers and
//! images. Shared (by `Arc`) between the renderer and its window targets, so
//! the device lives until the last of them is dropped.

use crate::loader::Library;
use crate::vk::*;
use std::ffi::{CStr, c_char, c_void};
use rf_util::mem::Counter;
use std::ptr::{null, null_mut};

#[derive(Debug)]
pub enum Error {
    /// No Vulkan library on this machine.
    NoLibrary(String),
    /// The library or driver lacks a function this backend needs.
    MissingFunction(&'static str),
    /// No GPU with Vulkan 1.3 and a graphics queue.
    NoDevice(String),
    /// The instance, device or surface cannot do what was asked.
    Unsupported(String),
    /// A Vulkan call failed.
    Vulkan { call: &'static str, result: VkResult },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoLibrary(s) | Error::NoDevice(s) | Error::Unsupported(s) => f.write_str(s),
            Error::MissingFunction(name) => write!(f, "Vulkan function {name} is missing"),
            Error::Vulkan { call, result } => write!(f, "{call} failed with VkResult {result}"),
        }
    }
}

impl std::error::Error for Error {}

/// Turn a `VkResult` into a `Result`. Positive codes are not errors.
pub fn check(call: &'static str, result: VkResult) -> Result<VkResult, Error> {
    if result >= 0 { Ok(result) } else { Err(Error::Vulkan { call, result }) }
}

/// Call a Vulkan "count, then fill" function and collect the items.
/// `T` must be a Vulkan handle or a `vk_struct!` type (all zeros is valid).
pub fn enumerate<T: Copy>(call: &'static str, mut f: impl FnMut(*mut u32, *mut T) -> VkResult) -> Result<Vec<T>, Error> {
    loop {
        let mut count = 0;
        check(call, f(&mut count, null_mut()))?;
        // SAFETY: see the note on `T` above.
        let mut items = vec![unsafe { std::mem::zeroed::<T>() }; count as usize];
        let result = check(call, f(&mut count, items.as_mut_ptr()))?;
        if result != VK_INCOMPLETE {
            items.truncate(count as usize);
            return Ok(items);
        }
    }
}

fn name_of(chars: &[c_char]) -> &CStr {
    // SAFETY: Vulkan fills name arrays with a NUL-terminated string.
    unsafe { CStr::from_ptr(chars.as_ptr()) }
}

/// Counts the messages of the validation layer (all devices of the process).
static VALIDATION_MESSAGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many messages (warnings and errors) the validation layer gave so
/// far in this process. Tests check that a run left it unchanged.
pub fn validation_message_count() -> u64 {
    VALIDATION_MESSAGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Prints validation messages to stderr, and counts them.
unsafe extern "system" fn debug_callback(
    severity: VkFlags,
    _types: VkFlags,
    data: *const VkDebugUtilsMessengerCallbackDataEXT,
    _user: *mut c_void,
) -> VkBool32 {
    let level = if severity & VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT != 0 { "error" } else { "warning" };
    let message = unsafe { CStr::from_ptr((*data).pMessage) };
    VALIDATION_MESSAGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    eprintln!("[vulkan {level}] {}", message.to_string_lossy());
    0
}

/// GPU memory of this process's Vulkan buffers and images (swapchain
/// images belong to the driver and are not in it).
static BUFFERS: Counter = Counter::new("gpu/vulkan/buffers");
static IMAGES: Counter = Counter::new("gpu/vulkan/images");

/// A buffer in host-visible memory that stays mapped.
pub struct HostBuffer {
    pub buffer: VkBuffer,
    pub memory: VkDeviceMemory,
    pub size: usize,
    ptr: *mut u8,
}

impl HostBuffer {
    pub const EMPTY: HostBuffer = HostBuffer { buffer: VK_NULL_HANDLE, memory: VK_NULL_HANDLE, size: 0, ptr: null_mut() };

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
}

/// An image with its memory and a view of the whole image.
#[derive(Clone, Copy)]
pub struct Image {
    pub image: VkImage,
    pub memory: VkDeviceMemory,
    pub view: VkImageView,
}

pub struct Gpu {
    pub instance: VkInstance,
    pub physical_device: VkPhysicalDevice,
    pub device: VkDevice,
    pub queue: VkQueue,
    pub queue_family: u32,
    pub device_name: String,
    /// True when validation messages are printed.
    pub validation: bool,
    /// The `dualSrcBlend` feature is on: a blend factor per color channel,
    /// which LCD text needs.
    pub dual_source: bool,
    pub instance_fns: InstanceFunctions,
    pub fns: DeviceFunctions,
    // extension tables: `None` when the extension is not there
    pub surface_fns: Option<SurfaceFunctions>,
    pub wayland_fns: Option<WaylandSurfaceFunctions>,
    pub android_fns: Option<AndroidSurfaceFunctions>,
    pub xlib_fns: Option<XlibSurfaceFunctions>,
    pub win32_fns: Option<Win32SurfaceFunctions>,
    pub swapchain_fns: Option<SwapchainFunctions>,
    /// VK_KHR_get_surface_capabilities2 (with VK_EXT_surface_maintenance1).
    pub surface_caps2_fns: Option<SurfaceCapabilities2Functions>,
    /// Swapchains can say how an image of another size than the window is
    /// shown (VK_EXT_swapchain_maintenance1): see `swapchain.rs`.
    pub present_scaling: bool,
    /// A present can say which parts of the image changed
    /// (VK_KHR_incremental_present).
    pub incremental_present: bool,
    pub calibrated_fns: Option<CalibratedTimestampFunctions>,
    debug_fns: Option<DebugUtilsFunctions>,
    messenger: VkDebugUtilsMessengerEXT,
    memory: VkPhysicalDeviceMemoryProperties,
    /// The size and counter of every memory block made here, for the
    /// memory counters (`gpu/vulkan/...`).
    blocks: std::sync::Mutex<std::collections::HashMap<VkDeviceMemory, (usize, &'static Counter)>>,
    // closed last: every function pointer above points into it
    _library: Library,
}

// SAFETY: the handles are plain values. Vulkan allows calls from any thread;
// the queue and the pools need one caller at a time, which the renderer's
// `&mut self` API gives.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

impl Gpu {
    /// Load Vulkan, make an instance, pick a GPU and make a device.
    pub fn new(validation: bool, dual_source: bool) -> Result<Gpu, Error> {
        // One thread at a time: the Vulkan loader finds and loads the
        // drivers in its first calls, and some drivers crash when two
        // threads do that at once (seen with parallel tests: a null call
        // inside `vkEnumerateInstanceExtensionProperties`).
        static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one_at_a_time = STARTING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // (before the loader looks for drivers)
        crate::drivers::skip_absent();
        let library = Library::open().map_err(Error::NoLibrary)?;
        let entry = EntryFunctions::load(|name| library.symbol(name)).map_err(Error::MissingFunction)?;
        let global =
            GlobalFunctions::load(|name| unsafe { (entry.vkGetInstanceProcAddr)(null_mut(), name.as_ptr()) }).map_err(Error::MissingFunction)?;

        // ---- instance: window system extensions that exist, validation if asked ----
        let available =
            enumerate("vkEnumerateInstanceExtensionProperties", |n, p| unsafe { (global.vkEnumerateInstanceExtensionProperties)(null(), n, p) })?;
        let has = |list: &[VkExtensionProperties], name: &CStr| list.iter().any(|e| name_of(&e.extensionName) == name);
        let wanted =
            [VK_KHR_SURFACE_EXTENSION_NAME, VK_KHR_WAYLAND_SURFACE_EXTENSION_NAME, VK_KHR_XLIB_SURFACE_EXTENSION_NAME, VK_KHR_WIN32_SURFACE_EXTENSION_NAME, VK_KHR_ANDROID_SURFACE_EXTENSION_NAME];
        let mut extensions: Vec<&CStr> = wanted.into_iter().filter(|name| has(&available, name)).collect();
        // How an image of the old size is shown while the window grows
        // (present scaling, see swapchain.rs): needs both of these.
        let surface_maintenance =
            [VK_EXT_SURFACE_MAINTENANCE_1_EXTENSION_NAME, VK_KHR_SURFACE_MAINTENANCE_1_EXTENSION_NAME].into_iter().find(|name| has(&available, name));
        if let Some(name) = surface_maintenance.filter(|_| has(&available, VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME)) {
            extensions.extend([VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME, name]);
        }

        const VALIDATION_LAYER: &CStr = c"VK_LAYER_KHRONOS_validation";
        let layers = enumerate("vkEnumerateInstanceLayerProperties", |n, p| unsafe { (global.vkEnumerateInstanceLayerProperties)(n, p) })?;
        let validation =
            validation && layers.iter().any(|l| name_of(&l.layerName) == VALIDATION_LAYER) && has(&available, VK_EXT_DEBUG_UTILS_EXTENSION_NAME);
        let layer_names = [VALIDATION_LAYER.as_ptr()];
        if validation {
            extensions.push(VK_EXT_DEBUG_UTILS_EXTENSION_NAME);
        }

        let extension_names: Vec<*const c_char> = extensions.iter().map(|e| e.as_ptr()).collect();
        let app = VkApplicationInfo { pEngineName: c"renderfi".as_ptr(), apiVersion: VK_API_VERSION_1_3, ..Default::default() };
        let info = VkInstanceCreateInfo {
            pApplicationInfo: &app,
            enabledLayerCount: validation as u32,
            ppEnabledLayerNames: layer_names.as_ptr(),
            enabledExtensionCount: extension_names.len() as u32,
            ppEnabledExtensionNames: extension_names.as_ptr(),
            ..Default::default()
        };
        let mut instance = null_mut();
        check("vkCreateInstance", unsafe { (global.vkCreateInstance)(&info, null(), &mut instance) })?;
        let load_instance = |name: &CStr| unsafe { (entry.vkGetInstanceProcAddr)(instance, name.as_ptr()) };
        let enabled = |name: &CStr| extensions.contains(&name);

        // From here on a failure must destroy what exists: build the `Gpu`
        // step by step and let its `Drop` clean up.
        let instance_fns = InstanceFunctions::load(load_instance).map_err(Error::MissingFunction)?;
        let mut gpu = Gpu {
            instance,
            physical_device: null_mut(),
            device: null_mut(),
            queue: null_mut(),
            queue_family: 0,
            device_name: String::new(),
            validation,
            dual_source: false,
            instance_fns,
            // replaced below once the device exists; never called before
            fns: DeviceFunctions::load(load_instance).map_err(Error::MissingFunction)?,
            surface_fns: enabled(VK_KHR_SURFACE_EXTENSION_NAME).then(|| SurfaceFunctions::load(load_instance).ok()).flatten(),
            wayland_fns: enabled(VK_KHR_WAYLAND_SURFACE_EXTENSION_NAME).then(|| WaylandSurfaceFunctions::load(load_instance).ok()).flatten(),
            android_fns: enabled(VK_KHR_ANDROID_SURFACE_EXTENSION_NAME).then(|| AndroidSurfaceFunctions::load(load_instance).ok()).flatten(),
            xlib_fns: enabled(VK_KHR_XLIB_SURFACE_EXTENSION_NAME).then(|| XlibSurfaceFunctions::load(load_instance).ok()).flatten(),
            win32_fns: enabled(VK_KHR_WIN32_SURFACE_EXTENSION_NAME).then(|| Win32SurfaceFunctions::load(load_instance).ok()).flatten(),
            swapchain_fns: None,
            surface_caps2_fns: enabled(VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME)
                .then(|| SurfaceCapabilities2Functions::load(load_instance).ok())
                .flatten(),
            present_scaling: false,
            incremental_present: false,
            calibrated_fns: None,
            debug_fns: validation.then(|| DebugUtilsFunctions::load(load_instance).ok()).flatten(),
            messenger: VK_NULL_HANDLE,
            memory: Default::default(),
            blocks: Default::default(),
            _library: library,
        };
        if let Some(debug) = &gpu.debug_fns {
            let info = VkDebugUtilsMessengerCreateInfoEXT {
                messageSeverity: VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT | VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT,
                messageType: VK_DEBUG_UTILS_MESSAGE_TYPE_GENERAL_BIT_EXT
                    | VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT
                    | VK_DEBUG_UTILS_MESSAGE_TYPE_PERFORMANCE_BIT_EXT,
                pfnUserCallback: Some(debug_callback),
                ..Default::default()
            };
            check("vkCreateDebugUtilsMessengerEXT", unsafe { (debug.vkCreateDebugUtilsMessengerEXT)(instance, &info, null(), &mut gpu.messenger) })?;
        }

        // ---- physical device: Vulkan 1.3 with a graphics queue; discrete first ----
        let f = &gpu.instance_fns;
        let devices =
            enumerate("vkEnumeratePhysicalDevices", |n, p: *mut VkPhysicalDevice| unsafe { (f.vkEnumeratePhysicalDevices)(instance, n, p) })?;
        let mut best: Option<(i32, VkPhysicalDevice, u32, String)> = None;
        let mut seen = Vec::new();
        for &device in &devices {
            let mut props = VkPhysicalDeviceProperties::default();
            unsafe { (f.vkGetPhysicalDeviceProperties)(device, &mut props) };
            let name = name_of(&props.deviceName).to_string_lossy().into_owned();
            let families = enumerate("vkGetPhysicalDeviceQueueFamilyProperties", |n, p| {
                unsafe { (f.vkGetPhysicalDeviceQueueFamilyProperties)(device, n, p) };
                VK_SUCCESS
            })?;
            let graphics = families.iter().position(|q: &VkQueueFamilyProperties| q.queueFlags & VK_QUEUE_GRAPHICS_BIT != 0);
            let version = (VK_API_VERSION_MAJOR(props.apiVersion), VK_API_VERSION_MINOR(props.apiVersion));
            seen.push(format!("{name} (Vulkan {}.{})", version.0, version.1));
            let Some(family) = graphics.filter(|_| version >= (1, 3)) else { continue };
            let score = match props.deviceType {
                VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU => 3,
                VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU => 2,
                VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU => 1,
                _ => 0, // CPU implementations such as lavapipe
            };
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, device, family as u32, name));
            }
        }
        let Some((_, physical_device, queue_family, device_name)) = best else {
            return Err(Error::NoDevice(format!("no GPU with Vulkan 1.3 and a graphics queue (found: {seen:?})")));
        };
        (gpu.physical_device, gpu.queue_family, gpu.device_name) = (physical_device, queue_family, device_name);
        unsafe { (f.vkGetPhysicalDeviceMemoryProperties)(physical_device, &mut gpu.memory) };

        // ---- device: dynamic rendering (core in 1.3), swapchain if it exists ----
        let device_extensions = enumerate("vkEnumerateDeviceExtensionProperties", |n, p| unsafe {
            (f.vkEnumerateDeviceExtensionProperties)(physical_device, null(), n, p)
        })?;
        let swapchain = gpu.surface_fns.is_some() && has(&device_extensions, VK_KHR_SWAPCHAIN_EXTENSION_NAME);
        // to map GPU timestamps to the CPU clock (timing.rs)
        let calibrated = has(&device_extensions, VK_EXT_CALIBRATED_TIMESTAMPS_EXTENSION_NAME);
        // present scaling: the device extension, its feature, and the
        // surface extensions of the instance
        let swapchain_maintenance = [VK_EXT_SWAPCHAIN_MAINTENANCE_1_EXTENSION_NAME, VK_KHR_SWAPCHAIN_MAINTENANCE_1_EXTENSION_NAME]
            .into_iter()
            .find(|name| has(&device_extensions, name))
            .filter(|_| swapchain)
            .filter(|_| gpu.has_swapchain_maintenance(physical_device));
        let incremental = swapchain && has(&device_extensions, VK_KHR_INCREMENTAL_PRESENT_EXTENSION_NAME);
        let mut wanted =
            vec![(swapchain, VK_KHR_SWAPCHAIN_EXTENSION_NAME), (calibrated, VK_EXT_CALIBRATED_TIMESTAMPS_EXTENSION_NAME), (incremental, VK_KHR_INCREMENTAL_PRESENT_EXTENSION_NAME)];
        if let Some(name) = swapchain_maintenance {
            wanted.push((true, name));
        }
        let device_extension_names: Vec<*const c_char> = wanted.iter().filter(|(on, _)| *on).map(|(_, name)| name.as_ptr()).collect();
        let priority = 1.0f32;
        let queue_info = VkDeviceQueueCreateInfo { queueFamilyIndex: queue_family, queueCount: 1, pQueuePriorities: &priority, ..Default::default() };
        let mut maintenance = VkPhysicalDeviceSwapchainMaintenance1FeaturesEXT { swapchainMaintenance1: 1, ..Default::default() };
        let mut features = VkPhysicalDeviceDynamicRenderingFeatures { dynamicRendering: 1, ..Default::default() };
        if swapchain_maintenance.is_some() {
            features.pNext = &mut maintenance as *mut _ as *mut c_void;
        }
        // dual-source blending (for LCD text) when the GPU has it
        let mut supported = VkPhysicalDeviceFeatures::default();
        unsafe { (f.vkGetPhysicalDeviceFeatures)(physical_device, &mut supported) };
        gpu.dual_source = dual_source && supported.0[VK_FEATURE_DUAL_SRC_BLEND] != 0;
        let mut core_features = VkPhysicalDeviceFeatures::default();
        core_features.0[VK_FEATURE_DUAL_SRC_BLEND] = gpu.dual_source as VkBool32;
        let info = VkDeviceCreateInfo {
            pEnabledFeatures: &core_features,
            pNext: &features as *const _ as *const c_void,
            queueCreateInfoCount: 1,
            pQueueCreateInfos: &queue_info,
            enabledExtensionCount: device_extension_names.len() as u32,
            ppEnabledExtensionNames: device_extension_names.as_ptr(),
            ..Default::default()
        };
        check("vkCreateDevice", unsafe { (f.vkCreateDevice)(physical_device, &info, null(), &mut gpu.device) })?;
        let device = gpu.device;
        let load_device = |name: &CStr| unsafe { (f.vkGetDeviceProcAddr)(device, name.as_ptr()) };
        gpu.fns = DeviceFunctions::load(load_device).map_err(Error::MissingFunction)?;
        gpu.swapchain_fns = swapchain.then(|| SwapchainFunctions::load(load_device).ok()).flatten();
        gpu.present_scaling = swapchain_maintenance.is_some();
        gpu.incremental_present = incremental;
        gpu.calibrated_fns = calibrated.then(|| CalibratedTimestampFunctions::load(load_instance).ok()).flatten();
        unsafe { (gpu.fns.vkGetDeviceQueue)(device, queue_family, 0, &mut gpu.queue) };
        Ok(gpu)
    }

    /// The GPU has the `swapchainMaintenance1` feature, and the instance
    /// the surface extensions it needs (present scaling, see swapchain.rs).
    fn has_swapchain_maintenance(&self, physical_device: VkPhysicalDevice) -> bool {
        let Some(fns) = &self.surface_caps2_fns else { return false };
        let mut maintenance = VkPhysicalDeviceSwapchainMaintenance1FeaturesEXT::default();
        let mut features = VkPhysicalDeviceFeatures2 { pNext: &mut maintenance as *mut _ as *mut c_void, ..Default::default() };
        unsafe { (fns.vkGetPhysicalDeviceFeatures2)(physical_device, &mut features) };
        maintenance.swapchainMaintenance1 != 0
    }

    /// Wait until the GPU has finished all submitted work.
    pub fn wait_idle(&self) {
        unsafe { (self.fns.vkDeviceWaitIdle)(self.device) };
    }

    /// The bytes of the device's own memory heaps (on a GPU that shares
    /// the system's memory: the part of it the driver gives to the GPU).
    pub fn memory_size(&self) -> Option<u64> {
        let heaps = &self.memory.memoryHeaps[..(self.memory.memoryHeapCount as usize).min(VK_MAX_MEMORY_HEAPS)];
        let local: u64 = heaps.iter().filter(|h| h.flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT != 0).map(|h| h.size).sum();
        (local > 0).then_some(local)
    }

    fn memory_type(&self, allowed_bits: u32, flags: VkFlags) -> Option<u32> {
        (0..self.memory.memoryTypeCount).find(|&i| allowed_bits & (1 << i) != 0 && self.memory.memoryTypes[i as usize].propertyFlags & flags == flags)
    }

    /// Allocate memory with `flags` (or, when no such type exists, with `fallback` flags).
    fn allocate(&self, req: &VkMemoryRequirements, flags: VkFlags, fallback: VkFlags, counter: &'static Counter) -> Result<VkDeviceMemory, Error> {
        let index = self
            .memory_type(req.memoryTypeBits, flags)
            .or_else(|| self.memory_type(req.memoryTypeBits, fallback))
            .ok_or_else(|| Error::Unsupported("no fitting Vulkan memory type".into()))?;
        let info = VkMemoryAllocateInfo { allocationSize: req.size, memoryTypeIndex: index, ..Default::default() };
        let mut memory = VK_NULL_HANDLE;
        check("vkAllocateMemory", unsafe { (self.fns.vkAllocateMemory)(self.device, &info, null(), &mut memory) })?;
        counter.add(req.size as usize);
        self.blocks.lock().unwrap_or_else(|e| e.into_inner()).insert(memory, (req.size as usize, counter));
        Ok(memory)
    }

    /// Free a block made by `allocate` (a null handle does nothing).
    fn free(&self, memory: VkDeviceMemory) {
        if memory == VK_NULL_HANDLE {
            return;
        }
        if let Some((size, counter)) = self.blocks.lock().unwrap_or_else(|e| e.into_inner()).remove(&memory) {
            counter.sub(size);
        }
        unsafe { (self.fns.vkFreeMemory)(self.device, memory, null()) };
    }

    /// A mapped buffer the CPU writes (uploads) or reads (`read_back`: prefers
    /// cached memory, which is much faster to read).
    pub fn create_host_buffer(&self, size: usize, usage: VkFlags, read_back: bool) -> Result<HostBuffer, Error> {
        let f = &self.fns;
        let info = VkBufferCreateInfo { size: size as u64, usage, sharingMode: VK_SHARING_MODE_EXCLUSIVE, ..Default::default() };
        let mut b = HostBuffer { size, ..HostBuffer::EMPTY };
        let made = (|| {
            check("vkCreateBuffer", unsafe { (f.vkCreateBuffer)(self.device, &info, null(), &mut b.buffer) })?;
            let mut req = VkMemoryRequirements::default();
            unsafe { (f.vkGetBufferMemoryRequirements)(self.device, b.buffer, &mut req) };
            let visible = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
            let cached = if read_back { VK_MEMORY_PROPERTY_HOST_CACHED_BIT } else { 0 };
            b.memory = self.allocate(&req, visible | cached, visible, &BUFFERS)?;
            check("vkBindBufferMemory", unsafe { (f.vkBindBufferMemory)(self.device, b.buffer, b.memory, 0) })?;
            let mut ptr = null_mut();
            check("vkMapMemory", unsafe { (f.vkMapMemory)(self.device, b.memory, 0, size as u64, 0, &mut ptr) })?;
            b.ptr = ptr as *mut u8;
            Ok(())
        })();
        match made {
            Ok(()) => Ok(b),
            Err(e) => {
                self.destroy_host_buffer(&mut b);
                Err(e)
            }
        }
    }

    /// Make `buffer` hold at least `size` bytes. A grown buffer is new and
    /// empty; the old one is destroyed, so the GPU must not be using it.
    /// Returns true when the buffer was replaced.
    pub fn grow_host_buffer(&self, buffer: &mut HostBuffer, size: usize, usage: VkFlags, read_back: bool) -> Result<bool, Error> {
        if buffer.size >= size {
            return Ok(false);
        }
        let new = self.create_host_buffer(size.next_power_of_two().max(4096), usage, read_back)?;
        self.destroy_host_buffer(buffer);
        *buffer = new;
        Ok(true)
    }

    pub fn destroy_host_buffer(&self, b: &mut HostBuffer) {
        // destroying a null handle is allowed and does nothing
        unsafe {
            (self.fns.vkDestroyBuffer)(self.device, b.buffer, null());
        }
        self.free(b.memory);
        *b = HostBuffer::EMPTY;
    }

    pub fn create_image_view(&self, image: VkImage, format: VkFormat) -> Result<VkImageView, Error> {
        self.create_view(image, format, COLOR_RANGE)
    }

    /// A view of only the first mip level of a color image: what a frame
    /// draws into when the image has more levels.
    pub fn create_first_level_view(&self, image: VkImage, format: VkFormat) -> Result<VkImageView, Error> {
        self.create_view(image, format, level_range(0, 1))
    }

    fn create_view(&self, image: VkImage, format: VkFormat, range: VkImageSubresourceRange) -> Result<VkImageView, Error> {
        let info = VkImageViewCreateInfo { image, viewType: VK_IMAGE_VIEW_TYPE_2D, format, subresourceRange: range, ..Default::default() };
        let mut view = VK_NULL_HANDLE;
        check("vkCreateImageView", unsafe { (self.fns.vkCreateImageView)(self.device, &info, null(), &mut view) })?;
        Ok(view)
    }

    /// A 2D color image in GPU memory with one mip level.
    pub fn create_image(&self, width: u32, height: u32, format: VkFormat, usage: VkFlags) -> Result<Image, Error> {
        self.create_attachment(width, height, format, usage, VK_SAMPLE_COUNT_1_BIT, VK_IMAGE_ASPECT_COLOR_BIT)
    }

    /// A 2D image with `samples` per pixel and one mip level. `aspect`: color or depth.
    pub fn create_attachment(&self, width: u32, height: u32, format: VkFormat, usage: VkFlags, samples: VkFlags, aspect: VkFlags) -> Result<Image, Error> {
        self.create_image_with(width, height, format, usage, samples, aspect, 1)
    }

    /// A 2D color image with `levels` mip levels. Its view shows all of them.
    pub fn create_mipmapped_image(&self, width: u32, height: u32, format: VkFormat, usage: VkFlags, levels: u32) -> Result<Image, Error> {
        self.create_image_with(width, height, format, usage, VK_SAMPLE_COUNT_1_BIT, VK_IMAGE_ASPECT_COLOR_BIT, levels)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_image_with(&self, width: u32, height: u32, format: VkFormat, usage: VkFlags, samples: VkFlags, aspect: VkFlags, levels: u32) -> Result<Image, Error> {
        let f = &self.fns;
        let info = VkImageCreateInfo {
            imageType: VK_IMAGE_TYPE_2D,
            format,
            extent: VkExtent3D { width, height, depth: 1 },
            mipLevels: levels,
            arrayLayers: 1,
            samples,
            tiling: VK_IMAGE_TILING_OPTIMAL,
            usage,
            sharingMode: VK_SHARING_MODE_EXCLUSIVE,
            initialLayout: VK_IMAGE_LAYOUT_UNDEFINED,
            ..Default::default()
        };
        let mut img = Image { image: VK_NULL_HANDLE, memory: VK_NULL_HANDLE, view: VK_NULL_HANDLE };
        let made = (|| {
            check("vkCreateImage", unsafe { (f.vkCreateImage)(self.device, &info, null(), &mut img.image) })?;
            let mut req = VkMemoryRequirements::default();
            unsafe { (f.vkGetImageMemoryRequirements)(self.device, img.image, &mut req) };
            // An attachment that is never stored (the multisampled color and
            // the depth of a 3D scene) needs no memory on a GPU that draws
            // in tiles: ask for memory that is given only when it is used.
            // GPUs without such memory (desktop ones) give the usual kind.
            let (wanted, fallback) = if usage & VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT != 0 {
                (VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT | VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)
            } else {
                (VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, 0)
            };
            img.memory = self.allocate(&req, wanted, fallback, &IMAGES)?;
            check("vkBindImageMemory", unsafe { (f.vkBindImageMemory)(self.device, img.image, img.memory, 0) })?;
            img.view = self.create_view(img.image, format, VkImageSubresourceRange { aspectMask: aspect, ..COLOR_RANGE })?;
            Ok(())
        })();
        match made {
            Ok(()) => Ok(img),
            Err(e) => {
                self.destroy_image(&img);
                Err(e)
            }
        }
    }

    pub fn destroy_image(&self, img: &Image) {
        unsafe {
            (self.fns.vkDestroyImageView)(self.device, img.view, null());
            (self.fns.vkDestroyImage)(self.device, img.image, null());
        }
        self.free(img.memory);
    }

    /// True when `format` can be a depth attachment.
    pub fn is_depth_format(&self, format: VkFormat) -> bool {
        let mut props = VkFormatProperties::default();
        unsafe { (self.instance_fns.vkGetPhysicalDeviceFormatProperties)(self.physical_device, format, &mut props) };
        props.optimalTilingFeatures & VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT != 0
    }

    /// Record a layout change of a whole color image.
    pub fn transition(&self, cmd: VkCommandBuffer, image: VkImage, old: VkImageLayout, new: VkImageLayout) {
        self.transition_aspect(cmd, image, VK_IMAGE_ASPECT_COLOR_BIT, old, new)
    }

    /// Record a layout change of a whole image (`aspect`: color or depth).
    pub fn transition_aspect(&self, cmd: VkCommandBuffer, image: VkImage, aspect: VkFlags, old: VkImageLayout, new: VkImageLayout) {
        self.transition_range(cmd, image, VkImageSubresourceRange { aspectMask: aspect, ..COLOR_RANGE }, old, new)
    }

    /// Record a layout change of a part of an image (some mip levels).
    pub fn transition_range(&self, cmd: VkCommandBuffer, image: VkImage, range: VkImageSubresourceRange, old: VkImageLayout, new: VkImageLayout) {
        const DEPTH_STAGES: VkFlags = VK_PIPELINE_STAGE_EARLY_FRAGMENT_TESTS_BIT | VK_PIPELINE_STAGE_LATE_FRAGMENT_TESTS_BIT;
        const DEPTH_ACCESS: VkFlags = VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_READ_BIT | VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT;
        // what uses the image in each layout: (pipeline stage, access)
        let usage = |layout| match layout {
            VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_OPTIMAL => (DEPTH_STAGES, DEPTH_ACCESS),
            VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL => (VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_READ_BIT),
            VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL => (VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_WRITE_BIT),
            VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL => (VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT, VK_ACCESS_SHADER_READ_BIT),
            VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL => {
                (VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, VK_ACCESS_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT)
            }
            // undefined (nothing to wait for) and present (the window system reads it)
            _ => (VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, 0),
        };
        let ((src_stage, src_access), (dst_stage, dst_access)) = (usage(old), usage(new));
        let barrier = VkImageMemoryBarrier {
            srcAccessMask: src_access,
            dstAccessMask: dst_access,
            oldLayout: old,
            newLayout: new,
            srcQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
            dstQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
            image,
            subresourceRange: range,
            ..Default::default()
        };
        unsafe { (self.fns.vkCmdPipelineBarrier)(cmd, src_stage, dst_stage, 0, 0, null(), 0, null(), 1, &barrier) };
    }
}

/// The whole of a color image: every mip level.
pub const COLOR_RANGE: VkImageSubresourceRange =
    VkImageSubresourceRange { aspectMask: VK_IMAGE_ASPECT_COLOR_BIT, baseMipLevel: 0, levelCount: VK_REMAINING_MIP_LEVELS, baseArrayLayer: 0, layerCount: 1 };

/// `count` mip levels of a color image, from level `first`.
pub const fn level_range(first: u32, count: u32) -> VkImageSubresourceRange {
    VkImageSubresourceRange { baseMipLevel: first, levelCount: count, ..COLOR_RANGE }
}
pub const COLOR_LAYERS: VkImageSubresourceLayers =
    VkImageSubresourceLayers { aspectMask: VK_IMAGE_ASPECT_COLOR_BIT, mipLevel: 0, baseArrayLayer: 0, layerCount: 1 };

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            if !self.device.is_null() {
                (self.fns.vkDeviceWaitIdle)(self.device);
                (self.fns.vkDestroyDevice)(self.device, null());
            }
            if let Some(debug) = &self.debug_fns {
                (debug.vkDestroyDebugUtilsMessengerEXT)(self.instance, self.messenger, null());
            }
            (self.instance_fns.vkDestroyInstance)(self.instance, null());
        }
    }
}
