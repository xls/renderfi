//! Direct3D 12 and DXGI bindings: only the types and methods this backend
//! uses.
//!
//! Written by hand, but mechanical: every name, field and field order is the
//! one in the Windows headers (`d3d12.h`, `dxgi1_6.h`, `d3dcommon.h`).
//!
//! - A COM interface is a pointer to a table of function pointers (the
//!   vtable). `com_interface!` declares an interface as a list of
//!   `slot method(arguments) -> result;` lines. The slot is the method's
//!   place in the vtable, counted from 0 as in the C part of the headers
//!   (`QueryInterface` is 0). Only the methods we call are listed.
//! - [`Com`] owns one reference to an interface and releases it on drop.
//! - Methods that return a struct (`GetCPUDescriptorHandleForHeapStart`)
//!   take a hidden pointer to the result as their first argument. That is
//!   the C++ calling convention of Windows for member functions.
//! - `extern "system"` is the calling convention of the Windows API.

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code, clippy::too_many_arguments, clippy::missing_safety_doc, clippy::upper_case_acronyms)]

use std::ffi::{c_char, c_void};
use std::ptr::{NonNull, null_mut};

pub type HRESULT = i32;
pub type BOOL = i32;
pub type HANDLE = *mut c_void;
pub type HWND = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// A GUID from the number written like in the headers:
/// `guid(0x189819f1_1db6_4b57_be54_1821339b85f7)`.
pub const fn guid(v: u128) -> GUID {
    GUID { data1: (v >> 96) as u32, data2: (v >> 80) as u16, data3: (v >> 64) as u16, data4: (v as u64).to_be_bytes() }
}

/// True for an `HRESULT` that means success.
pub const fn succeeded(hr: HRESULT) -> bool {
    hr >= 0
}

pub const DXGI_STATUS_OCCLUDED: HRESULT = 0x087A_0001;
pub const DXGI_ERROR_NOT_FOUND: HRESULT = 0x887A_0002_u32 as i32;
pub const DXGI_ERROR_DEVICE_REMOVED: HRESULT = 0x887A_0005_u32 as i32;
pub const DXGI_ERROR_DEVICE_RESET: HRESULT = 0x887A_0007_u32 as i32;

// ---- COM ---------------------------------------------------------------------

/// A COM interface: a struct whose first field is the vtable pointer.
///
/// # Safety
/// `IID` must be the interface's id and the methods must match its vtable.
pub unsafe trait Interface {
    const IID: GUID;
}

/// Declares a COM interface and the methods we call, by vtable slot.
macro_rules! com_interface {
    ($(#[$meta:meta])* $name:ident($iid:literal) {
        $($slot:literal $method:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)?;)*
    }) => {
        $(#[$meta])*
        #[repr(C)]
        pub struct $name {
            vtbl: *const *const c_void,
        }
        unsafe impl Interface for $name {
            const IID: GUID = guid($iid);
        }
        impl $name {
            $(
                #[inline]
                pub unsafe fn $method(&self $(, $arg: $ty)*) $(-> $ret)? {
                    // SAFETY: slot and signature are the ones of the Windows
                    // headers; the caller keeps the rules of the method.
                    unsafe {
                        let f: unsafe extern "system" fn(*const $name $(, $ty)*) $(-> $ret)? = std::mem::transmute(*self.vtbl.add($slot));
                        f(self $(, $arg)*)
                    }
                }
            )*
        }
    };
}

com_interface!(
    /// The base of every COM interface.
    IUnknown(0x00000000_0000_0000_c000_000000000046) {
        0 QueryInterface(riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
        1 AddRef() -> u32;
        2 Release() -> u32;
    }
);

/// One owned reference to a COM object. Released on drop.
pub struct Com<T: Interface>(NonNull<T>);

// SAFETY: Direct3D 12 and DXGI objects may be used from any thread. The
// renderer's `&mut self` API gives the one caller at a time some need.
unsafe impl<T: Interface> Send for Com<T> {}
unsafe impl<T: Interface> Sync for Com<T> {}

impl<T: Interface> Com<T> {
    /// Take over the reference a COM call returned. `None` for null.
    ///
    /// # Safety
    /// `ptr` must be null or a valid `T` whose reference the caller owns.
    pub unsafe fn from_raw(ptr: *mut c_void) -> Option<Com<T>> {
        NonNull::new(ptr as *mut T).map(Com)
    }

    pub fn as_ptr(&self) -> *const T {
        self.0.as_ptr()
    }

    /// The pointer as `void*`, for arguments typed `IUnknown*`.
    pub fn as_raw(&self) -> *mut c_void {
        self.0.as_ptr() as *mut c_void
    }

    fn unknown(&self) -> &IUnknown {
        // SAFETY: every COM interface starts with the IUnknown vtable.
        unsafe { &*(self.0.as_ptr() as *const IUnknown) }
    }

    /// Another interface of the same object (`QueryInterface`).
    pub fn cast<U: Interface>(&self) -> Option<Com<U>> {
        let mut out = null_mut();
        // SAFETY: a valid object; `out` gets an owned reference or null.
        unsafe {
            let hr = self.unknown().QueryInterface(&U::IID, &mut out);
            if succeeded(hr) { Com::from_raw(out) } else { None }
        }
    }
}

impl<T: Interface> std::ops::Deref for Com<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: we own a reference, so the object is alive.
        unsafe { self.0.as_ref() }
    }
}

