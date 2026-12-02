//! Vulkan bindings: only the types and functions this backend uses.
//!
//! Written by hand, but mechanical: every name, field and field order is the
//! one in the Vulkan headers, so this file can later be generated from
//! `vk.xml` by rf-gen without touching the code that uses it.
//!
//! - `vk_struct!` declares a `repr(C)` struct. `Default` gives all zeros,
//!   with `sType` set when the struct has one.
//! - `vk_functions!` declares a table of function pointers and a `load`
//!   function that fills it by name. There is one table per Vulkan
//!   extension (and one each for the core instance and device functions).

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code, clippy::too_many_arguments)]

use std::ffi::{CStr, c_char, c_ulong, c_void};

// ---- basic types -------------------------------------------------------------

pub type VkFlags = u32;
pub type VkBool32 = u32;
pub type VkDeviceSize = u64;
pub type VkResult = i32;
pub type VkStructureType = i32;
pub type VkFormat = i32;
pub type VkImageLayout = i32;

/// Handles the loader dispatches on are pointers.
macro_rules! vk_dispatchable {
    ($($name:ident),*) => { $(pub type $name = *mut c_void;)* };
}
/// All other handles are 64 bit numbers.
macro_rules! vk_handle {
    ($($name:ident),*) => { $(pub type $name = u64;)* };
}
vk_dispatchable!(VkInstance, VkPhysicalDevice, VkDevice, VkQueue, VkCommandBuffer);
vk_handle!(
    VkSemaphore, VkFence, VkDeviceMemory, VkBuffer, VkImage, VkImageView, VkShaderModule, VkPipelineLayout, VkPipeline,
    VkRenderPass, VkDescriptorSetLayout, VkSampler, VkDescriptorPool, VkDescriptorSet, VkCommandPool, VkPipelineCache,
    VkSurfaceKHR, VkSwapchainKHR, VkDebugUtilsMessengerEXT, VkQueryPool
);
pub const VK_NULL_HANDLE: u64 = 0;

pub const VK_API_VERSION_1_3: u32 = (1 << 22) | (3 << 12);
pub const fn VK_API_VERSION_MAJOR(v: u32) -> u32 {
    (v >> 22) & 0x7F
}
pub const fn VK_API_VERSION_MINOR(v: u32) -> u32 {
    (v >> 12) & 0x3FF
}
pub const VK_QUEUE_FAMILY_IGNORED: u32 = !0;
pub const VK_MAX_PHYSICAL_DEVICE_NAME_SIZE: usize = 256;
pub const VK_UUID_SIZE: usize = 16;
pub const VK_MAX_EXTENSION_NAME_SIZE: usize = 256;
pub const VK_MAX_DESCRIPTION_SIZE: usize = 256;
pub const VK_MAX_MEMORY_TYPES: usize = 32;
pub const VK_MAX_MEMORY_HEAPS: usize = 16;
pub const VK_MEMORY_HEAP_DEVICE_LOCAL_BIT: VkFlags = 1;

// ---- VkResult ----------------------------------------------------------------

pub const VK_SUCCESS: VkResult = 0;
pub const VK_NOT_READY: VkResult = 1;
pub const VK_TIMEOUT: VkResult = 2;
pub const VK_INCOMPLETE: VkResult = 5;
pub const VK_SUBOPTIMAL_KHR: VkResult = 1000001003;
pub const VK_ERROR_OUT_OF_DATE_KHR: VkResult = -1000001004;

// ---- VkStructureType ---------------------------------------------------------

pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: VkStructureType = 0;
pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: VkStructureType = 1;
pub const VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: VkStructureType = 2;
pub const VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO: VkStructureType = 3;
pub const VK_STRUCTURE_TYPE_SUBMIT_INFO: VkStructureType = 4;
pub const VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO: VkStructureType = 5;
pub const VK_STRUCTURE_TYPE_FENCE_CREATE_INFO: VkStructureType = 8;
pub const VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO: VkStructureType = 9;
pub const VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO: VkStructureType = 12;
pub const VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO: VkStructureType = 14;
pub const VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO: VkStructureType = 15;
pub const VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO: VkStructureType = 16;
pub const VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: VkStructureType = 18;
pub const VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO: VkStructureType = 19;
pub const VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO: VkStructureType = 20;
pub const VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO: VkStructureType = 22;
pub const VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO: VkStructureType = 23;
pub const VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO: VkStructureType = 24;
pub const VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO: VkStructureType = 26;
pub const VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO: VkStructureType = 27;
pub const VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO: VkStructureType = 28;
pub const VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO: VkStructureType = 30;
pub const VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO: VkStructureType = 31;
pub const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: VkStructureType = 32;
pub const VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO: VkStructureType = 33;
pub const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO: VkStructureType = 34;
pub const VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET: VkStructureType = 35;
pub const VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO: VkStructureType = 39;
pub const VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO: VkStructureType = 40;
pub const VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO: VkStructureType = 42;
pub const VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER: VkStructureType = 45;
pub const VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR: VkStructureType = 1000001000;
pub const VK_STRUCTURE_TYPE_PRESENT_INFO_KHR: VkStructureType = 1000001001;
pub const VK_STRUCTURE_TYPE_PRESENT_REGIONS_KHR: VkStructureType = 1000084000;
pub const VK_STRUCTURE_TYPE_XLIB_SURFACE_CREATE_INFO_KHR: VkStructureType = 1000004000;
pub const VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR: VkStructureType = 1000006000;
pub const VK_STRUCTURE_TYPE_ANDROID_SURFACE_CREATE_INFO_KHR: VkStructureType = 1000008000;
pub const VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR: VkStructureType = 1000009000;
pub const VK_STRUCTURE_TYPE_RENDERING_INFO: VkStructureType = 1000044000;
pub const VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO: VkStructureType = 1000044001;
pub const VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO: VkStructureType = 1000044002;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES: VkStructureType = 1000044003;
pub const VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CALLBACK_DATA_EXT: VkStructureType = 1000128003;
pub const VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CREATE_INFO_EXT: VkStructureType = 1000128004;

// ---- enums and flag bits -----------------------------------------------------

pub const VK_FORMAT_UNDEFINED: VkFormat = 0;
pub const VK_FORMAT_R8_UNORM: VkFormat = 9;
pub const VK_FORMAT_R8G8B8A8_UNORM: VkFormat = 37;
pub const VK_FORMAT_B8G8R8A8_UNORM: VkFormat = 44;
pub const VK_FORMAT_R16G16_UINT: VkFormat = 81;
pub const VK_FORMAT_R32G32_UINT: VkFormat = 101;
pub const VK_FORMAT_R32G32_SFLOAT: VkFormat = 103;
pub const VK_FORMAT_R32G32B32A32_SFLOAT: VkFormat = 109;

pub const VK_IMAGE_LAYOUT_UNDEFINED: VkImageLayout = 0;
pub const VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL: VkImageLayout = 2;
pub const VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL: VkImageLayout = 5;
pub const VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL: VkImageLayout = 6;
pub const VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL: VkImageLayout = 7;
pub const VK_IMAGE_LAYOUT_PRESENT_SRC_KHR: VkImageLayout = 1000001002;

pub const VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU: i32 = 1;
pub const VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU: i32 = 2;
pub const VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU: i32 = 3;

pub const VK_QUEUE_GRAPHICS_BIT: VkFlags = 0x1;

pub const VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT: VkFlags = 0x2;
pub const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: VkFlags = 0x4;
pub const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: VkFlags = 0x1;
pub const VK_MEMORY_PROPERTY_HOST_CACHED_BIT: VkFlags = 0x8;
/// Memory the driver gives only when it is needed: for attachments that
/// live on the tiles of a phone's GPU and are never stored.
pub const VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT: VkFlags = 0x10;

pub const VK_BUFFER_USAGE_TRANSFER_SRC_BIT: VkFlags = 0x1;
pub const VK_BUFFER_USAGE_TRANSFER_DST_BIT: VkFlags = 0x2;
pub const VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT: VkFlags = 0x10;
pub const VK_BUFFER_USAGE_STORAGE_BUFFER_BIT: VkFlags = 0x20;
pub const VK_BUFFER_USAGE_VERTEX_BUFFER_BIT: VkFlags = 0x80;

pub const VK_IMAGE_USAGE_TRANSFER_SRC_BIT: VkFlags = 0x1;
pub const VK_IMAGE_USAGE_TRANSFER_DST_BIT: VkFlags = 0x2;
pub const VK_IMAGE_USAGE_SAMPLED_BIT: VkFlags = 0x4;
pub const VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT: VkFlags = 0x10;

