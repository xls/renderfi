//! A small Objective-C runtime helper: classes, selectors, typed message
//! sends, strings, autorelease pools, the main queue, runtime-made classes
//! and blocks. Public runtime and libdispatch functions only.
//!
//! When a shared `rf-objc` crate exists, this file moves there.
//!
//! # Blocks
//!
//! AppKit and UserNotifications take completion handlers as blocks. A
//! block is a struct the callee may copy (`Block_copy`) and call later on
//! any thread. Ours follows the block ABI by hand:
//!
//! ```text
//! isa         &_NSConcreteStackBlock (a block the callee must copy to keep)
//! flags       BLOCK_HAS_COPY_DISPOSE
//! reserved    0
//! invoke      fn(block, args...)
//! descriptor  { reserved, size, copy helper, dispose helper }
//! ctx         our captured value: an Arc around the Rust closure
//! ```
//!
//! The copy helper adds a reference to the Arc and the dispose helper
//! drops one, so the closure lives as long as the last copy. It runs at
//! most once.

#![allow(dead_code)]

use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex};

pub type Id = *mut c_void;
pub type Sel = *const c_void;
pub const NIL: Id = std::ptr::null_mut();

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(class: Id);
    fn class_addMethod(class: Id, sel: Sel, imp: *const c_void, types: *const c_char) -> u8;
    fn objc_getProtocol(name: *const c_char) -> Id;
    fn class_addProtocol(class: Id, protocol: Id) -> u8;
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "System")]
unsafe extern "C" {
    static _NSConcreteStackBlock: [usize; 1];
    /// What the public `dispatch_get_main_queue()` macro returns.
    static _dispatch_main_q: [usize; 1];
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: unsafe extern "C" fn(*mut c_void));
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

pub fn class(name: &CStr) -> Id {
    // SAFETY: a zero-terminated name
    unsafe { objc_getClass(name.as_ptr()) }
}

pub fn sel(name: &CStr) -> Sel {
    // SAFETY: a zero-terminated name
    unsafe { sel_registerName(name.as_ptr()) }
}

// Typed `objc_msgSend`: the caller gives the method's real argument and
// return types (no struct returns; those would need objc_msgSend_stret on
// x86_64).

/// # Safety
/// `obj` answers `s` with this signature.
pub unsafe fn msg<R>(obj: Id, s: &CStr) -> R {
    // SAFETY: objc_msgSend takes the method's own signature.
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel) -> R = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        f(obj, sel(s))
    }
}

/// # Safety
/// As [`msg`].
pub unsafe fn msg1<A, R>(obj: Id, s: &CStr, a: A) -> R {
    // SAFETY: as in msg
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A) -> R = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        f(obj, sel(s), a)
    }
}

/// # Safety
/// As [`msg`].
pub unsafe fn msg2<A, B, R>(obj: Id, s: &CStr, a: A, b: B) -> R {
    // SAFETY: as in msg
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A, B) -> R = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        f(obj, sel(s), a, b)
    }
}

/// # Safety
/// As [`msg`].
pub unsafe fn msg3<A, B, C, R>(obj: Id, s: &CStr, a: A, b: B, c: C) -> R {
    // SAFETY: as in msg
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A, B, C) -> R = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        f(obj, sel(s), a, b, c)
    }
}

/// # Safety
/// As [`msg`].
pub unsafe fn msg4<A, B, C, D, R>(obj: Id, s: &CStr, a: A, b: B, c: C, d: D) -> R {
    // SAFETY: as in msg
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A, B, C, D) -> R = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        f(obj, sel(s), a, b, c, d)
    }
}

/// An autoreleased `NSString`.
pub fn nsstring(s: &str) -> Id {
    // SAFETY: NSString's documented initializer; 4 is NSUTF8StringEncoding.
    unsafe {
        let alloc: Id = msg(class(c"NSString"), c"alloc");
        let s: Id = msg3(alloc, c"initWithBytes:length:encoding:", s.as_ptr(), s.len(), 4usize);
        msg(s, c"autorelease")
    }
}