impl<T: Interface> Clone for Com<T> {
    fn clone(&self) -> Self {
        // SAFETY: a valid object.
        unsafe { self.unknown().AddRef() };
        Com(self.0)
    }
}

impl<T: Interface> Drop for Com<T> {
    fn drop(&mut self) {
        // SAFETY: we own one reference.
        unsafe { self.unknown().Release() };
    }
}

// ---- constants ---------------------------------------------------------------

pub const D3D_FEATURE_LEVEL_11_0: i32 = 0xb000;
pub const D3D_ROOT_SIGNATURE_VERSION_1_0: i32 = 1;

pub const DXGI_FORMAT_UNKNOWN: i32 = 0;
pub const DXGI_FORMAT_R32G32B32A32_FLOAT: i32 = 2;
pub const DXGI_FORMAT_R32G32B32_FLOAT: i32 = 6;
pub const DXGI_FORMAT_R32G32_FLOAT: i32 = 16;
pub const DXGI_FORMAT_R32G32_UINT: i32 = 17;
pub const DXGI_FORMAT_R8G8B8A8_UNORM: i32 = 28;
pub const DXGI_FORMAT_R16G16_UINT: i32 = 36;
pub const DXGI_FORMAT_D32_FLOAT: i32 = 40;
pub const DXGI_FORMAT_R32_UINT: i32 = 42;
pub const DXGI_FORMAT_R8_UNORM: i32 = 61;
pub const DXGI_FORMAT_B8G8R8A8_UNORM: i32 = 87;

pub const DXGI_CREATE_FACTORY_DEBUG: u32 = 1;
pub const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
pub const DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE: i32 = 2;
pub const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;
pub const DXGI_SCALING_STRETCH: i32 = 0;
/// The buffer is shown 1:1 at the top-left corner of the window, never
/// scaled to the window size (flip model only).
pub const DXGI_SCALING_NONE: i32 = 1;
pub const DXGI_SWAP_EFFECT_FLIP_DISCARD: i32 = 4;
pub const DXGI_ALPHA_MODE_PREMULTIPLIED: i32 = 1;
pub const DXGI_ALPHA_MODE_IGNORE: i32 = 3;
pub const DXGI_MWA_NO_ALT_ENTER: u32 = 2;

pub const D3D12_COMMAND_LIST_TYPE_DIRECT: i32 = 0;

pub const D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV: i32 = 0;
pub const D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER: i32 = 1;
pub const D3D12_DESCRIPTOR_HEAP_TYPE_RTV: i32 = 2;
pub const D3D12_DESCRIPTOR_HEAP_TYPE_DSV: i32 = 3;
pub const D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE: u32 = 1;

pub const D3D12_HEAP_TYPE_DEFAULT: i32 = 1;
pub const D3D12_HEAP_TYPE_UPLOAD: i32 = 2;
pub const D3D12_HEAP_TYPE_READBACK: i32 = 3;

pub const D3D12_RESOURCE_DIMENSION_BUFFER: i32 = 1;
pub const D3D12_RESOURCE_DIMENSION_TEXTURE2D: i32 = 3;
pub const D3D12_TEXTURE_LAYOUT_ROW_MAJOR: i32 = 1;
pub const D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET: u32 = 1;
pub const D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL: u32 = 2;

pub const D3D12_RESOURCE_STATE_COMMON: u32 = 0;
pub const D3D12_RESOURCE_STATE_RENDER_TARGET: u32 = 0x4;
pub const D3D12_RESOURCE_STATE_DEPTH_WRITE: u32 = 0x10;
pub const D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE: u32 = 0x80;
pub const D3D12_RESOURCE_STATE_COPY_DEST: u32 = 0x400;
pub const D3D12_RESOURCE_STATE_COPY_SOURCE: u32 = 0x800;
pub const D3D12_RESOURCE_STATE_RESOLVE_DEST: u32 = 0x1000;
pub const D3D12_RESOURCE_STATE_RESOLVE_SOURCE: u32 = 0x2000;
pub const D3D12_RESOURCE_STATE_GENERIC_READ: u32 = 0x1 | 0x2 | 0x40 | 0x80 | 0x200 | 0x800;
pub const D3D12_RESOURCE_STATE_PRESENT: u32 = 0;

pub const D3D12_RESOURCE_BARRIER_TYPE_TRANSITION: i32 = 0;
pub const D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES: u32 = 0xffff_ffff;

