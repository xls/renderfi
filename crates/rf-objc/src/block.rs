//! Objective-C blocks, made and called by hand.
//!
//! AppKit and UserNotifications take completion handlers as blocks. A
//! block is a struct the callee may copy (`Block_copy`) and call later on
//! any thread. Ours follows the public block ABI (the "Block
//! Implementation Specification" of clang):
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
//!
//! ```ignore
//! let done = block1(move |response: isize| { ... });
//! msg![(); panel, "beginWithCompletionHandler:", done.as_ptr()];
//! ```

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use crate::Id;

#[link(name = "System")]
unsafe extern "C" {
    static _NSConcreteStackBlock: [usize; 1];
}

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
    const DESCRIPTOR: &'static Descriptor =
        &Descriptor { reserved: 0, size: size_of::<Literal<A>>(), copy: copy_helper::<A>, dispose: dispose_helper::<A> };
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

    /// The block as a message argument.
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

/// A block taking one argument. `T` is the C type of the argument.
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
/// `block` is nil or a block of type `void (^)(void)`.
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
/// `block` is nil or a block of type `void (^)(T)`.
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

/// Calls a block that takes two arguments.
///
/// # Safety
/// `block` is nil or a block of type `void (^)(T, U)`.
pub unsafe fn call_block2<T, U>(block: Id, a: T, b: U) {
    if block.is_null() {
        return;
    }
    // SAFETY: as promised by the caller
    unsafe {
        let f: unsafe extern "C" fn(Id, T, U) = std::mem::transmute((*(block as *const Header)).invoke);
        f(block, a, b)
    }
}