/// The text of an `NSString` (empty for nil).
pub fn string(ns: Id) -> String {
    if ns.is_null() {
        return String::new();
    }
    // SAFETY: an NSString; UTF8String lives as long as the string.
    unsafe {
        let p: *const c_char = msg(ns, c"UTF8String");
        if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}

/// An autoreleased `NSArray` of these objects.
pub fn nsarray(items: &[Id]) -> Id {
    // SAFETY: arrayWithObjects:count: reads `count` pointers.
    unsafe { msg2(class(c"NSArray"), c"arrayWithObjects:count:", items.as_ptr(), items.len()) }
}

/// The objects of an `NSArray`.
pub fn array_items(a: Id) -> Vec<Id> {
    if a.is_null() {
        return Vec::new();
    }
    // SAFETY: an NSArray
    unsafe {
        let n: usize = msg(a, c"count");
        (0..n).map(|i| msg1(a, c"objectAtIndex:", i)).collect()
    }
}

/// An autoreleased file `NSURL`.
pub fn file_nsurl(path: &std::path::Path) -> Id {
    // SAFETY: NSURL's documented constructor
    unsafe { msg2(class(c"NSURL"), c"fileURLWithPath:isDirectory:", nsstring(&path.to_string_lossy()), path.is_dir()) }
}

/// The file system path of a file `NSURL`.
pub fn url_path(url: Id) -> Option<std::path::PathBuf> {
    if url.is_null() {
        return None;
    }
    // SAFETY: an NSURL; the C string lives as long as the URL.
    unsafe {
        let p: *const c_char = msg(url, c"fileSystemRepresentation");
        if p.is_null() {
            return None;
        }
        use std::os::unix::ffi::OsStrExt;
        Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(CStr::from_ptr(p).to_bytes())))
    }
}

/// An autorelease pool until dropped.
pub struct Pool(*mut c_void);

