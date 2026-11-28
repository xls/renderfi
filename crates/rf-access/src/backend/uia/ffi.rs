//! The little of Win32, COM and UI Automation this backend needs, by
//! hand: the functions, the `VARIANT`, `BSTR` and `SAFEARRAY` helpers.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use super::super::uia_map::Val;
use std::ffi::c_void;

pub type HRESULT = i32;
pub type BOOL = i32;
pub type HWND = usize;
pub type Bstr = *mut u16;
pub type SafeArray = *mut c_void;

pub const S_OK: HRESULT = 0;
pub const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
pub const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
pub const E_INVALIDARG: HRESULT = 0x8007_0057_u32 as i32;
pub const UIA_E_ELEMENTNOTENABLED: HRESULT = 0x8004_0200_u32 as i32;
pub const UIA_E_ELEMENTNOTAVAILABLE: HRESULT = 0x8004_0201_u32 as i32;
pub const UIA_E_INVALIDOPERATION: HRESULT = 0x8013_1509_u32 as i32;

pub const WM_GETOBJECT: u32 = 0x003D;
pub const WM_NCDESTROY: u32 = 0x0082;
/// The object id of `WM_GETOBJECT` that UI Automation asks for.
pub const UIA_ROOT_OBJECT_ID: i32 = -25;

// ProviderOptions
pub const PROVIDER_SERVER_SIDE: i32 = 2;
pub const PROVIDER_USE_COM_THREADING: i32 = 32;

// NavigateDirection
pub const NAV_PARENT: i32 = 0;
pub const NAV_NEXT_SIBLING: i32 = 1;
pub const NAV_PREVIOUS_SIBLING: i32 = 2;
pub const NAV_FIRST_CHILD: i32 = 3;
pub const NAV_LAST_CHILD: i32 = 4;

// StructureChangeType
pub const CHILD_ADDED: i32 = 0;
pub const CHILD_REMOVED: i32 = 1;
pub const CHILDREN_INVALIDATED: i32 = 2;

// NotificationKind_Other, NotificationProcessing_*
pub const NOTIFICATION_OTHER: i32 = 4;
pub const PROCESSING_IMPORTANT_MOST_RECENT: i32 = 1;
pub const PROCESSING_MOST_RECENT: i32 = 3;

// VARTYPE
const VT_EMPTY: u16 = 0;
pub const VT_I4: u16 = 3;
pub const VT_R8: u16 = 5;
const VT_BSTR: u16 = 8;
const VT_BOOL: u16 = 11;
pub const VT_UNKNOWN: u16 = 13;
const VT_ARRAY: u16 = 0x2000;

pub const VARIANT_TRUE: i16 = -1;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl GUID {
    pub const fn from_u128(u: u128) -> GUID {
        GUID { data1: (u >> 96) as u32, data2: (u >> 80) as u16, data3: (u >> 64) as u16, data4: (u as u64).to_be_bytes() }
    }
}

pub const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

/// The three functions every COM vtable starts with.
#[repr(C)]
pub struct IUnknownVtbl {
    pub QueryInterface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(*mut c_void) -> u32,
    pub Release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct UiaRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UiaPoint {
    pub x: f64,
    pub y: f64,
}

/// A COM `VARIANT`: the type and 16 bytes (8 on 32-bit) of value.
#[repr(C)]
pub struct Variant {
    pub vt: u16,
    reserved: [u16; 3],
    data: [usize; 2],
}

impl Variant {
    pub const fn empty() -> Variant {
        Variant { vt: VT_EMPTY, reserved: [0; 3], data: [0; 2] }
    }

    fn with<T>(vt: u16, value: T) -> Variant {
        let mut v = Variant { vt, ..Variant::empty() };
        // SAFETY: every value we store (i32, i16, f64, pointers) fits in
        // the 8 bytes of `data`, which is aligned for it.
        unsafe { v.data.as_mut_ptr().cast::<T>().write_unaligned(value) };
        v
    }

