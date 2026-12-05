//! rf-objc: the Objective-C runtime, by hand, with no crates.
//!
//! Shared by everything in renderfi that talks to Apple frameworks: the
//! macOS window backend (`rf-platform`), the Metal renderer (`rf-metal`),
//! desktop services (`rf-services`), https (`rf-http`) and later the
//! NSAccessibility bridge. It is the only Objective-C helper in the
//! repository: add what is missing here, do not start a second one. On
//! other targets this crate is empty.
//!
//! Only public API is used: the functions of `<objc/runtime.h>` and
//! `<objc/message.h>`, and Foundation calls that are in Apple's SDK
//! headers.
//!
//! # Sending messages
//!
//! `objc_msgSend` has no fixed C signature: the caller must call it as if
//! it had the signature of the method. On arm64 a variadic call puts the
//! arguments in other places than a normal call, so calling it as
//! `fn(id, SEL, ...)` is wrong there. [`msg!`] therefore casts
//! `objc_msgSend` to a function pointer with the exact types of the
//! arguments you pass:
//!
//! ```ignore
//! let window: Id = msg![Id; class!("NSWindow"), "alloc"];
//! msg![(); window, "setTitle:", title.id()];
//! let scale: CGFloat = msg![CGFloat; window, "backingScaleFactor"];
//! ```
//!
//! The return type comes first, then the receiver, the selector as a
//! string literal, and the arguments. **The Rust type of each argument
//! must be the C type of the parameter**: write `1usize` for an
//! `NSUInteger`, `2.0f64` for a `CGFloat`, [`Bool`] for a `BOOL`. A bare
//! `1` would be passed as a 32-bit int. This is the one rule that makes a
//! call sound, and the compiler cannot check it.
//!
//! The second form of [`msg!`] writes the C type next to each argument,
//! with a colon after the return type:
//!
//! ```ignore
//! msg![(): layer, "setPixelFormat:", format => usize];
//! ```
//!
//! Both forms do the same call. Use the second where the type of the
//! expression is not plain to see (the Metal backend uses it everywhere).
//!
//! Selectors and classes are looked up once per call site and cached
//! ([`sel!`], [`class!`]).
//!
//! Methods that return a struct larger than 16 bytes (`NSRect`,
//! `NSEdgeInsets`) need [`msg_stret!`]: on x86_64 they go through
//! `objc_msgSend_stret`, on arm64 through plain `objc_msgSend`. `NSPoint`,
//! `NSSize` and `NSRange` (16 bytes) use [`msg!`].
//!
//! # Making classes
//!
//! [`ClassBuilder`] makes a subclass at run time (delegates, views). A
//! method is an `extern "C" fn(this: Id, cmd: Sel, args...) -> R`, added
//! with its type encoding (see [`encoding`]). Rust state hangs off the
//! object in one pointer ivar ([`ClassBuilder::add_pointer_ivar`],
//! [`get_ivar`], [`set_ivar`]).
//!
//! # Blocks and the main thread
//!
//! Completion handlers are blocks: [`block1`] and [`block2`] make one from
//! a Rust closure, [`call_block0`], [`call_block1`] and [`call_block2`] call one the system
//! gave us (see `block.rs` for the ABI). [`on_main`] runs a closure on the
//! main thread, where AppKit must be used.
//!
//! # Memory
//!
//! Objective-C rules apply: `alloc`/`new`/`copy` give an owned object,
//! everything else is autoreleased. [`Pool`] is an autorelease pool for a
//! scope; [`Obj`] holds one reference and releases it on drop.

// the items the docs above link to exist only on Apple systems
#![cfg_attr(not(target_vendor = "apple"), allow(rustdoc::broken_intra_doc_links))]
#![cfg(target_vendor = "apple")]

use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicPtr, Ordering};

mod block;
pub use block::{Block, block1, block2, call_block0, call_block1, call_block2};

