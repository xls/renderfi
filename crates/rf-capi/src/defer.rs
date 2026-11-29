//! Destroy calls that come while the object is in use.
//!
//! The app's callbacks may call `rfDestroyContext`, `rfDestroyApp` or
//! `rfDestroyWindow` for the object that runs the callback: an undo
//! callback destroys the context, the frame callback of `rfRun` destroys
//! the app. Freeing the object there is a use after free, because the
//! library function further up the call stack still works with it.
//!
//! The rule: a destroy call for an object that is in use only marks the
//! object. The object is freed when the library function that uses it
//! returns. Until then its handle stays valid, and the calls that are
//! allowed inside the callback work as before. After that the handle is
//! dead, like after every destroy call.
//!
//! How it works: every exported function runs inside `guard`, which keeps
//! a [`Call`] alive. `Call` counts how deep the library calls of this
//! thread are nested. A deferred destroy remembers the depth of its own
//! call. When a call returns, the objects that were marked by a deeper
//! call and are no longer in use are destroyed. The app loop does the same
//! between its steps (`here`), because `rfRun` itself returns late.
//!
//! Everything here is per thread: contexts, apps and windows are destroyed
//! on their owner thread only.

use crate::CContext;
use crate::app::{CApp, CWindow};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// An object whose destroy call waits.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Dead {
    Context(*mut CContext),
    App(*mut CApp),
    Window(*mut CWindow),
}

thread_local! {
    /// How many exported functions are on this thread's stack.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// True while `WAITING` is not empty (the check on every call's return).
    static ANY: Cell<bool> = const { Cell::new(false) };
    /// Deferred destroys: the depth of the destroy call, and the object.
    static WAITING: RefCell<Vec<(u32, Dead)>> = const { RefCell::new(Vec::new()) };
}

/// One exported function on the stack. Made by `guard`.
pub(crate) struct Call;

impl Call {
    pub(crate) fn enter() -> Call {
        DEPTH.with(|d| d.set(d.get() + 1));
        Call
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let depth = DEPTH.with(|d| {
            let depth = d.get();
            d.set(depth.saturating_sub(1));
            depth
        });
        if ANY.with(Cell::get) {
            sweep(depth);
        }
    }
}

/// Destroy `what` later: when the call that uses it has returned.
pub(crate) fn later(what: Dead) {
    let depth = DEPTH.with(Cell::get);
    let _ = WAITING.try_with(|w| w.borrow_mut().push((depth, what)));
    ANY.with(|a| a.set(true));
}

/// `what` is destroyed now by another way (an app takes its windows with
/// it): its deferred destroy must not run.
pub(crate) fn forget(what: Dead) {
    if ANY.with(Cell::get) {
        let _ = WAITING.try_with(|w| w.borrow_mut().retain(|(_, x)| *x != what));
    }
}

/// Destroy what waits and is free now, from inside a library function that
/// holds no object at this point (the app loop, between its steps).
pub(crate) fn here() {
    if ANY.with(Cell::get) {
        sweep(DEPTH.with(Cell::get));
    }
}

/// Destroy the objects that a call deeper than `depth` marked and that
/// nothing uses any more. A destroy may run callbacks of the app, and
/// those may mark more objects: one object at a time, with no borrow held.
fn sweep(depth: u32) {
    loop {
        let next = WAITING.try_with(|w| {
            let mut w = w.borrow_mut();
            // SAFETY: an object in the list is alive: only this list frees it.
            let i = w.iter().position(|(d, what)| *d > depth && !unsafe { in_use(*what) })?;
            Some(w.remove(i).1)
        });
        let Some(what) = next.ok().flatten() else { break };
        // (a panic in a destroy must not come out of a `Drop`)
        // SAFETY: alive (see above), not in use, and out of the list.
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe { destroy(what) }));
    }
    let left = WAITING.try_with(|w| !w.borrow().is_empty()).unwrap_or(false);
    ANY.with(|a| a.set(left));
}

/// Does a library function further up the stack still use the object?
unsafe fn in_use(what: Dead) -> bool {
    unsafe {
        match what {
            Dead::Context(c) => (*c).in_use(),
            Dead::App(a) => (*a).in_use(),
            Dead::Window(w) => (*w).in_use(),
        }
    }
}

unsafe fn destroy(what: Dead) {
    unsafe {
        match what {
            Dead::Context(c) => crate::destroy_context(c),
            Dead::App(a) => crate::app::destroy_app(a),
            Dead::Window(w) => crate::app::destroy_window_now(w),
        }
    }
}
