//! The Win32 and COM declarations the Windows backend uses, by hand.
//!
//! COM interfaces are structs of function pointers in the order of the
//! Windows SDK headers. Slots we never call are `usize`, so the order and
//! size stay right without declaring every signature.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms, dead_code)]

use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};

pub type HRESULT = i32;
pub type HANDLE = isize;
pub type HWND = isize;
pub type HKEY = isize;
pub type BOOL = i32;
pub type PCWSTR = *const u16;
pub type PWSTR = *mut u16;
pub type Obj = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> GUID {
    GUID { data1, data2, data3, data4 }
}

pub const CLSID_FILE_OPEN_DIALOG: GUID = guid(0xDC1C5A9C, 0xE88A, 0x4DDE, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]);
pub const CLSID_FILE_SAVE_DIALOG: GUID = guid(0xC0B4E2F3, 0xBA21, 0x4773, [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B]);
pub const IID_IFILE_OPEN_DIALOG: GUID = guid(0xD57C7288, 0xD4AD, 0x4768, [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60]);
pub const IID_IFILE_SAVE_DIALOG: GUID = guid(0x84BCCD23, 0x5FDE, 0x4CDB, [0xAE, 0xA4, 0xAF, 0x64, 0xB8, 0x3D, 0x78, 0xAB]);
pub const IID_ISHELL_ITEM: GUID = guid(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);

pub const COINIT_APARTMENTTHREADED: u32 = 0x2;
pub const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
pub const CLSCTX_INPROC_SERVER: u32 = 0x1;

// IFileDialog options
pub const FOS_OVERWRITEPROMPT: u32 = 0x2;
pub const FOS_PICKFOLDERS: u32 = 0x20;
pub const FOS_FORCEFILESYSTEM: u32 = 0x40;
pub const FOS_ALLOWMULTISELECT: u32 = 0x200;
pub const FOS_PATHMUSTEXIST: u32 = 0x800;
pub const FOS_FILEMUSTEXIST: u32 = 0x1000;
pub const SIGDN_FILESYSPATH: u32 = 0x8005_8000;
/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: the user closed the dialog.
pub const HRESULT_CANCELLED: HRESULT = 0x8007_04C7_u32 as i32;

#[repr(C)]
pub struct COMDLG_FILTERSPEC {
    pub pszName: PCWSTR,
    pub pszSpec: PCWSTR,
}

#[repr(C)]
pub struct IUnknownVtbl {
    pub QueryInterface: usize,
    pub AddRef: usize,
    pub Release: unsafe extern "system" fn(Obj) -> u32,
}

#[repr(C)]
pub struct IFileDialogVtbl {
    pub base: IUnknownVtbl,
    // IModalWindow
    pub Show: unsafe extern "system" fn(Obj, HWND) -> HRESULT,
    // IFileDialog
    pub SetFileTypes: unsafe extern "system" fn(Obj, u32, *const COMDLG_FILTERSPEC) -> HRESULT,
    pub SetFileTypeIndex: unsafe extern "system" fn(Obj, u32) -> HRESULT,
    pub GetFileTypeIndex: usize,
    pub Advise: usize,
    pub Unadvise: usize,
    pub SetOptions: unsafe extern "system" fn(Obj, u32) -> HRESULT,
    pub GetOptions: unsafe extern "system" fn(Obj, *mut u32) -> HRESULT,
    pub SetDefaultFolder: usize,
    pub SetFolder: unsafe extern "system" fn(Obj, Obj) -> HRESULT,
    pub GetFolder: usize,
    pub GetCurrentSelection: usize,
    pub SetFileName: unsafe extern "system" fn(Obj, PCWSTR) -> HRESULT,
    pub GetFileName: usize,
    pub SetTitle: unsafe extern "system" fn(Obj, PCWSTR) -> HRESULT,
    pub SetOkButtonLabel: unsafe extern "system" fn(Obj, PCWSTR) -> HRESULT,
    pub SetFileNameLabel: usize,
    pub GetResult: unsafe extern "system" fn(Obj, *mut Obj) -> HRESULT,
    pub AddPlace: usize,
    pub SetDefaultExtension: unsafe extern "system" fn(Obj, PCWSTR) -> HRESULT,
    pub Close: usize,
    pub SetClientGuid: usize,
    pub ClearClientData: usize,
    pub SetFilter: usize,
}

