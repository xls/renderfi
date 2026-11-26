//! A small helper to call Objective-C from Rust: classes, selectors,
//! `objc_msgSend` with the exact C signature of each call, and reference
//! counting.
//!
//! This is all rf-metal needs from the Objective-C runtime. It is kept in
//! one module so the shared helper crate of the macOS platform layer
//! (rf-objc) can replace it: only `Id`, `Obj`, `Pool`, `msg!`, `class!`,
//! `nsstring`, `string_of` and `error_text` are used outside.
//!
//! # The calling convention
//!
//! `objc_msgSend` has no signature of its own: it must be called as if it
//! were the method, `fn(receiver, selector, arguments...) -> result`. On
//! arm64 a variadic call passes arguments differently, so every call site
//! casts the function to its exact type first. That is what [`msg!`] does,
//! and why each argument is written with its C type.
//!
//! Only results that come back in registers are used (pointers, integers,
//! `double`, `BOOL`), so `objc_msgSend_stret` (x86_64) is never needed.
//! A `BOOL` result is read as `u8` and compared with 0.
//!
//! Only public API is used: the runtime functions below are declared in
//! `<objc/runtime.h>` and `<objc/message.h>`.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::null_mut;

/// An Objective-C object (`id`), a class, or nil.
pub type Id = *mut c_void;
/// A selector (`SEL`).
pub type Sel = *const c_void;
pub const NIL: Id = null_mut();

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> Id;
    pub fn sel_registerName(name: *const c_char) -> Sel;
    pub fn objc_msgSend();
}

// NSString, NSError, NSAutoreleasePool
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

/// The selector with this name. Looked up once per place in the code.
macro_rules! sel {
    ($name:literal) => {{
        static CACHE: std::sync::atomic::AtomicPtr<std::ffi::c_void> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        let mut sel = CACHE.load(std::sync::atomic::Ordering::Relaxed);
        if sel.is_null() {
            sel = $crate::objc::sel_registerName(concat!($name, "\0").as_ptr().cast()) as *mut std::ffi::c_void;
            CACHE.store(sel, std::sync::atomic::Ordering::Relaxed);
        }
        sel as $crate::objc::Sel
    }};
}

/// The class with this name (nil when the system has none). Looked up once
/// per place in the code.
macro_rules! class {
    ($name:literal) => {{
        static CACHE: std::sync::atomic::AtomicPtr<std::ffi::c_void> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        let mut class = CACHE.load(std::sync::atomic::Ordering::Relaxed);
        if class.is_null() {
            class = $crate::objc::objc_getClass(concat!($name, "\0").as_ptr().cast());
            CACHE.store(class, std::sync::atomic::Ordering::Relaxed);
        }
        class
    }};
}

/// Send a message: `msg![Result: receiver, "selector:with:", a => TypeA, b => TypeB]`.
/// The types are the C types of the method's arguments and result. Must be
/// used in an `unsafe` block: nothing checks them.
macro_rules! msg {
    ($ret:ty : $obj:expr, $sel:literal $(, $arg:expr => $ty:ty)* $(,)?) => {{
        let send: unsafe extern "C" fn($crate::objc::Id, $crate::objc::Sel $(, $ty)*) -> $ret =
            std::mem::transmute($crate::objc::objc_msgSend as unsafe extern "C" fn());
        send($obj, $crate::objc::sel!($sel) $(, $arg)*)
    }};
}

pub(crate) use {class, msg, sel};

/// An object this value holds one reference to. Released on drop.
pub struct Obj(Id);

// SAFETY: the Metal objects kept in an `Obj` (devices, queues, buffers,
// textures, pipeline states, layers) may be used from any thread; the
// renderer uses them through `&mut self` only.
unsafe impl Send for Obj {}

impl Obj {
    /// Take over a reference the caller owns (from `new...`, `alloc/init`,
    /// `copy`, or a C "Create" function). `None` for nil.
    ///
    /// # Safety
    /// `id` is nil or a valid object with a reference to give away.
    pub unsafe fn owned(id: Id) -> Option<Obj> {
        (!id.is_null()).then_some(Obj(id))
    }

    /// Keep an object someone else owns (an autoreleased result, a
    /// property, a pointer from the app): takes a new reference.
    ///
    /// # Safety
    /// `id` is nil or a valid object.
    pub unsafe fn retained(id: Id) -> Option<Obj> {
        if id.is_null() {
            return None;
        }
        Some(Obj(unsafe { msg![Id: id, "retain"] }))
    }

    pub fn id(&self) -> Id {
        self.0
    }
}

impl Clone for Obj {
    fn clone(&self) -> Obj {
        unsafe { Obj::retained(self.0) }.expect("an Obj is never nil")
    }
}

impl Drop for Obj {
    fn drop(&mut self) {
        unsafe { msg![(): self.0, "release"] }
    }
}

/// An autorelease pool. Objects that methods return without giving the
/// caller a reference live until the pool that was open is dropped. Every
/// frame opens one, so nothing piles up when the caller has no pool.
pub struct Pool(Id);

impl Pool {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Pool {
        unsafe {
            let pool = msg![Id: class!("NSAutoreleasePool"), "alloc"];
            Pool(msg![Id: pool, "init"])
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { msg![(): self.0, "drain"] }
    }
}

/// A new `NSString` with the text of `s`.
pub fn nsstring(s: &str) -> Obj {
    const UTF8: usize = 4; // NSUTF8StringEncoding
    unsafe {
        let string = msg![Id: class!("NSString"), "alloc"];
        let string = msg![Id: string, "initWithBytes:length:encoding:", s.as_ptr().cast() => *const c_void, s.len() => usize, UTF8 => usize];
        Obj::owned(string).expect("NSString from valid UTF-8")
    }
}

/// The text of an `NSString` ("" for nil).
///
/// # Safety
/// `string` is nil or an `NSString`.
pub unsafe fn string_of(string: Id) -> String {
    if string.is_null() {
        return String::new();
    }
    let chars = unsafe { msg![*const c_char: string, "UTF8String"] };
    if chars.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(chars) }.to_string_lossy().into_owned()
}

/// The message of an `NSError` ("" for nil).
///
/// # Safety
/// `error` is nil or an `NSError`.
pub unsafe fn error_text(error: Id) -> String {
    if error.is_null() {
        return String::new();
    }
    unsafe { string_of(msg![Id: error, "localizedDescription"]) }
}