pub const VK_IMAGE_ASPECT_COLOR_BIT: VkFlags = 0x1;
pub const VK_IMAGE_TYPE_2D: i32 = 1;
pub const VK_IMAGE_VIEW_TYPE_2D: i32 = 1;
pub const VK_SAMPLE_COUNT_1_BIT: VkFlags = 0x1;
pub const VK_IMAGE_TILING_OPTIMAL: i32 = 0;
pub const VK_SHARING_MODE_EXCLUSIVE: i32 = 0;

pub const VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT: VkFlags = 0x1;
pub const VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT: VkFlags = 0x80;
pub const VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT: VkFlags = 0x400;
pub const VK_PIPELINE_STAGE_TRANSFER_BIT: VkFlags = 0x1000;
pub const VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT: VkFlags = 0x2000;

pub const VK_ACCESS_SHADER_READ_BIT: VkFlags = 0x20;
pub const VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT: VkFlags = 0x100;
pub const VK_ACCESS_TRANSFER_READ_BIT: VkFlags = 0x800;
pub const VK_ACCESS_TRANSFER_WRITE_BIT: VkFlags = 0x1000;

pub const VK_SHADER_STAGE_VERTEX_BIT: VkFlags = 0x1;
pub const VK_SHADER_STAGE_FRAGMENT_BIT: VkFlags = 0x10;

pub const VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER: i32 = 1;
pub const VK_DESCRIPTOR_TYPE_STORAGE_BUFFER: i32 = 7;
pub const VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER: i32 = 6;

pub const VK_FILTER_NEAREST: i32 = 0;
pub const VK_SAMPLER_MIPMAP_MODE_NEAREST: i32 = 0;
pub const VK_SAMPLER_MIPMAP_MODE_LINEAR: i32 = 1;
pub const VK_SAMPLER_ADDRESS_MODE_REPEAT: i32 = 0;
pub const VK_SAMPLER_ADDRESS_MODE_MIRRORED_REPEAT: i32 = 1;
pub const VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE: i32 = 2;

pub const VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP: i32 = 4;
pub const VK_POLYGON_MODE_FILL: i32 = 0;
pub const VK_CULL_MODE_NONE: VkFlags = 0;
pub const VK_FRONT_FACE_COUNTER_CLOCKWISE: i32 = 0;
pub const VK_VERTEX_INPUT_RATE_INSTANCE: i32 = 1;

pub const VK_BLEND_FACTOR_ONE: i32 = 1;
pub const VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA: i32 = 7;
pub const VK_BLEND_FACTOR_ONE_MINUS_SRC1_COLOR: i32 = 16;
pub const VK_BLEND_FACTOR_ONE_MINUS_SRC1_ALPHA: i32 = 18;
pub const VK_BLEND_OP_ADD: i32 = 0;
pub const VK_COLOR_COMPONENT_RGBA: VkFlags = 0xF; // R | G | B | A bits

pub const VK_DYNAMIC_STATE_VIEWPORT: i32 = 0;
pub const VK_DYNAMIC_STATE_SCISSOR: i32 = 1;

pub const VK_ATTACHMENT_LOAD_OP_LOAD: i32 = 0;
pub const VK_ATTACHMENT_LOAD_OP_CLEAR: i32 = 1;
pub const VK_ATTACHMENT_STORE_OP_STORE: i32 = 0;

// render targets and the 3D pipeline (targets.rs, mesh3d.rs)
pub const VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO: VkStructureType = 25;
pub const VK_FORMAT_R32G32B32_SFLOAT: VkFormat = 106;
pub const VK_FORMAT_D16_UNORM: VkFormat = 124;
pub const VK_FORMAT_X8_D24_UNORM_PACK32: VkFormat = 125;
pub const VK_FORMAT_D32_SFLOAT: VkFormat = 126;
pub const VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT: VkFlags = 0x200;
pub const VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_OPTIMAL: VkImageLayout = 1000241000;
pub const VK_BUFFER_USAGE_INDEX_BUFFER_BIT: VkFlags = 0x40;
pub const VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT: VkFlags = 0x20;
pub const VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT: VkFlags = 0x40;
pub const VK_IMAGE_ASPECT_DEPTH_BIT: VkFlags = 0x2;
pub const VK_SAMPLE_COUNT_4_BIT: VkFlags = 0x4;
pub const VK_PIPELINE_STAGE_EARLY_FRAGMENT_TESTS_BIT: VkFlags = 0x100;
pub const VK_PIPELINE_STAGE_LATE_FRAGMENT_TESTS_BIT: VkFlags = 0x200;
pub const VK_ACCESS_COLOR_ATTACHMENT_READ_BIT: VkFlags = 0x80;
pub const VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_READ_BIT: VkFlags = 0x200;
pub const VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT: VkFlags = 0x400;
pub const VK_FILTER_LINEAR: i32 = 1;
pub const VK_REMAINING_MIP_LEVELS: u32 = !0;
pub const VK_LOD_CLAMP_NONE: f32 = 1000.0;
pub const VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST: i32 = 3;
pub const VK_CULL_MODE_FRONT_BIT: VkFlags = 0x1;
pub const VK_CULL_MODE_BACK_BIT: VkFlags = 0x2;
pub const VK_VERTEX_INPUT_RATE_VERTEX: i32 = 0;
pub const VK_DYNAMIC_STATE_CULL_MODE: i32 = 1000267000;
pub const VK_DYNAMIC_STATE_DEPTH_WRITE_ENABLE: i32 = 1000267007;
pub const VK_DYNAMIC_STATE_DEPTH_COMPARE_OP: i32 = 1000267008;
pub const VK_ATTACHMENT_STORE_OP_DONT_CARE: i32 = 1;
pub const VK_RESOLVE_MODE_AVERAGE_BIT: i32 = 0x2;
pub const VK_COMPARE_OP_LESS_OR_EQUAL: i32 = 3;
pub const VK_COMPARE_OP_ALWAYS: i32 = 7;
pub const VK_INDEX_TYPE_UINT32: i32 = 1;

pub const VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT: VkFlags = 0x2;
pub const VK_COMMAND_BUFFER_LEVEL_PRIMARY: i32 = 0;
pub const VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT: VkFlags = 0x1;
pub const VK_FENCE_CREATE_SIGNALED_BIT: VkFlags = 0x1;
pub const VK_PIPELINE_BIND_POINT_GRAPHICS: i32 = 0;

pub const VK_COLOR_SPACE_SRGB_NONLINEAR_KHR: i32 = 0;
pub const VK_PRESENT_MODE_IMMEDIATE_KHR: i32 = 0;
pub const VK_PRESENT_MODE_MAILBOX_KHR: i32 = 1;
pub const VK_PRESENT_MODE_FIFO_KHR: i32 = 2;
pub const VK_PRESENT_MODE_FIFO_RELAXED_KHR: i32 = 3;
pub const VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR: VkFlags = 0x1;
pub const VK_COMPOSITE_ALPHA_PRE_MULTIPLIED_BIT_KHR: VkFlags = 0x2;
pub const VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR: VkFlags = 0x8;
pub const VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR: VkFlags = 0x1;
pub const VK_SURFACE_TRANSFORM_ROTATE_90_BIT_KHR: VkFlags = 0x2;
pub const VK_SURFACE_TRANSFORM_ROTATE_270_BIT_KHR: VkFlags = 0x8;

pub const VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT: VkFlags = 0x100;
pub const VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT: VkFlags = 0x1000;
pub const VK_DEBUG_UTILS_MESSAGE_TYPE_GENERAL_BIT_EXT: VkFlags = 0x1;
pub const VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT: VkFlags = 0x2;
pub const VK_DEBUG_UTILS_MESSAGE_TYPE_PERFORMANCE_BIT_EXT: VkFlags = 0x4;

pub const VK_KHR_SURFACE_EXTENSION_NAME: &CStr = c"VK_KHR_surface";
pub const VK_KHR_WAYLAND_SURFACE_EXTENSION_NAME: &CStr = c"VK_KHR_wayland_surface";
pub const VK_KHR_ANDROID_SURFACE_EXTENSION_NAME: &CStr = c"VK_KHR_android_surface";
pub const VK_KHR_XLIB_SURFACE_EXTENSION_NAME: &CStr = c"VK_KHR_xlib_surface";
pub const VK_KHR_WIN32_SURFACE_EXTENSION_NAME: &CStr = c"VK_KHR_win32_surface";
pub const VK_KHR_SWAPCHAIN_EXTENSION_NAME: &CStr = c"VK_KHR_swapchain";
pub const VK_EXT_DEBUG_UTILS_EXTENSION_NAME: &CStr = c"VK_EXT_debug_utils";
pub const VK_EXT_CALIBRATED_TIMESTAMPS_EXTENSION_NAME: &CStr = c"VK_EXT_calibrated_timestamps";
pub const VK_KHR_INCREMENTAL_PRESENT_EXTENSION_NAME: &CStr = c"VK_KHR_incremental_present";

// ---- timestamp queries (timing.rs) ------------------------------------------

