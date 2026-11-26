//! Loads the Vulkan library at run time, so a binary still starts on a
//! machine without Vulkan. All OS-specific code of this crate is here.

use std::ffi::{CStr, c_void};

/// An open Vulkan library. Closed on drop.
pub struct Library(*mut c_void);

impl Library {
    /// Open the first Vulkan library found on this OS.
    pub fn open() -> Result<Library, String> {
        for name in sys::NAMES {
            let handle = unsafe { sys::open(name) };
            if !handle.is_null() {
                return Ok(Library(handle));
            }
        }
        Err(format!("no Vulkan library found (tried {:?})", sys::NAMES))
    }

    /// The address of an exported function, or null.
    pub fn symbol(&self, name: &CStr) -> *const c_void {
        unsafe { sys::symbol(self.0, name) }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { sys::close(self.0) }
    }
}

#[cfg(unix)]
mod sys {
    use std::ffi::{CStr, c_char, c_int, c_void};

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub const NAMES: &[&CStr] = &[c"libvulkan.dylib", c"libvulkan.1.dylib", c"libMoltenVK.dylib"];
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    pub const NAMES: &[&CStr] = &[c"libvulkan.so.1", c"libvulkan.so"];

    const RTLD_NOW: c_int = 2;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    pub unsafe fn open(name: &CStr) -> *mut c_void {
        unsafe { dlopen(name.as_ptr(), RTLD_NOW) }
    }
    pub unsafe fn symbol(handle: *mut c_void, name: &CStr) -> *const c_void {
        unsafe { dlsym(handle, name.as_ptr()) }
    }
    pub unsafe fn close(handle: *mut c_void) {
        unsafe { dlclose(handle) };
    }
}

#[cfg(windows)]
mod sys {
    use std::ffi::{CStr, c_char, c_int, c_void};

    pub const NAMES: &[&CStr] = &[c"vulkan-1.dll"];

    unsafe extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> c_int;
    }

    pub unsafe fn open(name: &CStr) -> *mut c_void {
        unsafe { LoadLibraryA(name.as_ptr()) }
    }
    pub unsafe fn symbol(handle: *mut c_void, name: &CStr) -> *const c_void {
        unsafe { GetProcAddress(handle, name.as_ptr()) }
    }
    pub unsafe fn close(handle: *mut c_void) {
        unsafe { FreeLibrary(handle) };
    }
}