/// An Objective-C object pointer (`id`). May be null (`nil`); messages to
/// nil do nothing and return zero.
pub type Id = *mut c_void;
/// A selector (`SEL`).
pub type Sel = *const c_void;
/// A class (`Class`). Also an object: class methods are messages to it.
pub type Class = *mut c_void;
/// A method implementation (`IMP`). Make one with [`imp!`].
pub type Imp = unsafe extern "C" fn();

pub type CGFloat = f64;
pub type NSInteger = isize;
pub type NSUInteger = usize;
/// `NSNotFound`.
pub const NS_NOT_FOUND: NSUInteger = isize::MAX as usize;
pub const NIL: Id = std::ptr::null_mut();

/// `BOOL`. A `bool` on arm64, a `signed char` on x86_64.
#[repr(transparent)]
#[derive(Clone, Copy, Debug)]
pub struct Bool(BoolRepr);
#[cfg(target_arch = "aarch64")]
type BoolRepr = bool;
#[cfg(not(target_arch = "aarch64"))]
type BoolRepr = i8;

pub const YES: Bool = Bool::new(true);
pub const NO: Bool = Bool::new(false);

impl Bool {
    pub const fn new(v: bool) -> Bool {
        Bool(v as BoolRepr)
    }
    pub fn get(self) -> bool {
        self.0 as u8 != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSPoint {
    pub x: CGFloat,
    pub y: CGFloat,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSSize {
    pub width: CGFloat,
    pub height: CGFloat,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSRect {
    pub origin: NSPoint,
    pub size: NSSize,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NSRange {
    pub location: NSUInteger,
    pub length: NSUInteger,
}

impl NSRect {
    pub const fn new(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> NSRect {
        NSRect { origin: NSPoint { x, y }, size: NSSize { width, height } }
    }
}

/// The receiver of a message to the superclass (`struct objc_super`).
#[repr(C)]
pub struct Super {
    pub receiver: Id,
    pub super_class: Class,
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
    fn objc_msgSendSuper();

    fn objc_getClass(name: *const c_char) -> Class;
    fn objc_getProtocol(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_allocateClassPair(superclass: Class, name: *const c_char, extra: usize) -> Class;
    fn objc_registerClassPair(cls: Class);
    fn class_addMethod(cls: Class, sel: Sel, imp: Imp, types: *const c_char) -> Bool;
    fn class_addIvar(cls: Class, name: *const c_char, size: usize, align_log2: u8, types: *const c_char) -> Bool;
    fn class_addProtocol(cls: Class, protocol: *mut c_void) -> Bool;
    fn class_getInstanceVariable(cls: Class, name: *const c_char) -> *mut c_void;
    fn ivar_getOffset(ivar: *mut c_void) -> isize;
    fn object_getClass(obj: Id) -> Class;
    fn objc_getAssociatedObject(object: Id, key: *const c_void) -> Id;
    fn objc_setAssociatedObject(object: Id, key: *const c_void, value: Id, policy: usize);
}

/// The key of the accessibility root on a view: the address of the
/// selector `rfAccessibilityRoot` (the same pointer for every caller).
fn access_root_key() -> *const c_void {
    sel!("rfAccessibilityRoot")
}

/// The root element of a window's accessibility tree that a screen reader
/// bridge (rf-access) hung on its content view, or nil. rf-platform's
/// `RfView` gives it as its accessibility child.
///
/// # Safety
/// `view` is a live object.
pub unsafe fn accessibility_root(view: Id) -> Id {
    // SAFETY: a live object (the caller says so); the key lives forever.
    unsafe { objc_getAssociatedObject(view, access_root_key()) }
}

/// Hangs `root` on `view` (retained by the view), or takes it away (nil).
///
/// # Safety
/// `view` is a live object, `root` nil or a live object.
pub unsafe fn set_accessibility_root(view: Id, root: Id) {
    // `OBJC_ASSOCIATION_RETAIN_NONATOMIC`
    const RETAIN_NONATOMIC: usize = 1;
    // SAFETY: live objects (the caller says so); the key lives forever.
    unsafe { objc_setAssociatedObject(view, access_root_key(), root, RETAIN_NONATOMIC) }
}

// Foundation holds NSString and friends; linking it here means every user
// of this crate can make strings.
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

// libdispatch, for `on_main`.
#[link(name = "System")]
unsafe extern "C" {
    /// The main queue: what the public `dispatch_get_main_queue()` (an
    /// inline function in `<dispatch/queue.h>`) returns the address of.
    static _dispatch_main_q: [usize; 1];
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: unsafe extern "C" fn(*mut c_void));
}

/// Runs `f` on the main thread: now when this is the main thread, else
/// soon from the main queue. AppKit objects may only be used there.
pub fn on_main(f: impl FnOnce() + Send + 'static) {
    // SAFETY: a class method without arguments
    if unsafe { msg![Bool; class!("NSThread"), "isMainThread"] }.get() {
        let _pool = Pool::new();
        f();
        return;
    }
    unsafe extern "C" fn run(ctx: *mut c_void) {
        // SAFETY: the box made below, given back once
        let f = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce() + Send>) };
        let _pool = Pool::new();
        f();
    }
    let ctx: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    // SAFETY: the main queue lives forever; `run` takes the box back.
    unsafe { dispatch_async_f((&raw const _dispatch_main_q).cast(), Box::into_raw(ctx).cast(), run) };
}

/// The address of `objc_msgSend`, to cast to a typed function pointer.
/// Used by [`msg!`].
#[doc(hidden)]
#[inline(always)]
pub fn msg_send_fn() -> *const () {
    objc_msgSend as *const ()
}

/// The function for methods that return a large struct. Used by [`msg_stret!`].
#[doc(hidden)]
#[inline(always)]
pub fn msg_send_stret_fn() -> *const () {
    #[cfg(target_arch = "x86_64")]
    {
        objc_msgSend_stret as *const ()
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        objc_msgSend as *const ()
    }
}

/// The function for messages to the superclass. Used by [`msg_super!`].
#[doc(hidden)]
#[inline(always)]
pub fn msg_send_super_fn() -> *const () {
    objc_msgSendSuper as *const ()
}

/// A selector by name. `name` ends with a NUL byte. The result is cached
/// in `cache`. Used by [`sel!`].
#[doc(hidden)]
#[inline]
pub fn cached_sel(cache: &AtomicPtr<c_void>, name: &'static str) -> Sel {
    let p = cache.load(Ordering::Relaxed);
    if !p.is_null() {
        return p;
    }
    debug_assert!(name.ends_with('\0'));
    // SAFETY: `name` is NUL-terminated. Selectors live forever.
    let p = unsafe { sel_registerName(name.as_ptr().cast()) } as *mut c_void;
    cache.store(p, Ordering::Relaxed);
    p
}

/// A class by name, cached. Null when the class does not exist. Used by [`class!`].
#[doc(hidden)]
#[inline]
pub fn cached_class(cache: &AtomicPtr<c_void>, name: &'static str) -> Class {
    let p = cache.load(Ordering::Relaxed);
    if !p.is_null() {
        return p;
    }
    debug_assert!(name.ends_with('\0'));
    // SAFETY: `name` is NUL-terminated.
    let p = unsafe { objc_getClass(name.as_ptr().cast()) };
    cache.store(p, Ordering::Relaxed);
    p
}

/// The selector with this name: `sel!("setTitle:")`. Looked up once.
#[macro_export]
macro_rules! sel {
    ($name:literal) => {{
        static CACHE: ::std::sync::atomic::AtomicPtr<::std::ffi::c_void> = ::std::sync::atomic::AtomicPtr::new(::std::ptr::null_mut());
        $crate::cached_sel(&CACHE, concat!($name, "\0"))
    }};
}

/// The class with this name: `class!("NSWindow")`. Looked up once. Null
/// when the class does not exist (a newer OS class on an older OS).
#[macro_export]
macro_rules! class {
    ($name:literal) => {{
        static CACHE: ::std::sync::atomic::AtomicPtr<::std::ffi::c_void> = ::std::sync::atomic::AtomicPtr::new(::std::ptr::null_mut());
        $crate::cached_class(&CACHE, concat!($name, "\0"))
    }};
}

/// Sends a message: `msg![Ret; receiver, "selector:with:", a, b]`.
///
/// Must be used inside `unsafe`. The receiver must be a live object (or
/// nil), the selector must exist on it, and the Rust types of `Ret` and
/// of the arguments must be the C types of the method. See the crate docs.
///
/// `msg![Ret: receiver, "selector:with:", a => TypeA, b => TypeB]` is the
/// same call with the C type written next to each argument.
#[macro_export]
macro_rules! msg {
    ($ret:ty; $obj:expr, $name:literal $(, $arg:expr)* $(,)?) => {
        $crate::__send!($crate::msg_send_fn(), $crate::Id, $ret; $obj, $name $(, $arg)*)
    };
    ($ret:ty : $obj:expr, $name:literal $(, $arg:expr => $ty:ty)* $(,)?) => {{
        let f: unsafe extern "C" fn($crate::Id, $crate::Sel $(, $ty)*) -> $ret = ::std::mem::transmute::<*const (), _>($crate::msg_send_fn());
        f($obj, $crate::sel!($name) $(, $arg)*)
    }};
}

/// Like [`msg!`], for methods that return a struct larger than 16 bytes
/// (`NSRect`, `NSEdgeInsets`).
#[macro_export]
macro_rules! msg_stret {
    ($ret:ty; $obj:expr, $name:literal $(, $arg:expr)* $(,)?) => {
        $crate::__send!($crate::msg_send_stret_fn(), $crate::Id, $ret; $obj, $name $(, $arg)*)
    };
}

/// Sends a message to the superclass implementation:
/// `msg_super![Ret; this, superclass, "selector:", a]`. For overrides that
/// must call `super`. Not for methods that return a large struct.
#[macro_export]
macro_rules! msg_super {
    ($ret:ty; $obj:expr, $superclass:expr, $name:literal $(, $arg:expr)* $(,)?) => {{
        let sup = $crate::Super { receiver: $obj, super_class: $superclass };
        $crate::__send!($crate::msg_send_super_fn(), *const $crate::Super, $ret; &sup as *const $crate::Super, $name $(, $arg)*)
    }};
}

/// The shared body of the send macros: a typed function pointer per call.
/// The argument types are those of the argument expressions (`_`).
#[doc(hidden)]
#[macro_export]
macro_rules! __send {
    ($f:expr, $recv:ty, $ret:ty; $obj:expr, $name:literal $(, $arg:expr)*) => {{
        let f: unsafe extern "C" fn($recv, $crate::Sel $(, $crate::__infer!($arg))*) -> $ret = ::std::mem::transmute::<*const (), _>($f);
        f($obj, $crate::sel!($name) $(, $arg)*)
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __infer {
    ($arg:expr) => {
        _
    };
}

/// An autorelease pool for a scope (an `NSAutoreleasePool`). Objects
/// autoreleased while it lives are released when it drops. Pools nest;
/// drop them in reverse order (a local variable does that).
pub struct Pool(Id);

impl Pool {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Pool {
        // SAFETY: a plain alloc/init; the matching drain is in Drop.
        Pool(unsafe { new(class!("NSAutoreleasePool")) })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: our own pool; pools drop in stack order.
        unsafe { msg![(); self.0, "drain"] }
    }
}

/// `[obj retain]`. Returns `obj`.
///
/// # Safety
/// `obj` is a live object or nil.
pub unsafe fn retain(obj: Id) -> Id {
    unsafe { msg![Id; obj, "retain"] }
}

/// `[obj release]`.
///
/// # Safety
/// `obj` is nil or a live object that the caller owns one reference of.
pub unsafe fn release(obj: Id) {
    unsafe { msg![(); obj, "release"] }
}

/// `[[cls alloc] init]`: a new owned object.
///
/// # Safety
/// `cls` is a class whose plain `init` is a valid initializer.
pub unsafe fn new(cls: Class) -> Id {
    unsafe { msg![Id; msg![Id; cls, "alloc"], "init"] }
}

/// True when `obj` has a method for `sel`. Use it before calling API that
/// is newer than the oldest OS you support.
///
/// # Safety
/// `obj` is a live object or nil.
pub unsafe fn responds_to(obj: Id, sel: Sel) -> bool {
    unsafe { msg![Bool; obj, "respondsToSelector:", sel].get() }
}

/// An object this value holds one reference to. Never nil. Released on
/// drop.
pub struct Obj(Id);

// SAFETY: retain and release are thread-safe, so the reference itself may
// move to another thread. What you may *do* with the object there is up to
// its class: Metal objects work on any thread, AppKit objects only on the
// main thread (keep those in `!Send` state, as rf-platform does).
unsafe impl Send for Obj {}

impl Obj {
    /// Takes over a reference the caller owns (from `new...`,
    /// `alloc`/`init`, `copy`, or a C "Create" function). `None` for nil.
    ///
    /// # Safety
    /// `id` is nil or a live object with a reference to give away.
    pub unsafe fn owned(id: Id) -> Option<Obj> {
        (!id.is_null()).then_some(Obj(id))
    }

    /// Keeps an object someone else owns (an autoreleased result, a
    /// property, a pointer from the app): takes a new reference. `None`
    /// for nil.
    ///
    /// # Safety
    /// `id` is nil or a live object.
    pub unsafe fn retained(id: Id) -> Option<Obj> {
        if id.is_null() {
            return None;
        }
        Some(Obj(unsafe { retain(id) }))
    }

    pub fn id(&self) -> Id {
        self.0
    }

    /// Hands the reference to the current autorelease pool: the object
    /// lives until that pool is dropped. For objects that are only passed
    /// on as arguments.
    pub fn autorelease(self) -> Id {
        let id = self.0;
        std::mem::forget(self);
        // SAFETY: we give our one reference to the pool.
        unsafe { msg![Id; id, "autorelease"] }
    }
}

impl Clone for Obj {
    fn clone(&self) -> Obj {
        // SAFETY: we hold a reference, so the object is live.
        Obj(unsafe { retain(self.0) })
    }
}

impl Drop for Obj {
    fn drop(&mut self) {
        // SAFETY: we own one reference.
        unsafe { release(self.0) }
    }
}

/// A new `NSString` with the text of `s`.
pub fn nsstring(s: &str) -> Obj {
    const UTF8: NSUInteger = 4; // NSUTF8StringEncoding
    // SAFETY: initWithBytes copies `len` bytes; a str is valid UTF-8.
    unsafe {
        let obj = msg![Id; class!("NSString"), "alloc"];
        Obj::owned(msg![Id; obj, "initWithBytes:length:encoding:", s.as_ptr() as *const c_void, s.len(), UTF8]).expect("NSString from valid UTF-8")
    }
}

/// The message of an `NSError`. Empty for nil.
///
/// # Safety
/// `error` is nil or a live `NSError`.
pub unsafe fn error_text(error: Id) -> String {
    unsafe { string_from(msg![Id; error, "localizedDescription"]) }
}

/// The text of an `NSString`. Empty for nil.
///
/// # Safety
/// `s` is nil or a live `NSString`.
pub unsafe fn string_from(s: Id) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY: UTF8String gives a NUL-terminated buffer that lives as long
    // as the string (or the current autorelease pool); we copy it at once.
    unsafe {
        let p = msg![*const c_char; s, "UTF8String"];
        if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}

/// An autoreleased `NSArray` of `items`.
///
/// # Safety
/// Every item is a live object (not nil).
pub unsafe fn ns_array(items: &[Id]) -> Id {
    // SAFETY: the array copies (and retains) `items.len()` live objects.
    unsafe { msg![Id; class!("NSArray"), "arrayWithObjects:count:", items.as_ptr(), items.len()] }
}

/// The objects of an `NSArray`. Empty for nil.
///
/// # Safety
/// `array` is nil or a live `NSArray`.
pub unsafe fn array_items(array: Id) -> Vec<Id> {
    // SAFETY: a live NSArray, or nil (count 0).
    unsafe { (0..msg![NSUInteger; array, "count"]).map(|i| msg![Id; array, "objectAtIndex:", i]).collect() }
}

/// An autoreleased file `NSURL` for a path.
pub fn file_nsurl(path: &std::path::Path) -> Id {
    // SAFETY: NSURL's documented constructor, with a live NSString.
    unsafe { msg![Id; class!("NSURL"), "fileURLWithPath:isDirectory:", nsstring(&path.to_string_lossy()).id(), Bool::new(path.is_dir())] }
}

/// The file system path of a file `NSURL`. `None` for nil and for URLs
/// that are not files.
///
/// # Safety
/// `url` is nil or a live `NSURL`.
pub unsafe fn url_path(url: Id) -> Option<std::path::PathBuf> {
    if url.is_null() {
        return None;
    }
    // SAFETY: the C string lives as long as the URL; we copy it at once.
    unsafe {
        if !msg![Bool; url, "isFileURL"].get() {
            return None;
        }
        let p = msg![*const c_char; url, "fileSystemRepresentation"];
        if p.is_null() {
            return None;
        }
        use std::os::unix::ffi::OsStrExt;
        Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(CStr::from_ptr(p).to_bytes())))
    }
}

/// The byte offset in `s` of the UTF-16 offset `units`. Text APIs of
/// AppKit count in UTF-16 units. Offsets past the end give `s.len()`; an
/// offset inside a surrogate pair moves to its end.
pub fn utf16_to_byte(s: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in s.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    s.len()
}

/// Method type encodings for [`ClassBuilder::add_method`].
///
/// The runtime needs them to describe a method to others (forwarding,
/// `NSMethodSignature`); a plain call does not read them. Keep them right
/// anyway: tools and bridges do read them.
pub mod encoding {
    /// `BOOL`.
    #[cfg(target_arch = "aarch64")]
    pub const BOOL: &str = "B";
    #[cfg(not(target_arch = "aarch64"))]
    pub const BOOL: &str = "c";
    pub const VOID: &str = "v";
    pub const ID: &str = "@";
    pub const SEL: &str = ":";
    pub const NSUINTEGER: &str = "Q";
    pub const NSINTEGER: &str = "q";
    pub const POINTER: &str = "^v";
    pub const NSPOINT: &str = "{CGPoint=dd}";
    pub const NSRECT: &str = "{CGRect={CGPoint=dd}{CGSize=dd}}";
    pub const NSRANGE: &str = "{_NSRange=QQ}";
}

/// Builds a new class at run time.
///
/// ```ignore
/// extern "C" fn key_down(this: Id, _cmd: Sel, event: Id) { ... }
///
/// let mut b = unsafe { ClassBuilder::new(c"RfView", class!("NSView")) }.unwrap();
/// b.add_pointer_ivar(c"rf_state");
/// b.add_protocol(c"NSTextInputClient");
/// unsafe { b.add_method(sel!("keyDown:"), imp!(key_down: extern "C" fn(Id, Sel, Id)), &[VOID, ID]) };
/// let cls = b.register();
/// ```
pub struct ClassBuilder(Class);

impl ClassBuilder {
    /// Starts a subclass of `superclass`. `None` when a class with this
    /// name already exists.
    ///
    /// # Safety
    /// `superclass` is a class (from [`class!`], not null).
    pub unsafe fn new(name: &CStr, superclass: Class) -> Option<ClassBuilder> {
        // SAFETY: a valid superclass and a NUL-terminated name.
        let cls = unsafe { objc_allocateClassPair(superclass, name.as_ptr(), 0) };
        (!cls.is_null()).then_some(ClassBuilder(cls))
    }

    /// Adds an instance method. `imp` is an
    /// `extern "C" fn(this: Id, cmd: Sel, args...) -> R` cast with
    /// [`imp!`]. `types` is the encoding of the return type, then of each
    /// argument after self and the selector (see [`encoding`]).
    ///
    /// # Safety
    /// `imp` has the C signature that `sel` is called with.
    pub unsafe fn add_method(&mut self, sel: Sel, imp: Imp, types: &[&str]) {
        let mut enc = String::new();
        enc.push_str(types.first().copied().unwrap_or(encoding::VOID));
        enc.push_str("@:");
        for t in types.iter().skip(1) {
            enc.push_str(t);
        }
        enc.push('\0');
        // SAFETY: the class is not registered yet; the string is
        // NUL-terminated and copied by the runtime.
        unsafe { class_addMethod(self.0, sel, imp, enc.as_ptr().cast()) };
    }

    /// Adds an ivar that holds one pointer (to Rust state). Null at first.
    pub fn add_pointer_ivar(&mut self, name: &CStr) {
        let align = std::mem::align_of::<*mut c_void>().trailing_zeros() as u8;
        // SAFETY: the class is not registered yet.
        unsafe { class_addIvar(self.0, name.as_ptr(), std::mem::size_of::<*mut c_void>(), align, c"^v".as_ptr()) };
    }

    /// Says that the class follows a protocol (`NSTextInputClient`).
    /// AppKit checks this for some protocols before it calls the methods.
    /// Does nothing when the protocol is not known at run time.
    pub fn add_protocol(&mut self, name: &CStr) {
        // SAFETY: a NUL-terminated name; a null protocol is skipped.
        unsafe {
            let p = objc_getProtocol(name.as_ptr());
            if !p.is_null() {
                class_addProtocol(self.0, p);
            }
        }
    }

    /// Finishes the class. It can be used (`alloc`) from now on.
    pub fn register(self) -> Class {
        // SAFETY: allocated by objc_allocateClassPair, registered once.
        unsafe { objc_registerClassPair(self.0) };
        self.0
    }
}

/// Casts a method implementation to [`Imp`]:
/// `imp!(key_down: extern "C" fn(Id, Sel, Id))`. Writing the type keeps
/// the signature next to the selector it is added for. Use inside `unsafe`.
#[macro_export]
macro_rules! imp {
    ($f:path : $ty:ty) => {
        ::std::mem::transmute::<$ty, $crate::Imp>($f as $ty)
    };
}

/// Reads a pointer ivar made with [`ClassBuilder::add_pointer_ivar`].
/// Null when the object has no such ivar.
///
/// # Safety
/// `obj` is a live object (not nil).
pub unsafe fn get_ivar(obj: Id, name: &CStr) -> *mut c_void {
    unsafe {
        match ivar_slot(obj, name) {
            Some(slot) => *slot,
            None => std::ptr::null_mut(),
        }
    }
}

/// Writes a pointer ivar made with [`ClassBuilder::add_pointer_ivar`].
///
/// # Safety
/// `obj` is a live object (not nil).
pub unsafe fn set_ivar(obj: Id, name: &CStr, value: *mut c_void) {
    unsafe {
        if let Some(slot) = ivar_slot(obj, name) {
            *slot = value;
        }
    }
}

unsafe fn ivar_slot(obj: Id, name: &CStr) -> Option<*mut *mut c_void> {
    unsafe {
        let ivar = class_getInstanceVariable(object_getClass(obj), name.as_ptr());
        if ivar.is_null() {
            return None;
        }
        Some((obj as *mut u8).offset(ivar_getOffset(ivar)) as *mut *mut c_void)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets() {
        let s = "aé😀b";
        assert_eq!(utf16_to_byte(s, 0), 0);
        assert_eq!(utf16_to_byte(s, 1), 1);
        assert_eq!(utf16_to_byte(s, 2), 3);
        assert_eq!(utf16_to_byte(s, 4), 7);
        assert_eq!(utf16_to_byte(s, 99), s.len());
    }

    #[test]
    fn strings_round_trip() {
        let _pool = Pool::new();
        let s = nsstring("héllo 😀");
        // SAFETY: a live NSString.
        assert_eq!(unsafe { string_from(s.id()) }, "héllo 😀");
    }
}