pub const VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO: VkStructureType = 11;
pub const VK_STRUCTURE_TYPE_CALIBRATED_TIMESTAMP_INFO_EXT: VkStructureType = 1000184000;
pub const VK_QUERY_TYPE_TIMESTAMP: i32 = 2;
pub const VK_QUERY_RESULT_64_BIT: VkFlags = 0x1;
pub type VkTimeDomainEXT = i32;
pub const VK_TIME_DOMAIN_DEVICE_EXT: VkTimeDomainEXT = 0;
pub const VK_TIME_DOMAIN_CLOCK_MONOTONIC_EXT: VkTimeDomainEXT = 1;

// ---- structs -----------------------------------------------------------------

macro_rules! vk_struct {
    ($name:ident $(= $stype:ident)? { $($field:ident: $ty:ty,)* }) => {
        #[repr(C)]
        #[derive(Clone, Copy)]
        pub struct $name {
            $(pub $field: $ty,)*
        }
        impl Default for $name {
            fn default() -> Self {
                // SAFETY: every field is a number, a raw pointer, an array or
                // an `Option` of a function pointer: all zeros is valid.
                #[allow(unused_mut)]
                let mut s: Self = unsafe { std::mem::zeroed() };
                $(s.sType = $stype;)?
                s
            }
        }
    };
}

vk_struct!(VkExtent2D { width: u32, height: u32, });
vk_struct!(VkExtent3D { width: u32, height: u32, depth: u32, });
vk_struct!(VkOffset2D { x: i32, y: i32, });
vk_struct!(VkOffset3D { x: i32, y: i32, z: i32, });
vk_struct!(VkRect2D { offset: VkOffset2D, extent: VkExtent2D, });
vk_struct!(VkViewport { x: f32, y: f32, width: f32, height: f32, minDepth: f32, maxDepth: f32, });

vk_struct!(VkApplicationInfo = VK_STRUCTURE_TYPE_APPLICATION_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    pApplicationName: *const c_char,
    applicationVersion: u32,
    pEngineName: *const c_char,
    engineVersion: u32,
    apiVersion: u32,
});
vk_struct!(VkInstanceCreateInfo = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    pApplicationInfo: *const VkApplicationInfo,
    enabledLayerCount: u32,
    ppEnabledLayerNames: *const *const c_char,
    enabledExtensionCount: u32,
    ppEnabledExtensionNames: *const *const c_char,
});
vk_struct!(VkLayerProperties {
    layerName: [c_char; VK_MAX_EXTENSION_NAME_SIZE],
    specVersion: u32,
    implementationVersion: u32,
    description: [c_char; VK_MAX_DESCRIPTION_SIZE],
});
vk_struct!(VkExtensionProperties {
    extensionName: [c_char; VK_MAX_EXTENSION_NAME_SIZE],
    specVersion: u32,
});

pub type PFN_vkDebugUtilsMessengerCallbackEXT = unsafe extern "system" fn(
    messageSeverity: VkFlags,
    messageTypes: VkFlags,
    pCallbackData: *const VkDebugUtilsMessengerCallbackDataEXT,
    pUserData: *mut c_void,
) -> VkBool32;

vk_struct!(VkDebugUtilsMessengerCreateInfoEXT = VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CREATE_INFO_EXT {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    messageSeverity: VkFlags,
    messageType: VkFlags,
    pfnUserCallback: Option<PFN_vkDebugUtilsMessengerCallbackEXT>,
    pUserData: *mut c_void,
});
vk_struct!(VkDebugUtilsMessengerCallbackDataEXT = VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CALLBACK_DATA_EXT {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    pMessageIdName: *const c_char,
    messageIdNumber: i32,
    pMessage: *const c_char,
    queueLabelCount: u32,
    pQueueLabels: *const c_void,
    cmdBufLabelCount: u32,
    pCmdBufLabels: *const c_void,
    objectCount: u32,
    pObjects: *const c_void,
});

vk_struct!(VkPhysicalDeviceLimits {
    maxImageDimension1D: u32,
    maxImageDimension2D: u32,
    maxImageDimension3D: u32,
    maxImageDimensionCube: u32,
    maxImageArrayLayers: u32,
    maxTexelBufferElements: u32,
    maxUniformBufferRange: u32,
    maxStorageBufferRange: u32,
    maxPushConstantsSize: u32,
    maxMemoryAllocationCount: u32,
    maxSamplerAllocationCount: u32,
    bufferImageGranularity: VkDeviceSize,
    sparseAddressSpaceSize: VkDeviceSize,
    maxBoundDescriptorSets: u32,
    maxPerStageDescriptorSamplers: u32,
    maxPerStageDescriptorUniformBuffers: u32,
    maxPerStageDescriptorStorageBuffers: u32,
    maxPerStageDescriptorSampledImages: u32,
    maxPerStageDescriptorStorageImages: u32,
    maxPerStageDescriptorInputAttachments: u32,
    maxPerStageResources: u32,
    maxDescriptorSetSamplers: u32,
    maxDescriptorSetUniformBuffers: u32,
    maxDescriptorSetUniformBuffersDynamic: u32,
    maxDescriptorSetStorageBuffers: u32,
    maxDescriptorSetStorageBuffersDynamic: u32,
    maxDescriptorSetSampledImages: u32,
    maxDescriptorSetStorageImages: u32,
    maxDescriptorSetInputAttachments: u32,
    maxVertexInputAttributes: u32,
    maxVertexInputBindings: u32,
    maxVertexInputAttributeOffset: u32,
    maxVertexInputBindingStride: u32,
    maxVertexOutputComponents: u32,
    maxTessellationGenerationLevel: u32,
    maxTessellationPatchSize: u32,
    maxTessellationControlPerVertexInputComponents: u32,
    maxTessellationControlPerVertexOutputComponents: u32,
    maxTessellationControlPerPatchOutputComponents: u32,
    maxTessellationControlTotalOutputComponents: u32,
    maxTessellationEvaluationInputComponents: u32,
    maxTessellationEvaluationOutputComponents: u32,
    maxGeometryShaderInvocations: u32,
    maxGeometryInputComponents: u32,
    maxGeometryOutputComponents: u32,
    maxGeometryOutputVertices: u32,
    maxGeometryTotalOutputComponents: u32,
    maxFragmentInputComponents: u32,
    maxFragmentOutputAttachments: u32,
    maxFragmentDualSrcAttachments: u32,
    maxFragmentCombinedOutputResources: u32,
    maxComputeSharedMemorySize: u32,
    maxComputeWorkGroupCount: [u32; 3],
    maxComputeWorkGroupInvocations: u32,
    maxComputeWorkGroupSize: [u32; 3],
    subPixelPrecisionBits: u32,
    subTexelPrecisionBits: u32,
    mipmapPrecisionBits: u32,
    maxDrawIndexedIndexValue: u32,
    maxDrawIndirectCount: u32,
    maxSamplerLodBias: f32,
    maxSamplerAnisotropy: f32,
    maxViewports: u32,
    maxViewportDimensions: [u32; 2],
    viewportBoundsRange: [f32; 2],
    viewportSubPixelBits: u32,
    minMemoryMapAlignment: usize,
    minTexelBufferOffsetAlignment: VkDeviceSize,
    minUniformBufferOffsetAlignment: VkDeviceSize,
    minStorageBufferOffsetAlignment: VkDeviceSize,
    minTexelOffset: i32,
    maxTexelOffset: u32,
    minTexelGatherOffset: i32,
    maxTexelGatherOffset: u32,
    minInterpolationOffset: f32,
    maxInterpolationOffset: f32,
    subPixelInterpolationOffsetBits: u32,
    maxFramebufferWidth: u32,
    maxFramebufferHeight: u32,
    maxFramebufferLayers: u32,
    framebufferColorSampleCounts: VkFlags,
    framebufferDepthSampleCounts: VkFlags,
    framebufferStencilSampleCounts: VkFlags,
    framebufferNoAttachmentsSampleCounts: VkFlags,
    maxColorAttachments: u32,
    sampledImageColorSampleCounts: VkFlags,
    sampledImageIntegerSampleCounts: VkFlags,
    sampledImageDepthSampleCounts: VkFlags,
    sampledImageStencilSampleCounts: VkFlags,
    storageImageSampleCounts: VkFlags,
    maxSampleMaskWords: u32,
    timestampComputeAndGraphics: VkBool32,
    timestampPeriod: f32,
    maxClipDistances: u32,
    maxCullDistances: u32,
    maxCombinedClipAndCullDistances: u32,
    discreteQueuePriorities: u32,
    pointSizeRange: [f32; 2],
    lineWidthRange: [f32; 2],
    pointSizeGranularity: f32,
    lineWidthGranularity: f32,
    strictLines: VkBool32,
    standardSampleLocations: VkBool32,
    optimalBufferCopyOffsetAlignment: VkDeviceSize,
    optimalBufferCopyRowPitchAlignment: VkDeviceSize,
    nonCoherentAtomSize: VkDeviceSize,
});
vk_struct!(VkPhysicalDeviceSparseProperties {
    residencyStandard2DBlockShape: VkBool32,
    residencyStandard2DMultisampleBlockShape: VkBool32,
    residencyStandard3DBlockShape: VkBool32,
    residencyAlignedMipSize: VkBool32,
    residencyNonResidentStrict: VkBool32,
});
vk_struct!(VkPhysicalDeviceProperties {
    apiVersion: u32,
    driverVersion: u32,
    vendorID: u32,
    deviceID: u32,
    deviceType: i32,
    deviceName: [c_char; VK_MAX_PHYSICAL_DEVICE_NAME_SIZE],
    pipelineCacheUUID: [u8; VK_UUID_SIZE],
    limits: VkPhysicalDeviceLimits,
    sparseProperties: VkPhysicalDeviceSparseProperties,
});
// The driver writes these structs: a wrong size here would corrupt memory.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<VkPhysicalDeviceLimits>() == 504 && size_of::<VkPhysicalDeviceProperties>() == 824);