impl Pool {
    pub fn new() -> Pool {
        // SAFETY: balanced by the pop in drop
        Pool(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: the pool pushed in new
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

/// Runs `f` on the main thread: now when this is the main thread, else
/// soon from the main queue. AppKit objects may only be used there.
pub fn on_main(f: impl FnOnce() + Send + 'static) {
    // SAFETY: a class method without arguments
    let main: bool = unsafe { msg(class(c"NSThread"), c"isMainThread") };
    if main {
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

/// Makes (once) a class at run time with these methods and protocols.
/// `methods`: selector, function, type encoding.
pub fn make_class(name: &CStr, superclass: &CStr, methods: &[(&CStr, *const c_void, &CStr)], protocols: &[&CStr]) -> Id {
    let existing = class(name);
    if !existing.is_null() {
        return existing;
    }
    // SAFETY: documented runtime calls in their documented order.
    unsafe {
        let cls = objc_allocateClassPair(class(superclass), name.as_ptr(), 0);
        if cls.is_null() {
            return class(name);
        }
        for (s, imp, types) in methods {
            class_addMethod(cls, sel(s), *imp, types.as_ptr());
        }
        for p in protocols {
            let proto = objc_getProtocol(p.as_ptr());
            if !proto.is_null() {
                class_addProtocol(cls, proto);
            }
        }
        objc_registerClassPair(cls);
        cls
    }
}

// ---- blocks ---------------------------------------------------------------

const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;

#[repr(C)]
struct Descriptor {
    reserved: usize,
    size: usize,
    copy: unsafe extern "C" fn(*mut c_void, *const c_void),
    dispose: unsafe extern "C" fn(*mut c_void),
}

/// The closure a block calls, at most once. `A` is its argument tuple.
type Ctx<A> = Mutex<Option<Box<dyn FnOnce(A)>>>;

#[repr(C)]
struct Literal<A> {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: *const c_void,
    descriptor: *const Descriptor,
    ctx: *const Ctx<A>,
}

impl<A: 'static> Literal<A> {
    const DESCRIPTOR: &'static Descriptor = &Descriptor { reserved: 0, size: size_of::<Literal<A>>(), copy: copy_helper::<A>, dispose: dispose_helper::<A> };
}

unsafe extern "C" fn copy_helper<A>(_dst: *mut c_void, src: *const c_void) {
    // SAFETY: `src` is one of our literals; the copy shares its Arc.
    unsafe { Arc::increment_strong_count((*(src as *const Literal<A>)).ctx) }
}

unsafe extern "C" fn dispose_helper<A>(block: *mut c_void) {
    // SAFETY: a copy made with copy_helper holds one reference.
    unsafe { Arc::decrement_strong_count((*(block as *const Literal<A>)).ctx) }
}

/// Takes the closure out (it runs at most once).
///
/// # Safety
/// `block` is one of our literals (or a copy).
unsafe fn take<A>(block: *const Literal<A>) -> Option<Box<dyn FnOnce(A)>> {
    // SAFETY: the Arc lives while any copy of the block does.
    unsafe { (*(*block).ctx).lock().ok()?.take() }
}

unsafe extern "C" fn invoke1<T>(block: *const Literal<(T,)>, a: T) {
    // SAFETY: called by the runtime with our block
    if let Some(f) = unsafe { take(block) } {
        f((a,));
    }
}

unsafe extern "C" fn invoke2<T, U>(block: *const Literal<(T, U)>, a: T, b: U) {
    // SAFETY: called by the runtime with our block
    if let Some(f) = unsafe { take(block) } {
        f((a, b));
    }
}

/// A block to pass as an argument. The callee copies it if it keeps it;
/// dropping ours afterwards is fine.
pub struct Block<A: 'static> {
    lit: Box<Literal<A>>,
}

impl<A: 'static> Block<A> {
    fn new(f: Box<dyn FnOnce(A)>, invoke: *const c_void) -> Block<A> {
        let ctx = Arc::into_raw(Arc::new(Mutex::new(Some(f))));
        // only the symbol's address is used
        let isa = (&raw const _NSConcreteStackBlock).cast();
        Block { lit: Box::new(Literal { isa, flags: BLOCK_HAS_COPY_DISPOSE, reserved: 0, invoke, descriptor: Literal::<A>::DESCRIPTOR, ctx }) }
    }

    pub fn as_ptr(&self) -> Id {
        (&*self.lit as *const Literal<A>).cast_mut().cast()
    }
}

impl<A: 'static> Drop for Block<A> {
    fn drop(&mut self) {
        // SAFETY: our own reference from Block::new
        unsafe { Arc::decrement_strong_count(self.lit.ctx) }
    }
}

/// A block taking one argument.
pub fn block1<T: 'static>(f: impl FnOnce(T) + 'static) -> Block<(T,)> {
    Block::new(Box::new(move |(a,)| f(a)), invoke1::<T> as *const c_void)
}

/// A block taking two arguments.
pub fn block2<T: 'static, U: 'static>(f: impl FnOnce(T, U) + 'static) -> Block<(T, U)> {
    Block::new(Box::new(move |(a, b)| f(a, b)), invoke2::<T, U> as *const c_void)
}

/// The start of every block, to call one the system gave us.
#[repr(C)]
struct Header {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: *const c_void,
}

/// Calls a block that takes no arguments (a completion handler).
///
/// # Safety
/// `block` is a block of type `void (^)(void)`.
pub unsafe fn call_block0(block: Id) {
    if block.is_null() {
        return;
    }
    // SAFETY: as promised by the caller
    unsafe {
        let f: unsafe extern "C" fn(Id) = std::mem::transmute((*(block as *const Header)).invoke);
        f(block)
    }
}

/// Calls a block that takes one argument.
///
/// # Safety
/// `block` is a block of type `void (^)(T)`.
pub unsafe fn call_block1<T>(block: Id, a: T) {
    if block.is_null() {
        return;
    }
    // SAFETY: as promised by the caller
    unsafe {
        let f: unsafe extern "C" fn(Id, T) = std::mem::transmute((*(block as *const Header)).invoke);
        f(block, a)
    }
}
