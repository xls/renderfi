//! The little of COM that drag and drop needs, by hand.
//!
//! A COM object is a pointer to a struct whose first field points to a
//! table of functions (the vtable). Every vtable starts with the three
//! functions of `IUnknown`: ask for an interface, add a reference, drop a
//! reference. The object frees itself when the last reference goes.
//!
//! [`Com`] is such an object made in Rust: the vtable pointer, a reference
//! count and our own data. All our objects live on the UI thread (OLE
//! calls them there), so the count is a plain `Cell`.

use std::cell::Cell;
use std::ffi::c_void;

use super::ffi::*;

/// A COM object with one interface (plus `IUnknown`), holding a `T`.
#[repr(C)]
pub struct Com<V: 'static, T> {
    /// Must be the first field: COM reads the vtable pointer from the
    /// start of the object.
    vtbl: &'static V,
    refs: Cell<u32>,
    /// The id of the interface that `vtbl` implements.
    iid: &'static GUID,
    inner: T,
}

impl<V: 'static, T> Com<V, T> {
    /// A new object with one reference, which the caller owns: drop it
    /// with [`release`] when done.
    pub fn create(vtbl: &'static V, iid: &'static GUID, inner: T) -> *mut c_void {
        Box::into_raw(Box::new(Com { vtbl, refs: Cell::new(1), iid, inner })).cast::<c_void>()
    }

    /// Our data inside the object that COM hands back as `this`.
    ///
    /// # Safety
    /// `this` must come from [`Com::create`] with the same `V` and `T`,
    /// and the object must be alive.
    pub unsafe fn inner<'a>(this: *mut c_void) -> &'a T {
        // SAFETY: by the contract above.
        unsafe { &(*this.cast::<Com<V, T>>()).inner }
    }

    /// The `IUnknown` part of the vtable of a `Com<V, T>`.
    pub const fn unknown() -> IUnknownVtbl {
        IUnknownVtbl { QueryInterface: query_interface::<V, T>, AddRef: add_ref::<V, T>, Release: release_ref::<V, T> }
    }
}

unsafe extern "system" fn query_interface<V: 'static, T>(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM passes our own object and valid pointers.
    unsafe {
        let obj = &*this.cast::<Com<V, T>>();
        if *iid == IID_IUNKNOWN || *iid == *obj.iid {
            obj.refs.set(obj.refs.get() + 1);
            *out = this;
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref<V: 'static, T>(this: *mut c_void) -> u32 {
    // SAFETY: COM passes our own object.
    let obj = unsafe { &*this.cast::<Com<V, T>>() };
    obj.refs.set(obj.refs.get() + 1);
    obj.refs.get()
}

unsafe extern "system" fn release_ref<V: 'static, T>(this: *mut c_void) -> u32 {
    // SAFETY: COM passes our own object; at zero nobody has a pointer to
    // it any more, so the box from `create` is freed.
    unsafe {
        let obj = &*this.cast::<Com<V, T>>();
        let left = obj.refs.get() - 1;
        obj.refs.set(left);
        if left == 0 {
            drop(Box::from_raw(this.cast::<Com<V, T>>()));
        }
        left
    }
}

/// The vtable of any COM object, seen as `IUnknown`.
unsafe fn unknown_of(obj: *mut c_void) -> &'static IUnknownVtbl {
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

/// The vtable of a COM object of another app, as interface `V`.
///
/// # Safety
/// `obj` must be a live COM object that implements `V`.
pub unsafe fn vtable<'a, V>(obj: *mut c_void) -> &'a V {
    // SAFETY: by the contract above.
    unsafe { &**obj.cast::<*const V>() }
}