vk_struct!(VkQueueFamilyProperties {
    queueFlags: VkFlags,
    queueCount: u32,
    timestampValidBits: u32,
    minImageTransferGranularity: VkExtent3D,
});
vk_struct!(VkMemoryType { propertyFlags: VkFlags, heapIndex: u32, });
vk_struct!(VkMemoryHeap { size: VkDeviceSize, flags: VkFlags, });
vk_struct!(VkPhysicalDeviceMemoryProperties {
    memoryTypeCount: u32,
    memoryTypes: [VkMemoryType; VK_MAX_MEMORY_TYPES],
    memoryHeapCount: u32,
    memoryHeaps: [VkMemoryHeap; VK_MAX_MEMORY_HEAPS],
});
vk_struct!(VkDeviceQueueCreateInfo = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    queueFamilyIndex: u32,
    queueCount: u32,
    pQueuePriorities: *const f32,
});
vk_struct!(VkDeviceCreateInfo = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    queueCreateInfoCount: u32,
    pQueueCreateInfos: *const VkDeviceQueueCreateInfo,
    enabledLayerCount: u32,
    ppEnabledLayerNames: *const *const c_char,
    enabledExtensionCount: u32,
    ppEnabledExtensionNames: *const *const c_char,
    pEnabledFeatures: *const VkPhysicalDeviceFeatures,
});
/// `VkPhysicalDeviceFeatures`: 55 `VkBool32` in the order of the Vulkan
/// header. Only the ones named here are used.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceFeatures(pub [VkBool32; 55]);
impl Default for VkPhysicalDeviceFeatures {
    fn default() -> Self {
        VkPhysicalDeviceFeatures([0; 55])
    }
}
/// Index of `dualSrcBlend` in `VkPhysicalDeviceFeatures`.
pub const VK_FEATURE_DUAL_SRC_BLEND: usize = 7;
vk_struct!(VkPhysicalDeviceDynamicRenderingFeatures = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES {
    sType: VkStructureType,
    pNext: *mut c_void,
    dynamicRendering: VkBool32,
});

vk_struct!(VkCommandPoolCreateInfo = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    queueFamilyIndex: u32,
});
vk_struct!(VkCommandBufferAllocateInfo = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    commandPool: VkCommandPool,
    level: i32,
    commandBufferCount: u32,
});
vk_struct!(VkCommandBufferBeginInfo = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    pInheritanceInfo: *const c_void,
});
vk_struct!(VkSubmitInfo = VK_STRUCTURE_TYPE_SUBMIT_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    waitSemaphoreCount: u32,
    pWaitSemaphores: *const VkSemaphore,
    pWaitDstStageMask: *const VkFlags,
    commandBufferCount: u32,
    pCommandBuffers: *const VkCommandBuffer,
    signalSemaphoreCount: u32,
    pSignalSemaphores: *const VkSemaphore,
});
vk_struct!(VkQueryPoolCreateInfo = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    queryType: i32,
    queryCount: u32,
    pipelineStatistics: VkFlags,
});
vk_struct!(VkCalibratedTimestampInfoEXT = VK_STRUCTURE_TYPE_CALIBRATED_TIMESTAMP_INFO_EXT {
    sType: VkStructureType,
    pNext: *const c_void,
    timeDomain: VkTimeDomainEXT,
});
vk_struct!(VkFenceCreateInfo = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
});
vk_struct!(VkSemaphoreCreateInfo = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
});

vk_struct!(VkBufferCreateInfo = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    size: VkDeviceSize,
    usage: VkFlags,
    sharingMode: i32,
    queueFamilyIndexCount: u32,
    pQueueFamilyIndices: *const u32,
});
vk_struct!(VkMemoryRequirements { size: VkDeviceSize, alignment: VkDeviceSize, memoryTypeBits: u32, });
vk_struct!(VkMemoryAllocateInfo = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    allocationSize: VkDeviceSize,
    memoryTypeIndex: u32,
});
vk_struct!(VkImageCreateInfo = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    imageType: i32,
    format: VkFormat,
    extent: VkExtent3D,
    mipLevels: u32,
    arrayLayers: u32,
    samples: VkFlags,
    tiling: i32,
    usage: VkFlags,
    sharingMode: i32,
    queueFamilyIndexCount: u32,
    pQueueFamilyIndices: *const u32,
    initialLayout: VkImageLayout,
});
vk_struct!(VkComponentMapping { r: i32, g: i32, b: i32, a: i32, });
vk_struct!(VkImageSubresourceRange {
    aspectMask: VkFlags,
    baseMipLevel: u32,
    levelCount: u32,
    baseArrayLayer: u32,
    layerCount: u32,
});
vk_struct!(VkImageViewCreateInfo = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    image: VkImage,
    viewType: i32,
    format: VkFormat,
    components: VkComponentMapping,
    subresourceRange: VkImageSubresourceRange,
});
vk_struct!(VkSamplerCreateInfo = VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    magFilter: i32,
    minFilter: i32,
    mipmapMode: i32,
    addressModeU: i32,
    addressModeV: i32,
    addressModeW: i32,
    mipLodBias: f32,
    anisotropyEnable: VkBool32,
    maxAnisotropy: f32,
    compareEnable: VkBool32,
    compareOp: i32,
    minLod: f32,
    maxLod: f32,
    borderColor: i32,
    unnormalizedCoordinates: VkBool32,
});

vk_struct!(VkDescriptorSetLayoutBinding {
    binding: u32,
    descriptorType: i32,
    descriptorCount: u32,
    stageFlags: VkFlags,
    pImmutableSamplers: *const VkSampler,
});
vk_struct!(VkDescriptorSetLayoutCreateInfo = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    bindingCount: u32,
    pBindings: *const VkDescriptorSetLayoutBinding,
});
vk_struct!(VkDescriptorPoolSize { r#type: i32, descriptorCount: u32, });
vk_struct!(VkDescriptorPoolCreateInfo = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    maxSets: u32,
    poolSizeCount: u32,
    pPoolSizes: *const VkDescriptorPoolSize,
});
vk_struct!(VkDescriptorSetAllocateInfo = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    descriptorPool: VkDescriptorPool,
    descriptorSetCount: u32,
    pSetLayouts: *const VkDescriptorSetLayout,
});
vk_struct!(VkDescriptorImageInfo { sampler: VkSampler, imageView: VkImageView, imageLayout: VkImageLayout, });
vk_struct!(VkDescriptorBufferInfo { buffer: VkBuffer, offset: VkDeviceSize, range: VkDeviceSize, });
vk_struct!(VkWriteDescriptorSet = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET {
    sType: VkStructureType,
    pNext: *const c_void,
    dstSet: VkDescriptorSet,
    dstBinding: u32,
    dstArrayElement: u32,
    descriptorCount: u32,
    descriptorType: i32,
    pImageInfo: *const VkDescriptorImageInfo,
    pBufferInfo: *const VkDescriptorBufferInfo,
    pTexelBufferView: *const u64,
});