#[repr(C)]
pub struct IFileOpenDialogVtbl {
    pub base: IFileDialogVtbl,
    pub GetResults: unsafe extern "system" fn(Obj, *mut Obj) -> HRESULT,
    pub GetSelectedItems: usize,
}

#[repr(C)]
pub struct IShellItemVtbl {
    pub base: IUnknownVtbl,
    pub BindToHandler: usize,
    pub GetParent: usize,
    pub GetDisplayName: unsafe extern "system" fn(Obj, u32, *mut PWSTR) -> HRESULT,
    pub GetAttributes: usize,
    pub Compare: usize,
}

#[repr(C)]
pub struct IShellItemArrayVtbl {
    pub base: IUnknownVtbl,
    pub BindToHandler: usize,
    pub GetPropertyStore: usize,
    pub GetPropertyDescriptionList: usize,
    pub GetAttributes: usize,
    pub GetCount: unsafe extern "system" fn(Obj, *mut u32) -> HRESULT,
    pub GetItemAt: unsafe extern "system" fn(Obj, u32, *mut Obj) -> HRESULT,
    pub EnumItems: usize,
}

/// An owned COM object: released when dropped.
pub struct Com(pub Obj);

impl Com {
    /// The object's function table, as the interface `T` (which the caller
    /// asked for when it got the object).
    ///
    /// # Safety
    /// The object must implement `T`.
    pub unsafe fn vtbl<T>(&self) -> &T {
        // SAFETY: a COM object starts with a pointer to its table.
        unsafe { &**(self.0 as *mut *const T) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: every COM table starts with IUnknown.
            unsafe { (self.vtbl::<IUnknownVtbl>().Release)(self.0) };
        }
    }
}

// shell
pub const SW_SHOWNORMAL: i32 = 1;
pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETVERSION: u32 = 4;
pub const NIF_MESSAGE: u32 = 0x1;
pub const NIF_ICON: u32 = 0x2;
pub const NIF_TIP: u32 = 0x4;
pub const NIF_INFO: u32 = 0x10;
pub const NIIF_INFO: u32 = 0x1;
pub const NOTIFYICON_VERSION_4: u32 = 4;
pub const NIN_BALLOONHIDE: u32 = 0x400 + 3;
pub const NIN_BALLOONTIMEOUT: u32 = 0x400 + 4;
pub const NIN_BALLOONUSERCLICK: u32 = 0x400 + 5;
pub const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
pub const SHCNF_IDLIST: u32 = 0;

#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cbSize: u32,
    pub hWnd: HWND,
    pub uID: u32,
    pub uFlags: u32,
    pub uCallbackMessage: u32,
    pub hIcon: isize,
    pub szTip: [u16; 128],
    pub dwState: u32,
    pub dwStateMask: u32,
    pub szInfo: [u16; 256],
    /// A union of `uTimeout` and `uVersion`.
    pub uVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
    pub guidItem: GUID,
    pub hBalloonIcon: isize,
}

// windows and messages
pub const HWND_MESSAGE: HWND = -3;
pub const WM_APP: u32 = 0x8000;
pub const IDI_APPLICATION: usize = 32512;

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: unsafe extern "system" fn(HWND, u32, usize, isize) -> isize,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: isize,
    pub hIcon: isize,
    pub hCursor: isize,
    pub hbrBackground: isize,
    pub lpszMenuName: PCWSTR,
    pub lpszClassName: PCWSTR,
    pub hIconSm: isize,
}

#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: usize,
    pub lParam: isize,
    pub time: u32,
    pub pt: [i32; 2],
    pub lPrivate: u32,
}

// kernel
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const ERROR_PIPE_CONNECTED: u32 = 535;
pub const INVALID_HANDLE_VALUE: HANDLE = -1;
pub const PIPE_ACCESS_DUPLEX: u32 = 0x3;
pub const PIPE_TYPE_BYTE: u32 = 0;
pub const PIPE_WAIT: u32 = 0;
pub const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x8;
pub const PIPE_UNLIMITED_INSTANCES: u32 = 255;

