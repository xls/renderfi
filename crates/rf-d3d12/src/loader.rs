//! The Direct3D DLLs. All the linking of this crate is here: nothing else
//! names a DLL.
//!
//! Each DLL is an `rf_syslib` table of function pointers, filled once.
//!
//! - `d3d12.dll` and `dxgi.dll` are part of Windows 10 and later. They are
//!   still opened at run time (not imported by the program), so a program
//!   starts on a machine without them and `get()` returns an error the app
//!   can answer with another renderer.
//! - `d3dcompiler_47.dll` (the HLSL compiler, also part of Windows) is
//!   opened only when a shader must be compiled: never with the
//!   `precompiled-shaders` feature or when the shader cache has it.
//!
//! `rf_syslib` declares the functions as `extern "C"`. The Windows API is
//! `extern "system"`; on 64 bit Windows (x86-64 and ARM64, the targets of
//! this backend) the two are the same calling convention.

use crate::sys::*;
use std::ffi::{c_char, c_void};

#[cfg(not(target_pointer_width = "64"))]
compile_error!("rf-d3d12 supports 64 bit Windows only (see loader.rs)");

rf_syslib::syslib! {
    /// The entry points of Direct3D 12. Everything else is a method of the
    /// COM objects these give.
    pub struct D3d12Dll {
        dynamic: ["d3d12.dll"],
        fn D3D12CreateDevice(adapter: *mut c_void, minimum_level: i32, riid: *const GUID, device: *mut *mut c_void) -> HRESULT;
        fn D3D12GetDebugInterface(riid: *const GUID, debug: *mut *mut c_void) -> HRESULT;
        fn D3D12SerializeRootSignature(desc: *const D3D12_ROOT_SIGNATURE_DESC, version: i32, blob: *mut *mut c_void, error: *mut *mut c_void) -> HRESULT;
    }
}

rf_syslib::syslib! {
    /// The entry point of DXGI (adapters and swapchains).
    pub struct DxgiDll {
        dynamic: ["dxgi.dll"],
        fn CreateDXGIFactory2(flags: u32, riid: *const GUID, factory: *mut *mut c_void) -> HRESULT;
    }
}

rf_syslib::syslib! {
    /// DirectComposition: how a swapchain with alpha gets onto a window
    /// (Windows 8 and later). Opened only for a transparent window.
    pub struct DcompDll {
        dynamic: ["dcomp.dll"],
        fn DCompositionCreateDevice(dxgi_device: *mut c_void, riid: *const GUID, device: *mut *mut c_void) -> HRESULT;
    }
}

rf_syslib::syslib! {
    /// The HLSL compiler.
    pub struct CompilerDll {
        dynamic: ["d3dcompiler_47.dll"],
        fn D3DCompile(
            source: *const c_void,
            source_size: usize,
            source_name: *const c_char,
            defines: *const D3D_SHADER_MACRO,
            include: *mut c_void,
            entry_point: *const c_char,
            target: *const c_char,
            flags1: u32,
            flags2: u32,
            code: *mut *mut c_void,
            errors: *mut *mut c_void,
        ) -> HRESULT;
    }
}