vk_struct!(VkPushConstantRange { stageFlags: VkFlags, offset: u32, size: u32, });
vk_struct!(VkPipelineLayoutCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    setLayoutCount: u32,
    pSetLayouts: *const VkDescriptorSetLayout,
    pushConstantRangeCount: u32,
    pPushConstantRanges: *const VkPushConstantRange,
});
vk_struct!(VkShaderModuleCreateInfo = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    codeSize: usize,
    pCode: *const u32,
});
vk_struct!(VkPipelineShaderStageCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    stage: VkFlags,
    module: VkShaderModule,
    pName: *const c_char,
    pSpecializationInfo: *const c_void,
});
vk_struct!(VkVertexInputBindingDescription { binding: u32, stride: u32, inputRate: i32, });
vk_struct!(VkVertexInputAttributeDescription { location: u32, binding: u32, format: VkFormat, offset: u32, });
vk_struct!(VkPipelineVertexInputStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    vertexBindingDescriptionCount: u32,
    pVertexBindingDescriptions: *const VkVertexInputBindingDescription,
    vertexAttributeDescriptionCount: u32,
    pVertexAttributeDescriptions: *const VkVertexInputAttributeDescription,
});
vk_struct!(VkPipelineInputAssemblyStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    topology: i32,
    primitiveRestartEnable: VkBool32,
});
vk_struct!(VkPipelineViewportStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    viewportCount: u32,
    pViewports: *const VkViewport,
    scissorCount: u32,
    pScissors: *const VkRect2D,
});
vk_struct!(VkPipelineRasterizationStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    depthClampEnable: VkBool32,
    rasterizerDiscardEnable: VkBool32,
    polygonMode: i32,
    cullMode: VkFlags,
    frontFace: i32,
    depthBiasEnable: VkBool32,
    depthBiasConstantFactor: f32,
    depthBiasClamp: f32,
    depthBiasSlopeFactor: f32,
    lineWidth: f32,
});
vk_struct!(VkPipelineMultisampleStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    rasterizationSamples: VkFlags,
    sampleShadingEnable: VkBool32,
    minSampleShading: f32,
    pSampleMask: *const u32,
    alphaToCoverageEnable: VkBool32,
    alphaToOneEnable: VkBool32,
});
vk_struct!(VkPipelineColorBlendAttachmentState {
    blendEnable: VkBool32,
    srcColorBlendFactor: i32,
    dstColorBlendFactor: i32,
    colorBlendOp: i32,
    srcAlphaBlendFactor: i32,
    dstAlphaBlendFactor: i32,
    alphaBlendOp: i32,
    colorWriteMask: VkFlags,
});
vk_struct!(VkPipelineColorBlendStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    logicOpEnable: VkBool32,
    logicOp: i32,
    attachmentCount: u32,
    pAttachments: *const VkPipelineColorBlendAttachmentState,
    blendConstants: [f32; 4],
});
vk_struct!(VkPipelineDynamicStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    dynamicStateCount: u32,
    pDynamicStates: *const i32,
});
vk_struct!(VkGraphicsPipelineCreateInfo = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    stageCount: u32,
    pStages: *const VkPipelineShaderStageCreateInfo,
    pVertexInputState: *const VkPipelineVertexInputStateCreateInfo,
    pInputAssemblyState: *const VkPipelineInputAssemblyStateCreateInfo,
    pTessellationState: *const c_void,
    pViewportState: *const VkPipelineViewportStateCreateInfo,
    pRasterizationState: *const VkPipelineRasterizationStateCreateInfo,
    pMultisampleState: *const VkPipelineMultisampleStateCreateInfo,
    pDepthStencilState: *const c_void,
    pColorBlendState: *const VkPipelineColorBlendStateCreateInfo,
    pDynamicState: *const VkPipelineDynamicStateCreateInfo,
    layout: VkPipelineLayout,
    renderPass: VkRenderPass,
    subpass: u32,
    basePipelineHandle: VkPipeline,
    basePipelineIndex: i32,
});
vk_struct!(VkPipelineRenderingCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    viewMask: u32,
    colorAttachmentCount: u32,
    pColorAttachmentFormats: *const VkFormat,
    depthAttachmentFormat: VkFormat,
    stencilAttachmentFormat: VkFormat,
});

// The C type is a union. Only the float color is used here. For a depth
// attachment `color[0]` is the depth (the union's `depthStencil.depth`).
vk_struct!(VkClearValue { color: [f32; 4], });
vk_struct!(VkFormatProperties {
    linearTilingFeatures: VkFlags,
    optimalTilingFeatures: VkFlags,
    bufferFeatures: VkFlags,
});
vk_struct!(VkStencilOpState {
    failOp: i32,
    passOp: i32,
    depthFailOp: i32,
    compareOp: i32,
    compareMask: u32,
    writeMask: u32,
    reference: u32,
});
vk_struct!(VkPipelineDepthStencilStateCreateInfo = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    depthTestEnable: VkBool32,
    depthWriteEnable: VkBool32,
    depthCompareOp: i32,
    depthBoundsTestEnable: VkBool32,
    stencilTestEnable: VkBool32,
    front: VkStencilOpState,
    back: VkStencilOpState,
    minDepthBounds: f32,
    maxDepthBounds: f32,
});
vk_struct!(VkRenderingAttachmentInfo = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    imageView: VkImageView,
    imageLayout: VkImageLayout,
    resolveMode: i32,
    resolveImageView: VkImageView,
    resolveImageLayout: VkImageLayout,
    loadOp: i32,
    storeOp: i32,
    clearValue: VkClearValue,
});
vk_struct!(VkRenderingInfo = VK_STRUCTURE_TYPE_RENDERING_INFO {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    renderArea: VkRect2D,
    layerCount: u32,
    viewMask: u32,
    colorAttachmentCount: u32,
    pColorAttachments: *const VkRenderingAttachmentInfo,
    pDepthAttachment: *const VkRenderingAttachmentInfo,
    pStencilAttachment: *const VkRenderingAttachmentInfo,
});

vk_struct!(VkImageMemoryBarrier = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER {
    sType: VkStructureType,
    pNext: *const c_void,
    srcAccessMask: VkFlags,
    dstAccessMask: VkFlags,
    oldLayout: VkImageLayout,
    newLayout: VkImageLayout,
    srcQueueFamilyIndex: u32,
    dstQueueFamilyIndex: u32,
    image: VkImage,
    subresourceRange: VkImageSubresourceRange,
});
vk_struct!(VkImageSubresourceLayers { aspectMask: VkFlags, mipLevel: u32, baseArrayLayer: u32, layerCount: u32, });
vk_struct!(VkImageBlit {
    srcSubresource: VkImageSubresourceLayers,
    srcOffsets: [VkOffset3D; 2],
    dstSubresource: VkImageSubresourceLayers,
    dstOffsets: [VkOffset3D; 2],
});
vk_struct!(VkBufferImageCopy {
    bufferOffset: VkDeviceSize,
    bufferRowLength: u32,
    bufferImageHeight: u32,
    imageSubresource: VkImageSubresourceLayers,
    imageOffset: VkOffset3D,
    imageExtent: VkExtent3D,
});

vk_struct!(VkSurfaceCapabilitiesKHR {
    minImageCount: u32,
    maxImageCount: u32,
    currentExtent: VkExtent2D,
    minImageExtent: VkExtent2D,
    maxImageExtent: VkExtent2D,
    maxImageArrayLayers: u32,
    supportedTransforms: VkFlags,
    currentTransform: VkFlags,
    supportedCompositeAlpha: VkFlags,
    supportedUsageFlags: VkFlags,
});
vk_struct!(VkSurfaceFormatKHR { format: VkFormat, colorSpace: i32, });
vk_struct!(VkSwapchainCreateInfoKHR = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    surface: VkSurfaceKHR,
    minImageCount: u32,
    imageFormat: VkFormat,
    imageColorSpace: i32,
    imageExtent: VkExtent2D,
    imageArrayLayers: u32,
    imageUsage: VkFlags,
    imageSharingMode: i32,
    queueFamilyIndexCount: u32,
    pQueueFamilyIndices: *const u32,
    preTransform: VkFlags,
    compositeAlpha: VkFlags,
    presentMode: i32,
    clipped: VkBool32,
    oldSwapchain: VkSwapchainKHR,
});

// ---- present scaling (VK_EXT_surface_maintenance1, VK_EXT_swapchain_maintenance1) ----
// The KHR versions of both extensions have the same numbers and structs.

pub const VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME: &CStr = c"VK_KHR_get_surface_capabilities2";
pub const VK_EXT_SURFACE_MAINTENANCE_1_EXTENSION_NAME: &CStr = c"VK_EXT_surface_maintenance1";
pub const VK_KHR_SURFACE_MAINTENANCE_1_EXTENSION_NAME: &CStr = c"VK_KHR_surface_maintenance1";
pub const VK_EXT_SWAPCHAIN_MAINTENANCE_1_EXTENSION_NAME: &CStr = c"VK_EXT_swapchain_maintenance1";
pub const VK_KHR_SWAPCHAIN_MAINTENANCE_1_EXTENSION_NAME: &CStr = c"VK_KHR_swapchain_maintenance1";
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2: VkStructureType = 1000059000;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SURFACE_INFO_2_KHR: VkStructureType = 1000119000;
pub const VK_STRUCTURE_TYPE_SURFACE_CAPABILITIES_2_KHR: VkStructureType = 1000119001;
pub const VK_STRUCTURE_TYPE_SURFACE_PRESENT_MODE_EXT: VkStructureType = 1000274000;
pub const VK_STRUCTURE_TYPE_SURFACE_PRESENT_SCALING_CAPABILITIES_EXT: VkStructureType = 1000274001;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SWAPCHAIN_MAINTENANCE_1_FEATURES_EXT: VkStructureType = 1000275000;
pub const VK_STRUCTURE_TYPE_SWAPCHAIN_PRESENT_SCALING_CREATE_INFO_EXT: VkStructureType = 1000275004;
pub const VK_PRESENT_SCALING_ONE_TO_ONE_BIT_EXT: VkFlags = 0x1;
pub const VK_PRESENT_GRAVITY_MIN_BIT_EXT: VkFlags = 0x1;