// registry
pub const HKEY_CURRENT_USER: HKEY = 0x8000_0001_u32 as i32 as isize;
pub const KEY_WRITE: u32 = 0x20006;
pub const REG_SZ: u32 = 1;
pub const RRF_RT_REG_SZ: u32 = 0x2;
pub const ERROR_FILE_NOT_FOUND: i32 = 2;

#[link(name = "ole32")]
unsafe extern "system" {
    pub fn CoInitializeEx(reserved: *mut c_void, co_init: u32) -> HRESULT;
    pub fn CoUninitialize();
    pub fn CoCreateInstance(clsid: *const GUID, outer: Obj, context: u32, iid: *const GUID, out: *mut Obj) -> HRESULT;
    pub fn CoTaskMemFree(p: *mut c_void);
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn SHCreateItemFromParsingName(path: PCWSTR, bind: Obj, iid: *const GUID, out: *mut Obj) -> HRESULT;
    pub fn ShellExecuteW(hwnd: HWND, op: PCWSTR, file: PCWSTR, params: PCWSTR, dir: PCWSTR, show: i32) -> isize;
    pub fn Shell_NotifyIconW(message: u32, data: *mut NOTIFYICONDATAW) -> BOOL;
    pub fn SHChangeNotify(event: i32, flags: u32, item1: *const c_void, item2: *const c_void);
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetLastError() -> u32;
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn CreateMutexW(attributes: *const c_void, initial_owner: BOOL, name: PCWSTR) -> HANDLE;
    pub fn CreateNamedPipeW(name: PCWSTR, open_mode: u32, pipe_mode: u32, max_instances: u32, out_size: u32, in_size: u32, timeout: u32, attributes: *const c_void) -> HANDLE;
    pub fn ConnectNamedPipe(pipe: HANDLE, overlapped: *mut c_void) -> BOOL;
    pub fn GetModuleHandleW(name: PCWSTR) -> isize;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn RegisterClassExW(class: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(ex_style: u32, class: PCWSTR, name: PCWSTR, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: isize, instance: isize, param: *mut c_void) -> HWND;
    pub fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    pub fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> BOOL;
    pub fn DispatchMessageW(msg: *const MSG) -> isize;
    pub fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> BOOL;
    pub fn LoadIconW(instance: isize, name: PCWSTR) -> isize;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    pub fn RegCreateKeyExW(key: HKEY, sub_key: PCWSTR, reserved: u32, class: PWSTR, options: u32, sam: u32, attributes: *const c_void, result: *mut HKEY, disposition: *mut u32) -> i32;
    pub fn RegSetValueExW(key: HKEY, name: PCWSTR, reserved: u32, kind: u32, data: *const u8, size: u32) -> i32;
    pub fn RegGetValueW(key: HKEY, sub_key: PCWSTR, value: PCWSTR, flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
    pub fn RegDeleteKeyValueW(key: HKEY, sub_key: PCWSTR, value: PCWSTR) -> i32;
    pub fn RegDeleteTreeW(key: HKEY, sub_key: PCWSTR) -> i32;
    pub fn RegCloseKey(key: HKEY) -> i32;
}

/// A string as UTF-16 with a trailing zero.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// Copies `s` into a fixed buffer, cut to fit, with a trailing zero.
pub fn copy_wide(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    let mut i = 0;
    for u in s.encode_utf16().take(n) {
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

/// Reads a string with a trailing zero.
///
/// # Safety
/// `p` points to a zero-terminated UTF-16 string.
pub unsafe fn from_wide(p: *const u16) -> OsString {
    let mut n = 0;
    // SAFETY: the caller promises a terminated string.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        OsString::from_wide(std::slice::from_raw_parts(p, n))
    }
}

/// COM on this thread, in a single-threaded apartment (what shell dialogs
/// need), until dropped.
pub struct Apartment(bool);

impl Apartment {
    pub fn enter() -> Apartment {
        // SAFETY: plain call; balanced by CoUninitialize in drop when it worked.
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Apartment(hr >= 0)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: CoInitializeEx worked on this thread.
            unsafe { CoUninitialize() };
        }
    }
}