    pub fn bool(b: bool) -> Variant {
        Variant::with(VT_BOOL, if b { VARIANT_TRUE } else { 0i16 })
    }

    pub fn i32(i: i32) -> Variant {
        Variant::with(VT_I4, i)
    }

    pub fn f64(f: f64) -> Variant {
        Variant::with(VT_R8, f)
    }

    pub fn str(s: &str) -> Variant {
        Variant::with(VT_BSTR, bstr(s))
    }

    /// Owns one reference to `obj` (null: empty).
    pub fn unknown(obj: *mut c_void) -> Variant {
        if obj.is_null() { Variant::empty() } else { Variant::with(VT_UNKNOWN, obj) }
    }

    /// Owns `array` (of `IUnknown`s; null: empty).
    pub fn unknowns(array: SafeArray) -> Variant {
        if array.is_null() { Variant::empty() } else { Variant::with(VT_ARRAY | VT_UNKNOWN, array) }
    }

    /// A property value; `element` turns an element into a provider with
    /// one reference.
    pub fn of(v: &Val, element: &mut dyn FnMut(crate::AccessId) -> *mut c_void) -> Variant {
        match v {
            Val::Empty => Variant::empty(),
            Val::Bool(b) => Variant::bool(*b),
            Val::I32(i) => Variant::i32(*i),
            Val::F64(f) => Variant::f64(*f),
            Val::Str(s) => Variant::str(s),
            Val::Element(id) => Variant::unknown(element(*id)),
            Val::Elements(ids) => {
                let ptrs: Vec<*mut c_void> = ids.iter().map(|&id| element(id)).collect();
                Variant::unknowns(unknown_array(ptrs))
            }
        }
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        if self.vt != VT_EMPTY {
            // SAFETY: the variant was made by us (or filled by COM) and
            // owns what it holds; VariantClear frees it once.
            unsafe { VariantClear(self) };
        }
    }
}

/// A new `BSTR` with the text (the caller owns it).
pub fn bstr(s: &str) -> Bstr {
    let w: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: `w` is valid for its length; SysAllocStringLen copies it.
    unsafe { SysAllocStringLen(w.as_ptr(), w.len() as u32) }
}

/// The text of a wide C string (null: empty).
///
/// # Safety
/// `p` must be null or point to a string that ends with a 0.
pub unsafe fn wide_str(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: by the contract above, the string ends with a 0.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

/// A `SAFEARRAY` of `vt` from `values`, each given by a pointer to it.
fn array_of<T>(vt: u16, values: &[T]) -> SafeArray {
    // SAFETY: the array has room for every index we write; PutElement
    // copies the value (and adds a reference to an `IUnknown`).
    unsafe {
        let a = SafeArrayCreateVector(vt, 0, values.len() as u32);
        if a.is_null() {
            return a;
        }
        for (i, v) in values.iter().enumerate() {
            SafeArrayPutElement(a, &(i as i32), (v as *const T).cast());
        }
        a
    }
}

pub fn i32_array(values: &[i32]) -> SafeArray {
    array_of(VT_I4, values)
}

pub fn f64_array(values: &[f64]) -> SafeArray {
    array_of(VT_R8, values)
}

/// A `SAFEARRAY` of `IUnknown`s. Takes over one reference to each object
/// (nulls are left out).
pub fn unknown_array(objs: Vec<*mut c_void>) -> SafeArray {
    let objs: Vec<*mut c_void> = objs.into_iter().filter(|o| !o.is_null()).collect();
    let a = array_of(VT_UNKNOWN, &objs);
    for o in objs {
        // SAFETY: the array added its own reference; ours goes.
        unsafe { release(o) };
    }
    a
}

/// The vtable of any COM object, seen as `IUnknown`.
///
/// # Safety
/// `obj` must be a live COM object.
unsafe fn unknown_of<'a>(obj: *mut c_void) -> &'a IUnknownVtbl {
    // SAFETY: every COM object starts with a pointer to a vtable that
    // starts with IUnknown.
    unsafe { &**obj.cast::<*const IUnknownVtbl>() }
}

/// Drops a reference to any COM object. Null is ignored.
///
/// # Safety
/// `obj` must be null or a live COM object that the caller holds a
/// reference to.
pub unsafe fn release(obj: *mut c_void) {
    if !obj.is_null() {
        // SAFETY: by the contract above.
        unsafe { (unknown_of(obj).Release)(obj) };
    }
}

pub type SubclassProc = unsafe extern "system" fn(HWND, u32, usize, isize, usize, usize) -> isize;
/// `UiaRaiseNotificationEvent` (Windows 10 1709 and later).
pub type RaiseNotification = unsafe extern "system" fn(*mut c_void, i32, i32, Bstr, Bstr) -> HRESULT;

#[link(name = "uiautomationcore")]
unsafe extern "system" {
    pub fn UiaReturnRawElementProvider(hwnd: HWND, wparam: usize, lparam: isize, el: *mut c_void) -> isize;
    pub fn UiaHostProviderFromHwnd(hwnd: HWND, out: *mut *mut c_void) -> HRESULT;
    pub fn UiaClientsAreListening() -> BOOL;
    pub fn UiaRaiseAutomationEvent(provider: *mut c_void, id: i32) -> HRESULT;
    pub fn UiaRaiseAutomationPropertyChangedEvent(provider: *mut c_void, id: i32, old: Variant, new: Variant) -> HRESULT;
    pub fn UiaRaiseStructureChangedEvent(provider: *mut c_void, kind: i32, runtime_id: *mut i32, len: i32) -> HRESULT;
    pub fn UiaDisconnectProvider(provider: *mut c_void) -> HRESULT;
    pub fn UiaGetReservedNotSupportedValue(out: *mut *mut c_void) -> HRESULT;
}

#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysAllocStringLen(s: *const u16, len: u32) -> Bstr;
    fn SafeArrayCreateVector(vt: u16, lbound: i32, len: u32) -> SafeArray;
    fn SafeArrayPutElement(a: SafeArray, index: *const i32, value: *const c_void) -> HRESULT;
    fn VariantClear(v: *mut Variant) -> HRESULT;
    pub fn SysFreeString(s: Bstr);
}

#[link(name = "comctl32")]
unsafe extern "system" {
    pub fn SetWindowSubclass(hwnd: HWND, proc: SubclassProc, id: usize, data: usize) -> BOOL;
    pub fn RemoveWindowSubclass(hwnd: HWND, proc: SubclassProc, id: usize) -> BOOL;
    pub fn DefSubclassProc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn ClientToScreen(hwnd: HWND, point: *mut POINT) -> BOOL;
    pub fn GetDpiForWindow(hwnd: HWND) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

/// `UiaRaiseNotificationEvent` when this Windows has it.
pub fn raise_notification_fn() -> Option<RaiseNotification> {
    let name: Vec<u16> = "uiautomationcore.dll\0".encode_utf16().collect();
    // SAFETY: plain calls with 0-terminated names; the module is loaded
    // (we link it) and stays loaded, so the function pointer stays valid.
    unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let f = GetProcAddress(m, c"UiaRaiseNotificationEvent".as_ptr().cast());
        (!f.is_null()).then(|| std::mem::transmute::<*mut c_void, RaiseNotification>(f))
    }
}

/// The client area's top left corner on the screen and the device pixels
/// per logical pixel of window `hwnd`.
pub fn window_place(hwnd: HWND) -> ((i32, i32), f64) {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: plain calls on a window handle; a bad one only fails.
    let dpi = unsafe {
        ClientToScreen(hwnd, &mut p);
        GetDpiForWindow(hwnd)
    };
    ((p.x, p.y), if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 })
}