vk_struct!(VkPhysicalDeviceFeatures2 = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2 {
    sType: VkStructureType,
    pNext: *mut c_void,
    features: VkPhysicalDeviceFeatures,
});
vk_struct!(VkPhysicalDeviceSwapchainMaintenance1FeaturesEXT = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SWAPCHAIN_MAINTENANCE_1_FEATURES_EXT {
    sType: VkStructureType,
    pNext: *mut c_void,
    swapchainMaintenance1: VkBool32,
});
vk_struct!(VkPhysicalDeviceSurfaceInfo2KHR = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SURFACE_INFO_2_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    surface: VkSurfaceKHR,
});
vk_struct!(VkSurfacePresentModeEXT = VK_STRUCTURE_TYPE_SURFACE_PRESENT_MODE_EXT {
    sType: VkStructureType,
    pNext: *mut c_void,
    presentMode: i32,
});
vk_struct!(VkSurfaceCapabilities2KHR = VK_STRUCTURE_TYPE_SURFACE_CAPABILITIES_2_KHR {
    sType: VkStructureType,
    pNext: *mut c_void,
    surfaceCapabilities: VkSurfaceCapabilitiesKHR,
});
vk_struct!(VkSurfacePresentScalingCapabilitiesEXT = VK_STRUCTURE_TYPE_SURFACE_PRESENT_SCALING_CAPABILITIES_EXT {
    sType: VkStructureType,
    pNext: *mut c_void,
    supportedPresentScaling: VkFlags,
    supportedPresentGravityX: VkFlags,
    supportedPresentGravityY: VkFlags,
    minScaledImageExtent: VkExtent2D,
    maxScaledImageExtent: VkExtent2D,
});
vk_struct!(VkSwapchainPresentScalingCreateInfoEXT = VK_STRUCTURE_TYPE_SWAPCHAIN_PRESENT_SCALING_CREATE_INFO_EXT {
    sType: VkStructureType,
    pNext: *const c_void,
    scalingBehavior: VkFlags,
    presentGravityX: VkFlags,
    presentGravityY: VkFlags,
});

// VK_KHR_incremental_present: the parts of an image that changed
vk_struct!(VkRectLayerKHR { offset: VkOffset2D, extent: VkExtent2D, layer: u32, });
vk_struct!(VkPresentRegionKHR { rectangleCount: u32, pRectangles: *const VkRectLayerKHR, });
vk_struct!(VkPresentRegionsKHR = VK_STRUCTURE_TYPE_PRESENT_REGIONS_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    swapchainCount: u32,
    pRegions: *const VkPresentRegionKHR,
});
vk_struct!(VkClearAttachment { aspectMask: VkFlags, colorAttachment: u32, clearValue: VkClearValue, });
vk_struct!(VkClearRect { rect: VkRect2D, baseArrayLayer: u32, layerCount: u32, });

vk_struct!(VkPresentInfoKHR = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    waitSemaphoreCount: u32,
    pWaitSemaphores: *const VkSemaphore,
    swapchainCount: u32,
    pSwapchains: *const VkSwapchainKHR,
    pImageIndices: *const u32,
    pResults: *mut VkResult,
});
vk_struct!(VkWaylandSurfaceCreateInfoKHR = VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    display: *mut c_void,
    surface: *mut c_void,
});
vk_struct!(VkAndroidSurfaceCreateInfoKHR = VK_STRUCTURE_TYPE_ANDROID_SURFACE_CREATE_INFO_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    window: *mut c_void,
});
vk_struct!(VkXlibSurfaceCreateInfoKHR = VK_STRUCTURE_TYPE_XLIB_SURFACE_CREATE_INFO_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    dpy: *mut c_void,
    window: c_ulong,
});
vk_struct!(VkWin32SurfaceCreateInfoKHR = VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR {
    sType: VkStructureType,
    pNext: *const c_void,
    flags: VkFlags,
    hinstance: *mut c_void,
    hwnd: *mut c_void,
});

// ---- functions ---------------------------------------------------------------

pub type PFN_vkVoidFunction = *const c_void;
/// The allocation callbacks are never used: always null.
pub type VkAllocationCallbacks = c_void;

