//! Loads the Direct3D DLLs at run time. All the linking of this crate is
//! here: nothing else names a DLL.
//!
//! - `d3d12.dll` and `dxgi.dll` are part of Windows 10 and later. They are
//!   still opened at run time (not imported by the program), so a program
//!   starts on a machine without them and [`Direct3D::get`] returns an error
//!   the app can answer with another renderer.
//! - `d3dcompiler_47.dll` (the HLSL compiler, also part of Windows) is
//!   opened only when a shader must be compiled: never with the
//!   `precompiled-shaders` feature or when the shader cache has it.
//!
//! Each DLL is a table of function pointers that is filled once. This is
//! the shape of `rf-syslib` (one table per library, filled by loading or by
//! linking). When that crate is in the workspace, the two tables below
//! become two `syslib!` blocks and `open` and `symbol` go away.
//!
//! The DLLs are never closed.

use crate::sys::*;
use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

/// Open a DLL of Windows by name.
fn open(name: &str) -> Result<*mut c_void, String> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` is a valid, null-ended UTF-16 string.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() { Err(format!("cannot load {name}")) } else { Ok(handle) }
}

/// The address of a function of an open DLL.
fn symbol(library: *mut c_void, dll: &str, name: &CStr) -> Result<*mut c_void, String> {
    // SAFETY: the handle came from LoadLibraryW and is never freed.
    let p = unsafe { GetProcAddress(library, name.as_ptr()) };
    if p.is_null() { Err(format!("{dll} has no function {}", name.to_string_lossy())) } else { Ok(p) }
}

/// Declares a table of DLL functions and a `get()` that fills it once.
macro_rules! dll_table {
    ($(#[$meta:meta])* $table:ident { $($dll:literal { $(fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty;)* })* }) => {
        $(#[$meta])*
        #[allow(non_snake_case)]
        pub struct $table {
            $($(pub $name: unsafe extern "system" fn($($ty),*) -> $ret,)*)*
        }

        // SAFETY: only addresses of functions that may be called from any thread.
        unsafe impl Send for $table {}
        unsafe impl Sync for $table {}

        impl $table {
            /// The table, loaded on the first call. The error is kept too.
            pub fn get() -> Result<&'static $table, String> {
                static TABLE: OnceLock<Result<$table, String>> = OnceLock::new();
                TABLE
                    .get_or_init(|| {
                        Ok($table {
                            $($($name: {
                                let library = open($dll)?;
                                let name = concat!(stringify!($name), "\0");
                                let p = symbol(library, $dll, CStr::from_bytes_with_nul(name.as_bytes()).expect("ends with NUL"))?;
                                // SAFETY: `p` is the address of this function
                                // and the DLL is never closed. The signature
                                // is the one in the Windows headers.
                                unsafe { std::mem::transmute::<*mut c_void, unsafe extern "system" fn($($ty),*) -> $ret>(p) }
                            },)*)*
                        })
                    })
                    .as_ref()
                    .map_err(|e| e.clone())
            }
        }
    };
}

dll_table!(
    /// The entry points of Direct3D 12 and DXGI. Everything else is a
    /// method of the COM objects these give.
    Direct3D {
        "d3d12.dll" {
            fn D3D12CreateDevice(adapter: *mut c_void, minimum_level: i32, riid: *const GUID, device: *mut *mut c_void) -> HRESULT;
            fn D3D12GetDebugInterface(riid: *const GUID, debug: *mut *mut c_void) -> HRESULT;
            fn D3D12SerializeRootSignature(desc: *const D3D12_ROOT_SIGNATURE_DESC, version: i32, blob: *mut *mut c_void, error: *mut *mut c_void) -> HRESULT;
        }
        "dxgi.dll" {
            fn CreateDXGIFactory2(flags: u32, riid: *const GUID, factory: *mut *mut c_void) -> HRESULT;
        }
    }
);

dll_table!(
    /// The HLSL compiler.
    Compiler {
        "d3dcompiler_47.dll" {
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
);