pub const D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX: i32 = 0;
pub const D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT: i32 = 1;
/// Rows of texture data in a buffer start at multiples of this.
pub const D3D12_TEXTURE_DATA_PITCH_ALIGNMENT: usize = 256;
/// Texture data in a buffer starts at multiples of this.
pub const D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT: usize = 512;

pub const D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE: i32 = 0;
pub const D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS: i32 = 1;
pub const D3D12_ROOT_PARAMETER_TYPE_CBV: i32 = 2;
pub const D3D12_ROOT_PARAMETER_TYPE_SRV: i32 = 3;
pub const D3D12_SHADER_VISIBILITY_ALL: i32 = 0;
pub const D3D12_SHADER_VISIBILITY_VERTEX: i32 = 1;
pub const D3D12_SHADER_VISIBILITY_PIXEL: i32 = 5;
pub const D3D12_DESCRIPTOR_RANGE_TYPE_SRV: i32 = 0;
pub const D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER: i32 = 3;
pub const D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT: u32 = 1;
pub const D3D12_FILTER_MIN_MAG_MIP_POINT: i32 = 0;
pub const D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT: i32 = 0x14;
pub const D3D12_FILTER_MIN_MAG_MIP_LINEAR: i32 = 0x15;
pub const D3D12_TEXTURE_ADDRESS_MODE_WRAP: i32 = 1;
pub const D3D12_TEXTURE_ADDRESS_MODE_MIRROR: i32 = 2;
pub const D3D12_TEXTURE_ADDRESS_MODE_CLAMP: i32 = 3;
pub const D3D12_COMPARISON_FUNC_NEVER: i32 = 1;
pub const D3D12_COMPARISON_FUNC_LESS_EQUAL: i32 = 4;
pub const D3D12_COMPARISON_FUNC_ALWAYS: i32 = 8;
pub const D3D12_FLOAT32_MAX: f32 = 3.402_823_5e38;

pub const D3D12_SRV_DIMENSION_TEXTURE2D: i32 = 4;
pub const D3D12_RTV_DIMENSION_TEXTURE2D: i32 = 4;
pub const D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING: u32 = 0x1688;

pub const D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA: i32 = 0;
pub const D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA: i32 = 1;
pub const D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE: i32 = 3;
pub const D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST: i32 = 4;
pub const D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP: i32 = 5;

pub const D3D12_BLEND_ONE: i32 = 2;
pub const D3D12_BLEND_INV_SRC_ALPHA: i32 = 6;
pub const D3D12_BLEND_INV_SRC1_COLOR: i32 = 17;
pub const D3D12_BLEND_INV_SRC1_ALPHA: i32 = 19;
pub const D3D12_BLEND_OP_ADD: i32 = 1;
pub const D3D12_COLOR_WRITE_ENABLE_ALL: u8 = 15;
pub const D3D12_FILL_MODE_SOLID: i32 = 3;
pub const D3D12_CULL_MODE_NONE: i32 = 1;
pub const D3D12_CULL_MODE_FRONT: i32 = 2;
pub const D3D12_CULL_MODE_BACK: i32 = 3;
pub const D3D12_DEPTH_WRITE_MASK_ZERO: i32 = 0;
pub const D3D12_DEPTH_WRITE_MASK_ALL: i32 = 1;
pub const D3D12_CLEAR_FLAG_DEPTH: u32 = 1;

pub const D3D12_QUERY_HEAP_TYPE_TIMESTAMP: i32 = 1;
pub const D3D12_QUERY_TYPE_TIMESTAMP: i32 = 2;
pub const D3D12_RESOLVE_MODE_AVERAGE: i32 = 3;

pub const D3D12_MESSAGE_SEVERITY_CORRUPTION: i32 = 0;
pub const D3D12_MESSAGE_SEVERITY_ERROR: i32 = 1;
pub const D3D12_MESSAGE_SEVERITY_WARNING: i32 = 2;

