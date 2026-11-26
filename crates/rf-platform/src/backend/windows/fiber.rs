//! Two stacks on the UI thread, so that the app keeps running while
//! Windows is inside one of its own message loops.
//!
//! # The problem
//!
//! `Platform::wait_events` is a pull API: the app asks for events, draws,
//! and asks again. But while the user drags a window border or the title
//! bar, or has the window menu open, Windows does not return from
//! `DispatchMessageW`: `DefWindowProcW` runs its own message loop until the
//! mouse button goes up. Our window procedure is still called from that
//! loop (`WM_SIZE`, `WM_PAINT`, `WM_TIMER`), but `wait_events` could not
//! return, so the app would not draw: the window would show stretched,
//! stale content during the whole resize, and animations would stop.
//!
//! # The solution
//!
//! The message loop runs on its own stack (a fiber, the "pump"). The app
//! runs on the thread's first stack (the "main" fiber).
//!
//! ```text
//! main fiber (the app)                 pump fiber
//! --------------------                 ----------
//! wait_events()  ── resume_pump ──▶    PeekMessage / DispatchMessage
//!                                        └ window procedure
//!                                            └ DefWindowProc: resize loop
//!                                                └ window procedure (WM_SIZE)
//! events, draw   ◀── yield_to_main ──            queue Resized
//! wait_events()  ── resume_pump ──▶              return to the resize loop
//! ```
//!
//! A fiber switch only swaps the stack and the registers: no second
//! thread, no locks, and all windows still belong to one thread.
//!
//! `RF_WIN32_FIBERS=0` turns this off (the message loop then runs on the
//! app's stack, and the app does not draw during a resize). Use it to see
//! whether a problem comes from here.
//!
//! # Rules
//!
//! - Only `wait_events` switches to the pump, and only the pump switches
//!   back. `in_pump` says which side runs, so a window procedure that is
//!   called on the main fiber (Windows calls it directly from inside calls
//!   like `SetWindowPos`) never tries to switch.
//! - The pump's entry function never returns (that would end the thread).
//! - No Rust borrow (`RefCell`) is held across a switch.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;

use super::ffi::{ConvertThreadToFiber, CreateFiber, DeleteFiber, SwitchToFiber};

thread_local! {
    /// This thread as a fiber, once a backend made it one.
    static MAIN_FIBER: Cell<*mut c_void> = const { Cell::new(null_mut()) };
}

pub struct Fibers {
    /// The thread's own stack, as a fiber. Null: fibers are off.
    main: Cell<*mut c_void>,
    /// The stack of the message loop.
    pump: Cell<*mut c_void>,
    /// True while the pump fiber runs.
    in_pump: Cell<bool>,
}

impl Fibers {
    /// Fibers that are off. See [`Fibers::start`].
    pub fn off() -> Fibers {
        Fibers { main: Cell::new(null_mut()), pump: Cell::new(null_mut()), in_pump: Cell::new(false) }
    }

    /// Makes the pump fiber. It starts in `entry(param)` at the first
    /// [`Fibers::resume_pump`]. Returns false (and stays off) when the
    /// thread cannot use fibers: it is a fiber of somebody else already,
    /// or `RF_WIN32_FIBERS=0`.
    ///
    /// # Safety
    /// `entry` must never return, and `param` must stay valid as long as
    /// the pump can run (until [`Fibers::delete`]).
    pub unsafe fn start(&self, entry: unsafe extern "system" fn(*mut c_void), param: *mut c_void) -> bool {
        if std::env::var_os("RF_WIN32_FIBERS").is_some_and(|v| v == "0") {
            return false;
        }
        // SAFETY: plain Win32 calls. ConvertThreadToFiber fails (null) on a
        // thread that is a fiber already; we then run without fibers.
        unsafe {
            // A thread becomes a fiber only once: a second backend on the
            // same thread uses the same main fiber.
            let mut main = MAIN_FIBER.get();
            if main.is_null() {
                main = ConvertThreadToFiber(null_mut());
                MAIN_FIBER.set(main);
            }
            if main.is_null() {
                return false;
            }
            // 0: the default stack size of the program (1 MB, committed as used)
            let pump = CreateFiber(0, entry, param);
            if pump.is_null() {
                return false;
            }
            self.main.set(main);
            self.pump.set(pump);
        }
        true
    }

    pub fn enabled(&self) -> bool {
        !self.pump.get().is_null()
    }

    /// True while the message loop's fiber runs (so it may yield).
    pub fn in_pump(&self) -> bool {
        self.in_pump.get()
    }

    /// Main fiber: run the message loop until it yields.
    pub fn resume_pump(&self) {
        debug_assert!(self.enabled() && !self.in_pump.get());
        self.in_pump.set(true);
        // SAFETY: `pump` is a live fiber of this thread, and we are on the
        // main fiber (only `wait_events` calls this).
        unsafe { SwitchToFiber(self.pump.get()) };
        self.in_pump.set(false);
    }

    /// Pump fiber: let `wait_events` return. Comes back at the next
    /// `wait_events`.
    pub fn yield_to_main(&self) {
        debug_assert!(self.in_pump.get());
        // SAFETY: `main` is the thread's first fiber, suspended inside
        // `resume_pump`.
        unsafe { SwitchToFiber(self.main.get()) };
    }

    /// Frees the pump's stack. Call on the main fiber. Whatever the pump
    /// was in the middle of (a resize loop of Windows) is dropped without
    /// unwinding, which is fine for a backend that goes away.
    pub fn delete(&self) {
        let pump = self.pump.replace(null_mut());
        if !pump.is_null() && !self.in_pump.get() {
            // SAFETY: the fiber is suspended and nothing switches to it again.
            unsafe { DeleteFiber(pump) };
        }
        // The thread stays a fiber: other code of the app may have made
        // fibers of its own after us.
    }
}
