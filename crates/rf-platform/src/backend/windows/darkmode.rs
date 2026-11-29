//! Dark mode of the system UI of the process: the common dialogs (open
//! and save), menus and scroll bars.
//!
//! Windows draws them dark only when the process asks for it. There is
//! no documented call for this. The calls are two exports of
//! `uxtheme.dll` that have no names, only ordinals (Chromium, Firefox
//! and VS Code use them too):
//!
//! - 135: `SetPreferredAppMode(mode)` (Windows 10 version 1903 and
//!   later). On version 1809 the same ordinal is
//!   `AllowDarkModeForApp(BOOL)`.
//! - 136: `FlushMenuThemes()`.
//!
//! The mode is per process, so the dialogs that run on a worker thread
//! have it too. When Windows is too old, or the export is missing, we do
//! nothing and the dialogs stay light.

use std::ffi::c_void;

use crate::app_mode::{argument, mode_for, supported};
use crate::utf16::to_wide;

#[repr(C)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
}

const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

/// The build number of Windows. 0 when it is not known.
fn build_number() -> u32 {
    let mut info = OsVersionInfoW { size: size_of::<OsVersionInfoW>() as u32, major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
    // SAFETY: `info` has its size set; the call only fills it.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 { info.build } else { 0 }
}

/// Sets the dark mode of the system UI of this process and flushes the
/// menu themes. Does nothing when this Windows does not have the calls.
/// Call it before the first dialog or menu, and again when the app's
/// scheme changes.
pub fn set(scheme: Option<bool>) {
    let build = build_number();
    if !supported(build) {
        return;
    }
    let name = to_wide("uxtheme.dll");
    // SAFETY: `name` ends with a NUL. uxtheme.dll is a system library
    // that stays loaded for the whole process, so the functions stay
    // valid. The ordinals are passed as the low word of the name pointer,
    // as `GetProcAddress` wants. The signatures are those of the two
    // exports, see the top of this file.
    unsafe {
        let module = LoadLibraryExW(name.as_ptr(), 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return;
        }
        let set_mode = GetProcAddress(module, 135 as *const u8);
        if set_mode.is_null() {
            return;
        }
        let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
        set_mode(argument(build, mode_for(scheme)));
        let flush = GetProcAddress(module, 136 as *const u8);
        if !flush.is_null() {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}