// ---- structs -----------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_SAMPLE_DESC {
    pub Count: u32,
    pub Quality: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_ADAPTER_DESC1 {
    pub Description: [u16; 128],
    pub VendorId: u32,
    pub DeviceId: u32,
    pub SubSysId: u32,
    pub Revision: u32,
    pub DedicatedVideoMemory: usize,
    pub DedicatedSystemMemory: usize,
    pub SharedSystemMemory: usize,
    pub AdapterLuid: [u32; 2],
    pub Flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_SWAP_CHAIN_DESC1 {
    pub Width: u32,
    pub Height: u32,
    pub Format: i32,
    pub Stereo: BOOL,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub BufferUsage: u32,
    pub BufferCount: u32,
    pub Scaling: i32,
    pub SwapEffect: i32,
    pub AlphaMode: i32,
    pub Flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_COMMAND_QUEUE_DESC {
    pub Type: i32,
    pub Priority: i32,
    pub Flags: u32,
    pub NodeMask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_DESCRIPTOR_HEAP_DESC {
    pub Type: i32,
    pub NumDescriptors: u32,
    pub Flags: u32,
    pub NodeMask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct D3D12_CPU_DESCRIPTOR_HANDLE {
    pub ptr: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct D3D12_GPU_DESCRIPTOR_HANDLE {
    pub ptr: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_HEAP_PROPERTIES {
    pub Type: i32,
    pub CPUPageProperty: i32,
    pub MemoryPoolPreference: i32,
    pub CreationNodeMask: u32,
    pub VisibleNodeMask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_RESOURCE_DESC {
    pub Dimension: i32,
    pub Alignment: u64,
    pub Width: u64,
    pub Height: u32,
    pub DepthOrArraySize: u16,
    pub MipLevels: u16,
    pub Format: i32,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub Layout: i32,
    pub Flags: u32,
}

/// `D3D12_CLEAR_VALUE`. The union of the header (a color, or depth and
/// stencil) is the four floats: depth is `Color[0]`, stencil stays 0.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_CLEAR_VALUE {
    pub Format: i32,
    pub Color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_RANGE {
    pub Begin: usize,
    pub End: usize,
}

/// `D3D12_RESOURCE_BARRIER` with the `Transition` member of its union (the
/// largest one; the padding keeps the size of the header's struct).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_RESOURCE_BARRIER {
    pub Type: i32,
    pub Flags: i32,
    pub pResource: *const ID3D12Resource,
    pub Subresource: u32,
    pub StateBefore: u32,
    pub StateAfter: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_VIEWPORT {
    pub TopLeftX: f32,
    pub TopLeftY: f32,
    pub Width: f32,
    pub Height: f32,
    pub MinDepth: f32,
    pub MaxDepth: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_VERTEX_BUFFER_VIEW {
    pub BufferLocation: u64,
    pub SizeInBytes: u32,
    pub StrideInBytes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_INDEX_BUFFER_VIEW {
    pub BufferLocation: u64,
    pub SizeInBytes: u32,
    pub Format: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_SHADER_BYTECODE {
    pub pShaderBytecode: *const c_void,
    pub BytecodeLength: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_INPUT_ELEMENT_DESC {
    pub SemanticName: *const c_char,
    pub SemanticIndex: u32,
    pub Format: i32,
    pub InputSlot: u32,
    pub AlignedByteOffset: u32,
    pub InputSlotClass: i32,
    pub InstanceDataStepRate: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_STREAM_OUTPUT_DESC {
    pub pSODeclaration: *const c_void,
    pub NumEntries: u32,
    pub pBufferStrides: *const u32,
    pub NumStrides: u32,
    pub RasterizedStream: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_RENDER_TARGET_BLEND_DESC {
    pub BlendEnable: BOOL,
    pub LogicOpEnable: BOOL,
    pub SrcBlend: i32,
    pub DestBlend: i32,
    pub BlendOp: i32,
    pub SrcBlendAlpha: i32,
    pub DestBlendAlpha: i32,
    pub BlendOpAlpha: i32,
    pub LogicOp: i32,
    pub RenderTargetWriteMask: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_BLEND_DESC {
    pub AlphaToCoverageEnable: BOOL,
    pub IndependentBlendEnable: BOOL,
    pub RenderTarget: [D3D12_RENDER_TARGET_BLEND_DESC; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_RASTERIZER_DESC {
    pub FillMode: i32,
    pub CullMode: i32,
    pub FrontCounterClockwise: BOOL,
    pub DepthBias: i32,
    pub DepthBiasClamp: f32,
    pub SlopeScaledDepthBias: f32,
    pub DepthClipEnable: BOOL,
    pub MultisampleEnable: BOOL,
    pub AntialiasedLineEnable: BOOL,
    pub ForcedSampleCount: u32,
    pub ConservativeRaster: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_DEPTH_STENCILOP_DESC {
    pub StencilFailOp: i32,
    pub StencilDepthFailOp: i32,
    pub StencilPassOp: i32,
    pub StencilFunc: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_DEPTH_STENCIL_DESC {
    pub DepthEnable: BOOL,
    pub DepthWriteMask: i32,
    pub DepthFunc: i32,
    pub StencilEnable: BOOL,
    pub StencilReadMask: u8,
    pub StencilWriteMask: u8,
    pub FrontFace: D3D12_DEPTH_STENCILOP_DESC,
    pub BackFace: D3D12_DEPTH_STENCILOP_DESC,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_INPUT_LAYOUT_DESC {
    pub pInputElementDescs: *const D3D12_INPUT_ELEMENT_DESC,
    pub NumElements: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_CACHED_PIPELINE_STATE {
    pub pCachedBlob: *const c_void,
    pub CachedBlobSizeInBytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_GRAPHICS_PIPELINE_STATE_DESC {
    pub pRootSignature: *const ID3D12RootSignature,
    pub VS: D3D12_SHADER_BYTECODE,
    pub PS: D3D12_SHADER_BYTECODE,
    pub DS: D3D12_SHADER_BYTECODE,
    pub HS: D3D12_SHADER_BYTECODE,
    pub GS: D3D12_SHADER_BYTECODE,
    pub StreamOutput: D3D12_STREAM_OUTPUT_DESC,
    pub BlendState: D3D12_BLEND_DESC,
    pub SampleMask: u32,
    pub RasterizerState: D3D12_RASTERIZER_DESC,
    pub DepthStencilState: D3D12_DEPTH_STENCIL_DESC,
    pub InputLayout: D3D12_INPUT_LAYOUT_DESC,
    pub IBStripCutValue: i32,
    pub PrimitiveTopologyType: i32,
    pub NumRenderTargets: u32,
    pub RTVFormats: [i32; 8],
    pub DSVFormat: i32,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub NodeMask: u32,
    pub CachedPSO: D3D12_CACHED_PIPELINE_STATE,
    pub Flags: i32,
}

impl Default for D3D12_GRAPHICS_PIPELINE_STATE_DESC {
    fn default() -> Self {
        // SAFETY: all zeros is a valid value: null pointers, zero numbers.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_DESCRIPTOR_RANGE {
    pub RangeType: i32,
    pub NumDescriptors: u32,
    pub BaseShaderRegister: u32,
    pub RegisterSpace: u32,
    pub OffsetInDescriptorsFromTableStart: u32,
}

/// The union in `D3D12_ROOT_PARAMETER`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union D3D12_ROOT_PARAMETER_u {
    pub DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE,
    pub Constants: D3D12_ROOT_CONSTANTS,
    pub Descriptor: D3D12_ROOT_DESCRIPTOR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_ROOT_DESCRIPTOR_TABLE {
    pub NumDescriptorRanges: u32,
    pub pDescriptorRanges: *const D3D12_DESCRIPTOR_RANGE,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_ROOT_CONSTANTS {
    pub ShaderRegister: u32,
    pub RegisterSpace: u32,
    pub Num32BitValues: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_ROOT_DESCRIPTOR {
    pub ShaderRegister: u32,
    pub RegisterSpace: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_ROOT_PARAMETER {
    pub ParameterType: i32,
    pub u: D3D12_ROOT_PARAMETER_u,
    pub ShaderVisibility: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_STATIC_SAMPLER_DESC {
    pub Filter: i32,
    pub AddressU: i32,
    pub AddressV: i32,
    pub AddressW: i32,
    pub MipLODBias: f32,
    pub MaxAnisotropy: u32,
    pub ComparisonFunc: i32,
    pub BorderColor: i32,
    pub MinLOD: f32,
    pub MaxLOD: f32,
    pub ShaderRegister: u32,
    pub RegisterSpace: u32,
    pub ShaderVisibility: i32,
}

/// A sampler in a descriptor heap (`ID3D12Device::CreateSampler`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_SAMPLER_DESC {
    pub Filter: i32,
    pub AddressU: i32,
    pub AddressV: i32,
    pub AddressW: i32,
    pub MipLODBias: f32,
    pub MaxAnisotropy: u32,
    pub ComparisonFunc: i32,
    pub BorderColor: [f32; 4],
    pub MinLOD: f32,
    pub MaxLOD: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_ROOT_SIGNATURE_DESC {
    pub NumParameters: u32,
    pub pParameters: *const D3D12_ROOT_PARAMETER,
    pub NumStaticSamplers: u32,
    pub pStaticSamplers: *const D3D12_STATIC_SAMPLER_DESC,
    pub Flags: u32,
}

/// `D3D12_SHADER_RESOURCE_VIEW_DESC` with the `Texture2D` member of its
/// union. `_union` gives the union the size and alignment of the header's
/// (its largest members are 24 bytes and hold a 64 bit number).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_SHADER_RESOURCE_VIEW_DESC {
    pub Format: i32,
    pub ViewDimension: i32,
    pub Shader4ComponentMapping: u32,
    pub Texture2D: D3D12_TEX2D_SRV,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Default)]
pub struct D3D12_TEX2D_SRV {
    pub MostDetailedMip: u32,
    pub MipLevels: u32,
    pub PlaneSlice: u32,
    pub ResourceMinLODClamp: f32,
    pub _union: [u32; 2],
}

/// `D3D12_RENDER_TARGET_VIEW_DESC` with the `Texture2D` member of its
/// union. `_union` gives the union the size of the header's (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_RENDER_TARGET_VIEW_DESC {
    pub Format: i32,
    pub ViewDimension: i32,
    pub Texture2D: D3D12_TEX2D_RTV,
    pub _union: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_TEX2D_RTV {
    pub MipSlice: u32,
    pub PlaneSlice: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_SUBRESOURCE_FOOTPRINT {
    pub Format: i32,
    pub Width: u32,
    pub Height: u32,
    pub Depth: u32,
    pub RowPitch: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
    pub Offset: u64,
    pub Footprint: D3D12_SUBRESOURCE_FOOTPRINT,
}

/// `D3D12_TEXTURE_COPY_LOCATION`. Its union is a placed footprint (for a
/// buffer) or a subresource index (for a texture): the index is then the
/// first four bytes, which is `PlacedFootprint.Offset` here.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_TEXTURE_COPY_LOCATION {
    pub pResource: *const ID3D12Resource,
    pub Type: i32,
    pub PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_BOX {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D12_QUERY_HEAP_DESC {
    pub Type: i32,
    pub Count: u32,
    pub NodeMask: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D12_MESSAGE {
    pub Category: i32,
    pub Severity: i32,
    pub ID: i32,
    pub pDescription: *const c_char,
    pub DescriptionByteLength: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D_SHADER_MACRO {
    pub Name: *const c_char,
    pub Definition: *const c_char,
}

// The sizes of the header's structs on 64 bit Windows.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<D3D12_RESOURCE_BARRIER>() == 32);
    assert!(size_of::<D3D12_RESOURCE_DESC>() == 56);
    assert!(size_of::<D3D12_GRAPHICS_PIPELINE_STATE_DESC>() == 656);
    assert!(size_of::<D3D12_ROOT_PARAMETER>() == 32);
    assert!(size_of::<D3D12_STATIC_SAMPLER_DESC>() == 52);
    assert!(size_of::<D3D12_SAMPLER_DESC>() == 52);
    assert!(size_of::<D3D12_SHADER_RESOURCE_VIEW_DESC>() == 40);
    assert!(size_of::<D3D12_TEXTURE_COPY_LOCATION>() == 48);
    assert!(size_of::<D3D12_CLEAR_VALUE>() == 20);
    assert!(size_of::<DXGI_ADAPTER_DESC1>() == 312);
    assert!(size_of::<D3D12_INPUT_ELEMENT_DESC>() == 32);
};

// ---- interfaces --------------------------------------------------------------

com_interface!(
    /// `ID3DBlob`: bytes a DLL gives back (shader bytecode, error text).
    ID3DBlob(0x8ba5fb08_5195_40e2_ac58_0d989c3a0102) {
        3 GetBufferPointer() -> *mut c_void;
        4 GetBufferSize() -> usize;
    }
);

com_interface!(ID3D12Debug(0x344488b7_6846_474b_b989_f027448245e0) {
    3 EnableDebugLayer();
});

com_interface!(
    /// The messages of the debug layer.
    ID3D12InfoQueue(0x0742a90b_c387_483f_b946_30a7e4e61458) {
        4 ClearStoredMessages();
        5 GetMessage(index: u64, message: *mut D3D12_MESSAGE, length: *mut usize) -> HRESULT;
        8 GetNumStoredMessages() -> u64;
    }
);

com_interface!(ID3D12Device(0x189819f1_1db6_4b57_be54_1821339b85f7) {
    8 CreateCommandQueue(desc: *const D3D12_COMMAND_QUEUE_DESC, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    9 CreateCommandAllocator(kind: i32, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    10 CreateGraphicsPipelineState(desc: *const D3D12_GRAPHICS_PIPELINE_STATE_DESC, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    12 CreateCommandList(node_mask: u32, kind: i32, allocator: *const ID3D12CommandAllocator, initial_state: *const c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    14 CreateDescriptorHeap(desc: *const D3D12_DESCRIPTOR_HEAP_DESC, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    15 GetDescriptorHandleIncrementSize(kind: i32) -> u32;
    16 CreateRootSignature(node_mask: u32, blob: *const c_void, length: usize, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    18 CreateShaderResourceView(resource: *const ID3D12Resource, desc: *const D3D12_SHADER_RESOURCE_VIEW_DESC, dest: D3D12_CPU_DESCRIPTOR_HANDLE);
    20 CreateRenderTargetView(resource: *const ID3D12Resource, desc: *const c_void, dest: D3D12_CPU_DESCRIPTOR_HANDLE);
    21 CreateDepthStencilView(resource: *const ID3D12Resource, desc: *const c_void, dest: D3D12_CPU_DESCRIPTOR_HANDLE);
    22 CreateSampler(desc: *const D3D12_SAMPLER_DESC, dest: D3D12_CPU_DESCRIPTOR_HANDLE);
    27 CreateCommittedResource(heap: *const D3D12_HEAP_PROPERTIES, heap_flags: u32, desc: *const D3D12_RESOURCE_DESC, initial_state: u32, clear: *const D3D12_CLEAR_VALUE, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    36 CreateFence(initial: u64, flags: u32, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    37 GetDeviceRemovedReason() -> HRESULT;
    39 CreateQueryHeap(desc: *const D3D12_QUERY_HEAP_DESC, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
});

com_interface!(ID3D12CommandQueue(0x0ec870a6_5d7e_4c22_8cfc_5baae07616ed) {
    10 ExecuteCommandLists(count: u32, lists: *const *const ID3D12GraphicsCommandList);
    14 Signal(fence: *const ID3D12Fence, value: u64) -> HRESULT;
    16 GetTimestampFrequency(frequency: *mut u64) -> HRESULT;
    17 GetClockCalibration(gpu: *mut u64, cpu: *mut u64) -> HRESULT;
});

com_interface!(ID3D12CommandAllocator(0x6102dee4_af59_4b09_b999_b44d73f09b24) {
    8 Reset() -> HRESULT;
});

com_interface!(ID3D12Fence(0x0a753dcf_c4d8_4b91_adf6_be5a60d95a76) {
    8 GetCompletedValue() -> u64;
    9 SetEventOnCompletion(value: u64, event: HANDLE) -> HRESULT;
});

com_interface!(ID3D12Resource(0x696442be_a72e_4059_bc79_5b5c98040fad) {
    8 Map(subresource: u32, read_range: *const D3D12_RANGE, data: *mut *mut c_void) -> HRESULT;
    9 Unmap(subresource: u32, written_range: *const D3D12_RANGE);
    11 GetGPUVirtualAddress() -> u64;
});

com_interface!(ID3D12DescriptorHeap(0x8efb471d_616c_4f49_90f7_127bb763fa51) {
    9 GetCPUDescriptorHandleForHeapStart(out: *mut D3D12_CPU_DESCRIPTOR_HANDLE) -> *mut D3D12_CPU_DESCRIPTOR_HANDLE;
    10 GetGPUDescriptorHandleForHeapStart(out: *mut D3D12_GPU_DESCRIPTOR_HANDLE) -> *mut D3D12_GPU_DESCRIPTOR_HANDLE;
});

com_interface!(ID3D12RootSignature(0xc54a6b66_72df_4ee8_8be5_a946a1429214) {});
com_interface!(ID3D12PipelineState(0x765a30f3_f624_4c6f_a828_ace948622445) {});
com_interface!(ID3D12QueryHeap(0x0d9658ae_ed45_469e_a61d_970ec583cab4) {});

com_interface!(ID3D12GraphicsCommandList(0x5b160d0f_ac1b_4185_8ba8_b3ae42a5a455) {
    9 Close() -> HRESULT;
    10 Reset(allocator: *const ID3D12CommandAllocator, initial_state: *const c_void) -> HRESULT;
    12 DrawInstanced(vertex_count: u32, instance_count: u32, first_vertex: u32, first_instance: u32);
    13 DrawIndexedInstanced(index_count: u32, instance_count: u32, first_index: u32, base_vertex: i32, first_instance: u32);
    16 CopyTextureRegion(dst: *const D3D12_TEXTURE_COPY_LOCATION, x: u32, y: u32, z: u32, src: *const D3D12_TEXTURE_COPY_LOCATION, src_box: *const D3D12_BOX);
    20 IASetPrimitiveTopology(topology: i32);
    21 RSSetViewports(count: u32, viewports: *const D3D12_VIEWPORT);
    22 RSSetScissorRects(count: u32, rects: *const D3D12_RECT);
    25 SetPipelineState(state: *const ID3D12PipelineState);
    26 ResourceBarrier(count: u32, barriers: *const D3D12_RESOURCE_BARRIER);
    28 SetDescriptorHeaps(count: u32, heaps: *const *const ID3D12DescriptorHeap);
    30 SetGraphicsRootSignature(signature: *const ID3D12RootSignature);
    32 SetGraphicsRootDescriptorTable(index: u32, base: D3D12_GPU_DESCRIPTOR_HANDLE);
    36 SetGraphicsRoot32BitConstants(index: u32, count: u32, data: *const c_void, offset: u32);
    38 SetGraphicsRootConstantBufferView(index: u32, location: u64);
    40 SetGraphicsRootShaderResourceView(index: u32, location: u64);
    43 IASetIndexBuffer(view: *const D3D12_INDEX_BUFFER_VIEW);
    44 IASetVertexBuffers(first_slot: u32, count: u32, views: *const D3D12_VERTEX_BUFFER_VIEW);
    46 OMSetRenderTargets(count: u32, targets: *const D3D12_CPU_DESCRIPTOR_HANDLE, single_range: BOOL, depth: *const D3D12_CPU_DESCRIPTOR_HANDLE);
    47 ClearDepthStencilView(view: D3D12_CPU_DESCRIPTOR_HANDLE, flags: u32, depth: f32, stencil: u8, rect_count: u32, rects: *const D3D12_RECT);
    48 ClearRenderTargetView(view: D3D12_CPU_DESCRIPTOR_HANDLE, color: *const [f32; 4], rect_count: u32, rects: *const D3D12_RECT);
    53 EndQuery(heap: *const ID3D12QueryHeap, kind: i32, index: u32);
    54 ResolveQueryData(heap: *const ID3D12QueryHeap, kind: i32, first: u32, count: u32, dest: *const ID3D12Resource, offset: u64);
});

com_interface!(
    /// Windows 10 1703 and later. Every `ID3D12GraphicsCommandList` there
    /// is also one of these (`Com::cast`).
    ID3D12GraphicsCommandList1(0x553103fb_1fe7_4557_bb38_946d7d0e7ca7) {
        64 ResolveSubresourceRegion(dst: *const ID3D12Resource, dst_subresource: u32, x: u32, y: u32, src: *const ID3D12Resource, src_subresource: u32, src_rect: *const D3D12_RECT, format: i32, mode: i32);
    }
);

com_interface!(IDXGIAdapter1(0x29038f61_3839_4626_91fd_086879011a05) {
    10 GetDesc1(desc: *mut DXGI_ADAPTER_DESC1) -> HRESULT;
});

com_interface!(
    /// Windows 10 and later: the adapter's memory use by this process.
    IDXGIAdapter3(0x645967a4_1392_4310_a798_8053ce3e93fd) {
        14 QueryVideoMemoryInfo(node: u32, group: i32, info: *mut DXGI_QUERY_VIDEO_MEMORY_INFO) -> HRESULT;
    }
);

/// `DXGI_MEMORY_SEGMENT_GROUP`: the GPU's own memory, or system memory it uses.
pub const DXGI_MEMORY_SEGMENT_GROUP_LOCAL: i32 = 0;
pub const DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_QUERY_VIDEO_MEMORY_INFO {
    pub Budget: u64,
    pub CurrentUsage: u64,
    pub AvailableForReservation: u64,
    pub CurrentReservation: u64,
}

com_interface!(IDXGIFactory4(0x1bc6ea02_ef36_464f_bf0c_21ca39e5168a) {
    8 MakeWindowAssociation(window: HWND, flags: u32) -> HRESULT;
    12 EnumAdapters1(index: u32, adapter: *mut *mut c_void) -> HRESULT;
    15 CreateSwapChainForHwnd(device: *mut c_void, window: HWND, desc: *const DXGI_SWAP_CHAIN_DESC1, fullscreen: *const c_void, restrict_to_output: *mut c_void, swapchain: *mut *mut c_void) -> HRESULT;
    24 CreateSwapChainForComposition(device: *mut c_void, desc: *const DXGI_SWAP_CHAIN_DESC1, restrict_to_output: *mut c_void, swapchain: *mut *mut c_void) -> HRESULT;
    27 EnumWarpAdapter(riid: *const GUID, adapter: *mut *mut c_void) -> HRESULT;
});

com_interface!(IDXGIFactory6(0xc1b6694f_ff09_44a9_b03c_77900a0a1d17) {
    29 EnumAdapterByGpuPreference(index: u32, preference: i32, riid: *const GUID, adapter: *mut *mut c_void) -> HRESULT;
});

// DirectComposition (dcomp.h): a tree of visuals that the desktop
// composes over a window. Only what a swapchain with alpha needs.
com_interface!(IDCompositionDevice(0xc37ea93a_e7aa_450d_b16f_9746cb0407f3) {
    3 Commit() -> HRESULT;
    6 CreateTargetForHwnd(window: HWND, topmost: BOOL, target: *mut *mut c_void) -> HRESULT;
    7 CreateVisual(visual: *mut *mut c_void) -> HRESULT;
});

com_interface!(IDCompositionTarget(0xeacdd04c_117e_4e17_88f4_d1b12b0e3d89) {
    3 SetRoot(visual: *mut c_void) -> HRESULT;
});

com_interface!(
    /// Slot 15: after the two `SetOffsetX`, `SetOffsetY`, `SetTransform`
    /// and `SetClip` each, `SetTransformParent`, `SetEffect`,
    /// `SetBitmapInterpolationMode` and `SetBorderMode`.
    IDCompositionVisual(0x4d93059d_097b_4651_9a60_f0f25116e2f3) {
        15 SetContent(content: *mut c_void) -> HRESULT;
    }
);

com_interface!(
    /// What `CreateSwapChainForHwnd` returns.
    IDXGISwapChain1(0x790a45f7_0d42_4876_983a_0a55cfe6f4aa) {}
);

com_interface!(IDXGISwapChain3(0x94d99bdb_f1f8_4ab0_b236_7da0170edab1) {
    8 Present(sync_interval: u32, flags: u32) -> HRESULT;
    9 GetBuffer(index: u32, riid: *const GUID, surface: *mut *mut c_void) -> HRESULT;
    13 ResizeBuffers(count: u32, width: u32, height: u32, format: i32, flags: u32) -> HRESULT;
    31 SetMaximumFrameLatency(frames: u32) -> HRESULT;
    33 GetFrameLatencyWaitableObject() -> *mut c_void;
    36 GetCurrentBackBufferIndex() -> u32;
});

// ---- kernel32 ----------------------------------------------------------------

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn QueryPerformanceCounter(count: *mut i64) -> BOOL;
    pub fn CloseHandle(handle: *mut c_void) -> BOOL;
    pub fn QueryPerformanceFrequency(frequency: *mut i64) -> BOOL;
}

/// The swapchain has a handle that is signaled when it can take a new
/// frame (`GetFrameLatencyWaitableObject`). Needed at creation and at
/// every `ResizeBuffers`.
pub const DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT: u32 = 0x40;