macro_rules! vk_functions {
    ($(#[$meta:meta])* $table:ident { $($name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)?;)* }) => {
        $(#[$meta])*
        pub struct $table {
            $(pub $name: unsafe extern "system" fn($($arg: $ty),*) $(-> $ret)?,)*
        }
        impl $table {
            /// Fill the table. `load` gives the address of a function by
            /// name, or null. The error is the name of a missing function.
            pub fn load(mut load: impl FnMut(&CStr) -> PFN_vkVoidFunction) -> Result<Self, &'static str> {
                Ok($table {
                    $($name: {
                        let name = concat!(stringify!($name), "\0");
                        let p = load(CStr::from_bytes_with_nul(name.as_bytes()).expect("a name with one NUL"));
                        if p.is_null() {
                            return Err(stringify!($name));
                        }
                        // SAFETY: the Vulkan library promises this signature for this name.
                        unsafe { std::mem::transmute::<PFN_vkVoidFunction, unsafe extern "system" fn($($ty),*) $(-> $ret)?>(p) }
                    },)*
                })
            }
        }
    };
}

vk_functions!(
    /// Exported by the library itself.
    EntryFunctions {
        vkGetInstanceProcAddr(instance: VkInstance, pName: *const c_char) -> PFN_vkVoidFunction;
    }
);

vk_functions!(
    /// Functions that work without an instance (loaded with a null instance).
    GlobalFunctions {
        vkCreateInstance(pCreateInfo: *const VkInstanceCreateInfo, pAllocator: *const VkAllocationCallbacks, pInstance: *mut VkInstance) -> VkResult;
        vkEnumerateInstanceLayerProperties(pPropertyCount: *mut u32, pProperties: *mut VkLayerProperties) -> VkResult;
        vkEnumerateInstanceExtensionProperties(pLayerName: *const c_char, pPropertyCount: *mut u32, pProperties: *mut VkExtensionProperties) -> VkResult;
    }
);

vk_functions!(
    /// Core instance functions.
    InstanceFunctions {
        vkDestroyInstance(instance: VkInstance, pAllocator: *const VkAllocationCallbacks);
        vkEnumeratePhysicalDevices(instance: VkInstance, pPhysicalDeviceCount: *mut u32, pPhysicalDevices: *mut VkPhysicalDevice) -> VkResult;
        vkGetPhysicalDeviceProperties(physicalDevice: VkPhysicalDevice, pProperties: *mut VkPhysicalDeviceProperties);
        vkGetPhysicalDeviceFeatures(physicalDevice: VkPhysicalDevice, pFeatures: *mut VkPhysicalDeviceFeatures);
        vkGetPhysicalDeviceQueueFamilyProperties(physicalDevice: VkPhysicalDevice, pQueueFamilyPropertyCount: *mut u32, pQueueFamilyProperties: *mut VkQueueFamilyProperties);
        vkGetPhysicalDeviceMemoryProperties(physicalDevice: VkPhysicalDevice, pMemoryProperties: *mut VkPhysicalDeviceMemoryProperties);
        vkGetPhysicalDeviceFormatProperties(physicalDevice: VkPhysicalDevice, format: VkFormat, pFormatProperties: *mut VkFormatProperties);
        vkEnumerateDeviceExtensionProperties(physicalDevice: VkPhysicalDevice, pLayerName: *const c_char, pPropertyCount: *mut u32, pProperties: *mut VkExtensionProperties) -> VkResult;
        vkCreateDevice(physicalDevice: VkPhysicalDevice, pCreateInfo: *const VkDeviceCreateInfo, pAllocator: *const VkAllocationCallbacks, pDevice: *mut VkDevice) -> VkResult;
        vkGetDeviceProcAddr(device: VkDevice, pName: *const c_char) -> PFN_vkVoidFunction;
    }
);

vk_functions!(
    /// VK_EXT_debug_utils.
    DebugUtilsFunctions {
        vkCreateDebugUtilsMessengerEXT(instance: VkInstance, pCreateInfo: *const VkDebugUtilsMessengerCreateInfoEXT, pAllocator: *const VkAllocationCallbacks, pMessenger: *mut VkDebugUtilsMessengerEXT) -> VkResult;
        vkDestroyDebugUtilsMessengerEXT(instance: VkInstance, messenger: VkDebugUtilsMessengerEXT, pAllocator: *const VkAllocationCallbacks);
    }
);

vk_functions!(
    /// VK_KHR_surface.
    SurfaceFunctions {
        vkDestroySurfaceKHR(instance: VkInstance, surface: VkSurfaceKHR, pAllocator: *const VkAllocationCallbacks);
        vkGetPhysicalDeviceSurfaceSupportKHR(physicalDevice: VkPhysicalDevice, queueFamilyIndex: u32, surface: VkSurfaceKHR, pSupported: *mut VkBool32) -> VkResult;
        vkGetPhysicalDeviceSurfaceCapabilitiesKHR(physicalDevice: VkPhysicalDevice, surface: VkSurfaceKHR, pSurfaceCapabilities: *mut VkSurfaceCapabilitiesKHR) -> VkResult;
        vkGetPhysicalDeviceSurfaceFormatsKHR(physicalDevice: VkPhysicalDevice, surface: VkSurfaceKHR, pSurfaceFormatCount: *mut u32, pSurfaceFormats: *mut VkSurfaceFormatKHR) -> VkResult;
        vkGetPhysicalDeviceSurfacePresentModesKHR(physicalDevice: VkPhysicalDevice, surface: VkSurfaceKHR, pPresentModeCount: *mut u32, pPresentModes: *mut i32) -> VkResult;
    }
);

vk_functions!(
    /// VK_KHR_get_surface_capabilities2, and `vkGetPhysicalDeviceFeatures2`
    /// (core 1.1) to see whether the GPU has a feature before it is asked for.
    SurfaceCapabilities2Functions {
        vkGetPhysicalDeviceSurfaceCapabilities2KHR(physicalDevice: VkPhysicalDevice, pSurfaceInfo: *const VkPhysicalDeviceSurfaceInfo2KHR, pSurfaceCapabilities: *mut VkSurfaceCapabilities2KHR) -> VkResult;
        vkGetPhysicalDeviceFeatures2(physicalDevice: VkPhysicalDevice, pFeatures: *mut VkPhysicalDeviceFeatures2);
    }
);

vk_functions!(
    /// VK_KHR_wayland_surface.
    WaylandSurfaceFunctions {
        vkCreateWaylandSurfaceKHR(instance: VkInstance, pCreateInfo: *const VkWaylandSurfaceCreateInfoKHR, pAllocator: *const VkAllocationCallbacks, pSurface: *mut VkSurfaceKHR) -> VkResult;
    }
);

vk_functions!(
    /// VK_KHR_android_surface.
    AndroidSurfaceFunctions {
        vkCreateAndroidSurfaceKHR(instance: VkInstance, pCreateInfo: *const VkAndroidSurfaceCreateInfoKHR, pAllocator: *const VkAllocationCallbacks, pSurface: *mut VkSurfaceKHR) -> VkResult;
    }
);

vk_functions!(
    /// VK_KHR_xlib_surface.
    XlibSurfaceFunctions {
        vkCreateXlibSurfaceKHR(instance: VkInstance, pCreateInfo: *const VkXlibSurfaceCreateInfoKHR, pAllocator: *const VkAllocationCallbacks, pSurface: *mut VkSurfaceKHR) -> VkResult;
    }
);

vk_functions!(
    /// VK_KHR_win32_surface.
    Win32SurfaceFunctions {
        vkCreateWin32SurfaceKHR(instance: VkInstance, pCreateInfo: *const VkWin32SurfaceCreateInfoKHR, pAllocator: *const VkAllocationCallbacks, pSurface: *mut VkSurfaceKHR) -> VkResult;
    }
);

vk_functions!(
    /// Core device functions (Vulkan 1.3).
    DeviceFunctions {
        vkDestroyDevice(device: VkDevice, pAllocator: *const VkAllocationCallbacks);
        vkGetDeviceQueue(device: VkDevice, queueFamilyIndex: u32, queueIndex: u32, pQueue: *mut VkQueue);
        vkDeviceWaitIdle(device: VkDevice) -> VkResult;
        vkQueueSubmit(queue: VkQueue, submitCount: u32, pSubmits: *const VkSubmitInfo, fence: VkFence) -> VkResult;

        vkCreateCommandPool(device: VkDevice, pCreateInfo: *const VkCommandPoolCreateInfo, pAllocator: *const VkAllocationCallbacks, pCommandPool: *mut VkCommandPool) -> VkResult;
        vkDestroyCommandPool(device: VkDevice, commandPool: VkCommandPool, pAllocator: *const VkAllocationCallbacks);
        vkAllocateCommandBuffers(device: VkDevice, pAllocateInfo: *const VkCommandBufferAllocateInfo, pCommandBuffers: *mut VkCommandBuffer) -> VkResult;
        vkBeginCommandBuffer(commandBuffer: VkCommandBuffer, pBeginInfo: *const VkCommandBufferBeginInfo) -> VkResult;
        vkEndCommandBuffer(commandBuffer: VkCommandBuffer) -> VkResult;

        vkCreateFence(device: VkDevice, pCreateInfo: *const VkFenceCreateInfo, pAllocator: *const VkAllocationCallbacks, pFence: *mut VkFence) -> VkResult;
        vkDestroyFence(device: VkDevice, fence: VkFence, pAllocator: *const VkAllocationCallbacks);
        vkWaitForFences(device: VkDevice, fenceCount: u32, pFences: *const VkFence, waitAll: VkBool32, timeout: u64) -> VkResult;
        vkResetFences(device: VkDevice, fenceCount: u32, pFences: *const VkFence) -> VkResult;
        vkCreateSemaphore(device: VkDevice, pCreateInfo: *const VkSemaphoreCreateInfo, pAllocator: *const VkAllocationCallbacks, pSemaphore: *mut VkSemaphore) -> VkResult;
        vkDestroySemaphore(device: VkDevice, semaphore: VkSemaphore, pAllocator: *const VkAllocationCallbacks);

        vkCreateBuffer(device: VkDevice, pCreateInfo: *const VkBufferCreateInfo, pAllocator: *const VkAllocationCallbacks, pBuffer: *mut VkBuffer) -> VkResult;
        vkDestroyBuffer(device: VkDevice, buffer: VkBuffer, pAllocator: *const VkAllocationCallbacks);
        vkGetBufferMemoryRequirements(device: VkDevice, buffer: VkBuffer, pMemoryRequirements: *mut VkMemoryRequirements);
        vkBindBufferMemory(device: VkDevice, buffer: VkBuffer, memory: VkDeviceMemory, memoryOffset: VkDeviceSize) -> VkResult;
        vkAllocateMemory(device: VkDevice, pAllocateInfo: *const VkMemoryAllocateInfo, pAllocator: *const VkAllocationCallbacks, pMemory: *mut VkDeviceMemory) -> VkResult;
        vkFreeMemory(device: VkDevice, memory: VkDeviceMemory, pAllocator: *const VkAllocationCallbacks);
        vkMapMemory(device: VkDevice, memory: VkDeviceMemory, offset: VkDeviceSize, size: VkDeviceSize, flags: VkFlags, ppData: *mut *mut c_void) -> VkResult;

        vkCreateImage(device: VkDevice, pCreateInfo: *const VkImageCreateInfo, pAllocator: *const VkAllocationCallbacks, pImage: *mut VkImage) -> VkResult;
        vkDestroyImage(device: VkDevice, image: VkImage, pAllocator: *const VkAllocationCallbacks);
        vkGetImageMemoryRequirements(device: VkDevice, image: VkImage, pMemoryRequirements: *mut VkMemoryRequirements);
        vkBindImageMemory(device: VkDevice, image: VkImage, memory: VkDeviceMemory, memoryOffset: VkDeviceSize) -> VkResult;
        vkCreateImageView(device: VkDevice, pCreateInfo: *const VkImageViewCreateInfo, pAllocator: *const VkAllocationCallbacks, pView: *mut VkImageView) -> VkResult;
        vkDestroyImageView(device: VkDevice, imageView: VkImageView, pAllocator: *const VkAllocationCallbacks);
        vkCreateSampler(device: VkDevice, pCreateInfo: *const VkSamplerCreateInfo, pAllocator: *const VkAllocationCallbacks, pSampler: *mut VkSampler) -> VkResult;
        vkDestroySampler(device: VkDevice, sampler: VkSampler, pAllocator: *const VkAllocationCallbacks);

        vkCreateDescriptorSetLayout(device: VkDevice, pCreateInfo: *const VkDescriptorSetLayoutCreateInfo, pAllocator: *const VkAllocationCallbacks, pSetLayout: *mut VkDescriptorSetLayout) -> VkResult;
        vkDestroyDescriptorSetLayout(device: VkDevice, descriptorSetLayout: VkDescriptorSetLayout, pAllocator: *const VkAllocationCallbacks);
        vkCreateDescriptorPool(device: VkDevice, pCreateInfo: *const VkDescriptorPoolCreateInfo, pAllocator: *const VkAllocationCallbacks, pDescriptorPool: *mut VkDescriptorPool) -> VkResult;
        vkDestroyDescriptorPool(device: VkDevice, descriptorPool: VkDescriptorPool, pAllocator: *const VkAllocationCallbacks);
        vkAllocateDescriptorSets(device: VkDevice, pAllocateInfo: *const VkDescriptorSetAllocateInfo, pDescriptorSets: *mut VkDescriptorSet) -> VkResult;
        vkUpdateDescriptorSets(device: VkDevice, descriptorWriteCount: u32, pDescriptorWrites: *const VkWriteDescriptorSet, descriptorCopyCount: u32, pDescriptorCopies: *const c_void);

        vkCreatePipelineLayout(device: VkDevice, pCreateInfo: *const VkPipelineLayoutCreateInfo, pAllocator: *const VkAllocationCallbacks, pPipelineLayout: *mut VkPipelineLayout) -> VkResult;
        vkDestroyPipelineLayout(device: VkDevice, pipelineLayout: VkPipelineLayout, pAllocator: *const VkAllocationCallbacks);
        vkCreateShaderModule(device: VkDevice, pCreateInfo: *const VkShaderModuleCreateInfo, pAllocator: *const VkAllocationCallbacks, pShaderModule: *mut VkShaderModule) -> VkResult;
        vkDestroyShaderModule(device: VkDevice, shaderModule: VkShaderModule, pAllocator: *const VkAllocationCallbacks);
        vkCreateGraphicsPipelines(device: VkDevice, pipelineCache: VkPipelineCache, createInfoCount: u32, pCreateInfos: *const VkGraphicsPipelineCreateInfo, pAllocator: *const VkAllocationCallbacks, pPipelines: *mut VkPipeline) -> VkResult;
        vkDestroyPipeline(device: VkDevice, pipeline: VkPipeline, pAllocator: *const VkAllocationCallbacks);

        vkCmdBeginRendering(commandBuffer: VkCommandBuffer, pRenderingInfo: *const VkRenderingInfo);
        vkCmdEndRendering(commandBuffer: VkCommandBuffer);
        vkCmdBindPipeline(commandBuffer: VkCommandBuffer, pipelineBindPoint: i32, pipeline: VkPipeline);
        vkCmdSetViewport(commandBuffer: VkCommandBuffer, firstViewport: u32, viewportCount: u32, pViewports: *const VkViewport);
        vkCmdSetScissor(commandBuffer: VkCommandBuffer, firstScissor: u32, scissorCount: u32, pScissors: *const VkRect2D);
        vkCmdClearAttachments(commandBuffer: VkCommandBuffer, attachmentCount: u32, pAttachments: *const VkClearAttachment, rectCount: u32, pRects: *const VkClearRect);
        vkCmdBindDescriptorSets(commandBuffer: VkCommandBuffer, pipelineBindPoint: i32, layout: VkPipelineLayout, firstSet: u32, descriptorSetCount: u32, pDescriptorSets: *const VkDescriptorSet, dynamicOffsetCount: u32, pDynamicOffsets: *const u32);
        vkCmdBindVertexBuffers(commandBuffer: VkCommandBuffer, firstBinding: u32, bindingCount: u32, pBuffers: *const VkBuffer, pOffsets: *const VkDeviceSize);
        vkCmdPushConstants(commandBuffer: VkCommandBuffer, layout: VkPipelineLayout, stageFlags: VkFlags, offset: u32, size: u32, pValues: *const c_void);
        vkCmdDraw(commandBuffer: VkCommandBuffer, vertexCount: u32, instanceCount: u32, firstVertex: u32, firstInstance: u32);
        vkCmdBindIndexBuffer(commandBuffer: VkCommandBuffer, buffer: VkBuffer, offset: VkDeviceSize, indexType: i32);
        vkCmdDrawIndexed(commandBuffer: VkCommandBuffer, indexCount: u32, instanceCount: u32, firstIndex: u32, vertexOffset: i32, firstInstance: u32);
        vkCmdSetCullMode(commandBuffer: VkCommandBuffer, cullMode: VkFlags);
        vkCmdSetDepthWriteEnable(commandBuffer: VkCommandBuffer, depthWriteEnable: VkBool32);
        vkCmdSetDepthCompareOp(commandBuffer: VkCommandBuffer, depthCompareOp: i32);
        vkCmdPipelineBarrier(commandBuffer: VkCommandBuffer, srcStageMask: VkFlags, dstStageMask: VkFlags, dependencyFlags: VkFlags, memoryBarrierCount: u32, pMemoryBarriers: *const c_void, bufferMemoryBarrierCount: u32, pBufferMemoryBarriers: *const c_void, imageMemoryBarrierCount: u32, pImageMemoryBarriers: *const VkImageMemoryBarrier);
        vkCmdCopyBufferToImage(commandBuffer: VkCommandBuffer, srcBuffer: VkBuffer, dstImage: VkImage, dstImageLayout: VkImageLayout, regionCount: u32, pRegions: *const VkBufferImageCopy);
        vkCmdClearColorImage(commandBuffer: VkCommandBuffer, image: VkImage, imageLayout: VkImageLayout, pColor: *const VkClearValue, rangeCount: u32, pRanges: *const VkImageSubresourceRange);
        vkCmdBlitImage(commandBuffer: VkCommandBuffer, srcImage: VkImage, srcImageLayout: VkImageLayout, dstImage: VkImage, dstImageLayout: VkImageLayout, regionCount: u32, pRegions: *const VkImageBlit, filter: i32);
        vkCmdCopyImageToBuffer(commandBuffer: VkCommandBuffer, srcImage: VkImage, srcImageLayout: VkImageLayout, dstBuffer: VkBuffer, regionCount: u32, pRegions: *const VkBufferImageCopy);

        vkCreateQueryPool(device: VkDevice, pCreateInfo: *const VkQueryPoolCreateInfo, pAllocator: *const VkAllocationCallbacks, pQueryPool: *mut VkQueryPool) -> VkResult;
        vkDestroyQueryPool(device: VkDevice, queryPool: VkQueryPool, pAllocator: *const VkAllocationCallbacks);
        vkGetQueryPoolResults(device: VkDevice, queryPool: VkQueryPool, firstQuery: u32, queryCount: u32, dataSize: usize, pData: *mut c_void, stride: VkDeviceSize, flags: VkFlags) -> VkResult;
        vkCmdResetQueryPool(commandBuffer: VkCommandBuffer, queryPool: VkQueryPool, firstQuery: u32, queryCount: u32);
        vkCmdWriteTimestamp(commandBuffer: VkCommandBuffer, pipelineStage: VkFlags, queryPool: VkQueryPool, query: u32);
    }
);

vk_functions!(
    /// VK_EXT_calibrated_timestamps (loaded through the instance).
    CalibratedTimestampFunctions {
        vkGetPhysicalDeviceCalibrateableTimeDomainsEXT(physicalDevice: VkPhysicalDevice, pTimeDomainCount: *mut u32, pTimeDomains: *mut VkTimeDomainEXT) -> VkResult;
        vkGetCalibratedTimestampsEXT(device: VkDevice, timestampCount: u32, pTimestampInfos: *const VkCalibratedTimestampInfoEXT, pTimestamps: *mut u64, pMaxDeviation: *mut u64) -> VkResult;
    }
);

vk_functions!(
    /// VK_KHR_swapchain.
    SwapchainFunctions {
        vkCreateSwapchainKHR(device: VkDevice, pCreateInfo: *const VkSwapchainCreateInfoKHR, pAllocator: *const VkAllocationCallbacks, pSwapchain: *mut VkSwapchainKHR) -> VkResult;
        vkDestroySwapchainKHR(device: VkDevice, swapchain: VkSwapchainKHR, pAllocator: *const VkAllocationCallbacks);
        vkGetSwapchainImagesKHR(device: VkDevice, swapchain: VkSwapchainKHR, pSwapchainImageCount: *mut u32, pSwapchainImages: *mut VkImage) -> VkResult;
        vkAcquireNextImageKHR(device: VkDevice, swapchain: VkSwapchainKHR, timeout: u64, semaphore: VkSemaphore, fence: VkFence, pImageIndex: *mut u32) -> VkResult;
        vkQueuePresentKHR(queue: VkQueue, pPresentInfo: *const VkPresentInfoKHR) -> VkResult;
    }
);
