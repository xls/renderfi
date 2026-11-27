//! A counting global allocator (cargo feature `alloc`, off by default).
//!
//! ```ignore
//! #[global_allocator]
//! static ALLOC: rf_trace::alloc::CountingAlloc = rf_trace::alloc::CountingAlloc::SYSTEM;
//! ```
//!
//! It passes every call to the system allocator (or another one) and
//! counts: the live heap bytes and blocks, all allocations and bytes ever,
//! and the same per thread. With the feature on, rf-trace also records:
//!
//! - per zone, the allocations made inside it ([`Capture::allocs`](crate::Capture::allocs)),
//!   when tracing is on;
//! - at each frame mark, the counters `heap bytes` and `allocs per frame`.
//!
//! The counting is a few relaxed atomic adds per allocation. Without the
//! feature none of this code exists, and zones are as small as before.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

static LIVE: AtomicI64 = AtomicI64::new(0);
static BLOCKS: AtomicI64 = AtomicI64::new(0);
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED: AtomicU64 = AtomicU64::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    // const, no destructor: safe to touch from inside the allocator
    static THREAD_ALLOCS: Cell<u64> = const { Cell::new(0) };
    static THREAD_BYTES: Cell<u64> = const { Cell::new(0) };
}

/// The counting allocator around `A` (the system allocator by default).
pub struct CountingAlloc<A = System> {
    inner: A,
}

impl CountingAlloc<System> {
    pub const SYSTEM: CountingAlloc<System> = CountingAlloc { inner: System };
}

impl<A> CountingAlloc<A> {
    /// Count the allocations of `inner`.
    pub const fn new(inner: A) -> CountingAlloc<A> {
        CountingAlloc { inner }
    }
}

#[inline]
fn made(bytes: usize) {
    LIVE.fetch_add(bytes as i64, Ordering::Relaxed);
    BLOCKS.fetch_add(1, Ordering::Relaxed);
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    ALLOCATED.fetch_add(bytes as u64, Ordering::Relaxed);
    let _ = THREAD_ALLOCS.try_with(|c| c.set(c.get() + 1));
    let _ = THREAD_BYTES.try_with(|c| c.set(c.get() + bytes as u64));
}

#[inline]
fn freed(bytes: usize) {
    LIVE.fetch_sub(bytes as i64, Ordering::Relaxed);
    BLOCKS.fetch_sub(1, Ordering::Relaxed);
}

// SAFETY: every call goes to `inner` unchanged; only counters are added.
unsafe impl<A: GlobalAlloc> GlobalAlloc for CountingAlloc<A> {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { self.inner.alloc(layout) };
        if !p.is_null() {
            made(layout.size());
        }
        p
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { self.inner.alloc_zeroed(layout) };
        if !p.is_null() {
            made(layout.size());
        }
        p
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.inner.dealloc(ptr, layout) };
        freed(layout.size());
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { self.inner.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            // counts as a new allocation of the new size and a free of the old
            freed(layout.size());
            made(new_size);
        }
        p
    }
}

/// What the counting allocator counted, or `None` when it is not the
/// global allocator (it never saw an allocation).
pub fn stats() -> Option<rf_util::mem::Heap> {
    let allocs = ALLOCS.load(Ordering::Relaxed);
    if allocs == 0 && !INSTALLED.load(Ordering::Relaxed) {
        return None;
    }
    INSTALLED.store(true, Ordering::Relaxed);
    Some(rf_util::mem::Heap {
        live: LIVE.load(Ordering::Relaxed).max(0) as u64,
        blocks: BLOCKS.load(Ordering::Relaxed).max(0) as u64,
        allocs,
        allocated: ALLOCATED.load(Ordering::Relaxed),
    })
}

/// Allocations and bytes the calling thread made so far.
#[inline]
pub fn thread_counts() -> (u64, u64) {
    (THREAD_ALLOCS.try_with(Cell::get).unwrap_or(0), THREAD_BYTES.try_with(Cell::get).unwrap_or(0))
}

/// Allocations of the process so far (for the per-frame counter).
pub(crate) fn total_allocs() -> u64 {
    ALLOCS.load(Ordering::Relaxed)
}
