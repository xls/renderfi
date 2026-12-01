//! Windows backend: Win32 windows and messages. No crates; the bindings
//! are in `ffi.rs`.
//!
//! # Files
//!
//! | file | what |
//! |---|---|
//! | `mod.rs` | the backend: start-up, the message loop, waking, redraw pacing |
//! | `fiber.rs` | why and how the message loop runs on its own stack |
//! | `window.rs` | one window: the window procedure, size, DPI, focus, cursor, CPU present |
//! | `input.rs` | mouse and keyboard messages to events (AltGr, surrogate pairs) |
//! | `ime.rs` | input methods through IMM32 |
//! | `clipboard.rs` | the clipboard |
//! | `dnd.rs` | drag and drop through OLE (drops in, drags out) |
//! | `formats.rs` | MIME types and Windows clipboard formats |
//! | `com.rs` | COM objects by hand, for `dnd.rs` |
//! | `settings.rs` | dark mode, accent color, ClearType, the monitor's refresh rate |
//! | `ffi.rs` | Win32 declarations |
//!
//! Code without Win32 calls that can be tested on any OS is outside this
//! folder: `vkey.rs` (virtual keys), `utf16.rs`, `backend/win_formats.rs`
//! (clipboard data layouts), `backend/pacer.rs`, `backend/ime.rs`,
//! `backend/popup.rs`, `backend/clipboard.rs` (which format to pick).
//!
//! # How events flow
//!
//! Windows calls the window procedure (`window::window_proc`) for every
//! message. The procedure turns messages into [`Event`]s and pushes them
//! to [`Shared::events`]. [`BackendImpl::wait_events`] runs the message
//! loop until that queue has something (or the timeout or a wake comes)
//! and returns the queue.
//!
//! # Threads
//!
//! Everything here runs on the thread that made the backend (the UI
//! thread). The only thing other threads touch is [`Wake`].
//!
//! # Units
//!
//! Windows counts in device pixels (the process is per-monitor DPI aware,
//! version 2). Events carry logical pixels: device pixels divided by the
//! window's scale (`GetDpiForWindow / 96`).
//!
//! # Debugging
//!
//! - `RF_PLATFORM_LOG=1` prints what the backend does (sizes, DPI changes,
//!   focus, IME, settings) to stderr.
//! - `RF_WIN32_FIBERS=0` runs the message loop on the app's stack.
//!
//! # Later work
//!
//! - IME through the Text Services Framework (TSF). IMM32 works with all
//!   current input methods (Windows maps TSF ones to it), but only TSF
//!   gives the text around the caret to the input method (reconversion,
//!   better predictions) and the touch keyboard its hints.
//! - Pen pressure and tilt (`GetPointerPenInfo`). Fingers and pens come
//!   from `WM_POINTER` messages with their ids (see `input.rs`), but
//!   `Event::Pointer` has no pressure yet.

mod clipboard;
mod com;
mod darkmode;
mod dnd;
mod ffi;
mod fiber;
mod formats;
mod ime;
mod input;
mod settings;
mod window;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use rf_util::time::Instant;
use std::time::Duration;

use super::pacer::Pace;
use super::popup::popups_to_close;
use super::{BackendImpl, Tally, WakeImpl, WindowImpl, trace};
use crate::utf16::to_wide;
use crate::{Appearance, Backend, Error, Event, WindowDesc, WindowId};
use ffi::*;
use fiber::Fibers;
use settings::Settings;
use window::WindowState;

/// Posted to the helper window by [`Wake::wake`]. Its only job is to make
/// the message loop (ours, or one of Windows' own) run once.
const WM_WAKE: u32 = WM_APP + 1;
/// The timer of the helper window that ends a wait inside one of Windows'
/// own message loops (see [`Shared::arm_modal_timer`]).
const MODAL_TIMER: usize = 1;

/// The Windows error code of the last failed call, as an [`Error`].
fn last_error(what: &str) -> Error {
    // SAFETY: reads a thread-local number.
    Error(format!("{what} failed (Windows error {})", unsafe { GetLastError() }))
}

/// What a [`crate::Waker`] holds. Used from any thread.
struct Wake {
    /// The helper window to post to. 0 after the backend is gone.
    helper: AtomicIsize,
    /// A wake that `wait_events` has not seen yet. Also keeps us from
    /// posting a message per call when a thread wakes in a loop.
    pending: AtomicBool,
}

impl WakeImpl for Wake {
    fn wake(&self) {
        if self.pending.swap(true, Ordering::AcqRel) {
            return; // the loop will see the flag anyway
        }
        let helper = self.helper.load(Ordering::Acquire);
        if helper != 0 {
            // SAFETY: PostMessageW may be called from any thread. If the
            // window is gone already, it fails and nothing happens.
            unsafe { PostMessageW(helper, WM_WAKE, 0, 0) };
        }
    }
}

/// State shared by the backend and its windows (one thread).
///
/// Fields are `Cell`s and short-lived `RefCell` borrows: window procedures
/// are re-entered (Windows calls them from inside calls like
/// `SetWindowPos`), so no borrow may be held across a Win32 call.
struct Shared {
    hinstance: HINSTANCE,
    /// A hidden window that only receives messages: wakes and a timer.
    helper: HWND,
    /// Events for the next `wait_events`.
    events: RefCell<Vec<Event>>,
    /// All open windows.
    windows: RefCell<Vec<Weak<WindowState>>>,
    wake: Arc<Wake>,
    fibers: Fibers,
    /// How many of Windows' own message loops (resize, move, menu) run now.
    modal_depth: Cell<u32>,
    /// When the running `wait_events` must return. `None`: no timeout.
    deadline: Cell<Option<Instant>>,
    /// A timer with sub-millisecond precision for short waits, or 0 on
    /// old Windows (then waits are rounded to the 15.6 ms system tick).
    timer: HANDLE,
    /// The desktop settings, read at start and when Windows says they
    /// changed.
    settings: Cell<Settings>,
    /// A drag out of a window that `start_drag` asked for. The message
    /// loop runs it (see `dnd.rs`).
    pending_drag: RefCell<Option<dnd::DragOut>>,
    /// Why the waits in `wait_for_messages` ended, for `RF_PLATFORM_LOG`:
    /// a swapchain's frame, a message, the timer or the time.
    wait_log: Cell<Tally<3>>,
    /// The system sleeps (`WM_POWERBROADCAST`): told once per change.
    frozen: Cell<bool>,
    /// The app was told of a log off or shut down that is not over.
    quit_told: Cell<bool>,
}

impl Shared {
    fn push(&self, event: Event) {
        super::push_event(&mut self.events.borrow_mut(), event);
    }

    /// A finger's or a pen's event: its moves merge like the mouse's.
    fn push_pointer(&self, event: Event) {
        super::touch::push_move(&mut self.events.borrow_mut(), event);
    }

    /// The system goes to sleep or woke up: tell the app once, not once
    /// per window.
    fn set_frozen(&self, frozen: bool) {
        if self.frozen.replace(frozen) != frozen {
            let change = if frozen { crate::Lifecycle::Freeze } else { crate::Lifecycle::Resume };
            self.push(Event::Lifecycle { window: WindowId::APP, change });
        }
    }

    /// Windows asks the app to end (log off, shut down): tell it once.
    fn quit_requested(&self) {
        if !self.quit_told.replace(true) {
            self.push(Event::Lifecycle { window: WindowId::APP, change: crate::Lifecycle::QuitRequested });
        }
    }

    fn quit_cancelled(&self) {
        self.quit_told.set(false);
    }

    fn push_all(&self, events: Vec<Event>) {
        self.events.borrow_mut().extend(events);
    }

    /// The open windows. A copy of the list, so the caller can call into
    /// Windows while it walks over it.
    fn open_windows(&self) -> Vec<Rc<WindowState>> {
        let mut list = self.windows.borrow_mut();
        list.retain(|w| w.strong_count() > 0);
        list.iter().filter_map(Weak::upgrade).collect()
    }

    /// Reads the desktop settings again (dark mode, accent, ClearType).
    /// When they changed, every window follows and gets a redraw.
    fn refresh_settings(&self) {
        let new = Settings::read();
        if new == self.settings.replace(new) {
            return;
        }
        trace!("settings changed: {new:?}");
        for w in self.open_windows() {
            settings::set_dark_title_bar(w.hwnd(), new.appearance.dark);
            w.request_redraw();
        }
    }

    /// Queues `RedrawRequested` for the windows whose redraw is due, and
    /// `Frame` for the windows whose frame clock a timer drives. Returns
    /// how long to wait for the next one that is not due yet.
    fn collect_redraws(&self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        let mut sooner = |d: Duration| next = Some(next.map_or(d, |n| n.min(d)));
        for w in self.open_windows() {
            match w.poll_redraw(now) {
                Pace::Idle => {}
                Pace::Due => self.push(Event::RedrawRequested { window: w.id() }),
                Pace::Wait(d) => sooner(d),
            }
            let (frame, wait) = w.poll_frame(now);
            if let Some(time) = frame {
                self.push(Event::Frame { window: w.id(), time });
            }
            wait.into_iter().for_each(&mut sooner);
        }
        next
    }

    /// True when `wait_events` should return now. Takes a pending wake.
    fn ready(&self, now: Instant) -> bool {
        // not short-circuit: the wake flag must be taken in every case
        let woken = self.wake.pending.swap(false, Ordering::AcqRel);
        woken || !self.events.borrow().is_empty() || self.deadline.get().is_some_and(|d| d <= now)
    }

    /// The smaller of the time to the deadline and `other`.
    fn wait_time(&self, now: Instant, other: Option<Duration>) -> Option<Duration> {
        let deadline = self.deadline.get().map(|d| d.saturating_duration_since(now));
        match (deadline, other) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Hands every waiting message to its window procedure.
    fn dispatch_pending(&self) {
        let mut msg = MSG::default();
        // SAFETY: the standard message loop. `msg` is a valid buffer.
        // WM_QUIT is not special for us: closing is the app's decision
        // (it gets `CloseRequested`).
        unsafe {
            while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                // makes WM_CHAR from WM_KEYDOWN
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// Sleeps until a message arrives or `wait` is over (`None`: no limit).
    /// Uses no CPU while waiting.
    ///
    /// The wait also ends when the swapchain of a window says that the
    /// display takes a new frame (`Window::set_frame_waitable`): that
    /// window's frame clock gets its frame. So the UI thread never blocks
    /// inside a present; it waits here, where input wakes it too.
    fn wait_for_messages(&self, wait: Option<Duration>) {
        // the handles: our timer first (when used), then the swapchains
        let mut handles = [0 as HANDLE; 1 + MAX_FRAME_WAITS];
        let mut count = 0;
        let mut millis = INFINITE;
        match wait {
            None => {}
            Some(d) if self.timer != 0 => {
                // negative: relative, in units of 100 ns; at least one unit
                let due = -((d.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
                // SAFETY: our own timer; `due` is valid for the call.
                unsafe { SetWaitableTimer(self.timer, &due, 0, null(), null(), 0) };
                handles[0] = self.timer;
                count = 1;
            }
            Some(d) => millis = millis_ceil(d),
        }
        let first_frame = count;
        let mut waiting: Vec<Rc<WindowState>> = Vec::new();
        for w in self.open_windows() {
            if let Some(handle) = w.frame_waitable().filter(|_| waiting.len() < MAX_FRAME_WAITS) {
                handles[count] = handle;
                count += 1;
                waiting.push(w);
            }
        }
        // SAFETY: MsgWaitForMultipleObjectsEx with `count` valid handles
        // (the swapchains live as long as their windows' renderers, which
        // take the handle back before they go). MWMO_INPUTAVAILABLE: also
        // return for messages that are in the queue already.
        let result = unsafe { MsgWaitForMultipleObjectsEx(count as u32, handles.as_ptr(), millis, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        // `WAIT_OBJECT_0 + i`: handle `i` was signaled (`+ count`: a message)
        let signaled = result.wrapping_sub(WAIT_OBJECT_0) as usize;
        if (first_frame..count).contains(&signaled) {
            waiting[signaled - first_frame].display_frame();
        }
        let kind = if (first_frame..count).contains(&signaled) {
            0
        } else if signaled == count {
            1
        } else {
            2
        };
        self.log_wait(kind, count - first_frame);
        if result == WAIT_FAILED {
            // Should not happen. Do not spin at full speed if it does.
            trace!("MsgWaitForMultipleObjectsEx failed: {:?}", last_error("wait"));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// In the middle of a callback from Windows: lets `wait_events` return
    /// so the app sees the events so far, and continues when the app asks
    /// for events again. Does nothing without fibers, or when the app's
    /// own stack runs (see `fiber.rs`).
    fn yield_to_app(&self) {
        if self.fibers.in_pump() {
            self.fibers.yield_to_main();
        }
    }

    /// The open popups that close on a click elsewhere, newest last.
    fn grab_popups(&self) -> Vec<Rc<WindowState>> {
        self.open_windows().into_iter().filter(|w| w.grabs()).collect()
    }

    /// The window that gets the keyboard instead of `focused`: the newest
    /// popup with a grab (a menu), if one is open.
    fn key_target(&self, focused: WindowId) -> WindowId {
        self.grab_popups().last().map_or(focused, |w| w.id())
    }

    /// A mouse press in `pressed` (`None`: outside all our client areas):
    /// the popups with a grab that the shared rule names are asked to
    /// close.
    fn close_popups(&self, pressed: Option<WindowId>) {
        let open = self.grab_popups();
        if open.is_empty() {
            return;
        }
        let popups: Vec<(WindowId, WindowId)> = open.iter().filter_map(|w| w.popup_parent().map(|parent| (w.id(), parent))).collect();
        for id in popups_to_close(&popups, pressed) {
            if let Some(popup) = open.iter().find(|w| w.id() == id) {
                popup.request_close();
            }
        }
    }

    /// Looks at the swapchains without waiting: a window whose display
    /// takes a new frame gets its frame event. `wait_events` does this in
    /// every call that does not wait (`pacer::pump_until_ready` says why):
    /// messages in the queue or a timeout of zero must not keep the
    /// frames away.
    fn look_at_frames(&self) {
        for w in self.open_windows() {
            let Some(handle) = w.frame_waitable() else { continue };
            // SAFETY: one valid handle (see `wait_for_messages`). No time
            // to wait and no kind of message to wake for: the call only
            // says whether the handle is signaled, and takes the signal.
            let result = unsafe { MsgWaitForMultipleObjectsEx(1, &handle, 0, 0, 0) };
            if result == WAIT_OBJECT_0 {
                w.display_frame();
                self.log_wait(0, 1);
            }
        }
    }

    /// `RF_PLATFORM_LOG`: counts why a wait ended and writes the line once
    /// a second. 0: a swapchain said the display takes a frame, 1: a
    /// message (input, a wake-up from another thread), 2: the timer or
    /// the time. `frames`: the swapchains the wait looked at.
    fn log_wait(&self, kind: usize, frames: usize) {
        if !super::log_enabled() {
            return;
        }
        let mut tally = self.wait_log.get();
        if let Some((secs, [by_frame, messages, timer])) = tally.add(kind, Instant::now()) {
            let per = |n: u32| n as f64 / secs;
            trace!(
                "waits ended per second: {:.0} by a swapchain's frame (waited on {} of them this time), {:.0} by messages (input, wake-ups), {:.0} by the timer or the time",
                per(by_frame),
                frames,
                per(messages),
                per(timer)
            );
        }
        self.wait_log.set(tally);
    }

    /// The message loop: runs until `wait_events` has something to return.
    fn pump_until_ready(&self) {
        crate::backend::pacer::pump_until_ready(&MessagePump { shared: self, wait: Cell::new(None) });
    }

    /// Called at the end of every window procedure call. Inside one of
    /// Windows' own message loops (resize, move, menu) this is the only
    /// place where we get control: let `wait_events` return from here
    /// when it has a reason to. See `fiber.rs`.
    fn modal_tick(&self) {
        if self.modal_depth.get() == 0 || !self.fibers.in_pump() {
            return;
        }
        let now = Instant::now();
        self.collect_redraws(now);
        if self.ready(now) {
            self.fibers.yield_to_main();
            // Back from the app: `wait_events` set a new deadline and
            // armed the timer for it.
        }
    }

    /// Inside one of Windows' own message loops nobody waits on our
    /// deadline: a timer message does. Sets the timer to the earliest of
    /// the deadline and the next redraw, or stops it when there is none.
    fn arm_modal_timer(&self) {
        let now = Instant::now();
        let next_redraw = self.collect_redraws(now);
        let pending = !self.events.borrow().is_empty() || self.wake.pending.load(Ordering::Acquire);
        let wait = if pending { Some(Duration::ZERO) } else { self.wait_time(now, next_redraw) };
        // SAFETY: the helper window is ours. Setting a timer that exists
        // replaces it.
        unsafe {
            match wait {
                Some(d) => SetTimer(self.helper, MODAL_TIMER, millis_ceil(d).max(1), null()),
                None => KillTimer(self.helper, MODAL_TIMER) as usize,
            };
        }
    }

    /// One of Windows' own message loops starts (`WM_ENTERSIZEMOVE`,
    /// `WM_ENTERMENULOOP`).
    fn modal_enter(&self) {
        self.modal_depth.set(self.modal_depth.get() + 1);
        if self.fibers.in_pump() {
            self.arm_modal_timer();
        }
    }

    /// ... and ends.
    fn modal_exit(&self) {
        self.modal_depth.set(self.modal_depth.get().saturating_sub(1));
        if self.modal_depth.get() == 0 {
            // SAFETY: the helper window is ours; no timer is fine too.
            unsafe { KillTimer(self.helper, MODAL_TIMER) };
        }
    }
}

/// The backend's message loop as the parts of `pacer::pump_until_ready`.
struct MessagePump<'a> {
    shared: &'a Shared,
    /// How long the next wait may take: set by `ready`.
    wait: Cell<Option<Duration>>,
}

impl crate::backend::pacer::Pump for MessagePump<'_> {
    fn dispatch(&self) {
        // Take the drag out of the cell first: the drag runs for a long
        // time and calls back into us.
        let drag = self.shared.pending_drag.borrow_mut().take();
        if let Some(drag) = drag {
            self.shared.run_drag(drag);
        }
        self.shared.dispatch_pending();
    }

    fn ready(&self) -> bool {
        let now = Instant::now();
        let next_redraw = self.shared.collect_redraws(now);
        self.wait.set(self.shared.wait_time(now, next_redraw));
        self.shared.ready(now)
    }

    fn look_at_frames(&self) {
        self.shared.look_at_frames();
    }

    fn wait(&self) {
        self.shared.wait_for_messages(self.wait.get());
    }
}

/// Most windows whose swapchain one wait can watch (Windows allows 63
/// handles in all). More windows than this fall back to the timer of a
/// display that says nothing (`frame_clock::late_wait`, up to `STALLED`).
const MAX_FRAME_WAITS: usize = 15;

/// A duration as whole milliseconds, rounded up (a wait must not end
/// early), below `INFINITE`.
fn millis_ceil(d: Duration) -> u32 {
    d.as_nanos().div_ceil(1_000_000).min(INFINITE as u128 - 1) as u32
}

/// The entry of the pump fiber: the message loop, forever.
unsafe extern "system" fn pump_fiber(param: *mut c_void) {
    // SAFETY: `param` is the `Shared` of the backend, which deletes this
    // fiber before it lets go of `Shared` (see `Drop for WindowsBackend`).
    let shared = unsafe { &*(param as *const Shared) };
    loop {
        shared.pump_until_ready();
        shared.fibers.yield_to_main();
    }
}

/// The window procedure of the helper window. Wake and timer messages
/// need no handling of their own: that they arrived is enough, also
/// inside one of Windows' own message loops.
unsafe extern "system" fn helper_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the pointer was stored by `connect` and is cleared in
    // `Drop for WindowsBackend` before `Shared` can go away.
    unsafe {
        let result = DefWindowProcW(hwnd, msg, wparam, lparam);
        let shared = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
        if let Some(shared) = shared.as_ref() {
            shared.modal_tick();
        }
        result
    }
}

/// Registers a window class. A class that exists already (a second
/// backend in the same process) is fine.
fn register_class(hinstance: HINSTANCE, name: &[u16], proc: WNDPROC) -> Result<(), Error> {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: 0,
        // The cursor is set in WM_SETCURSOR, the background is never
        // erased (the app draws every pixel).
        hCursor: 0,
        hbrBackground: 0,
        lpszMenuName: null(),
        lpszClassName: name.as_ptr(),
        hIconSm: 0,
    };
    // SAFETY: `class` is fully set and `name` ends with a NUL.
    unsafe {
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(last_error("RegisterClassExW"));
        }
    }
    Ok(())
}

pub struct WindowsBackend {
    shared: Rc<Shared>,
}

impl WindowsBackend {
    pub fn connect() -> Result<WindowsBackend, Error> {
        // SAFETY: start-up calls with valid arguments; each result is
        // checked where a failure matters.
        unsafe {
            // Per-monitor DPI awareness, version 2: Windows tells us each
            // monitor's DPI and scales the title bar itself. This fails
            // when the awareness was set before (by the app's manifest,
            // which is the better place): then that setting stays.
            if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
                trace!("DPI awareness was already set (manifest or host app)");
            }
            // OLE, for drag and drop. It stays on for the life of the
            // thread: windows and their drop targets can outlive us.
            let ole = OleInitialize(null_mut());
            if ole < 0 {
                // RPC_E_CHANGED_MODE: the host set the thread up for
                // multi-threaded COM, which OLE cannot use.
                trace!("OleInitialize failed ({ole:#x}{}): no drag and drop", if ole == RPC_E_CHANGED_MODE { ", the thread is multi-threaded COM" } else { "" });
            }
            let hinstance = GetModuleHandleW(null());
            register_class(hinstance, &to_wide(window::CLASS_NAME), window::window_proc)?;
            let helper_class = to_wide("renderfi.helper");
            register_class(hinstance, &helper_class, helper_proc)?;
            let helper = CreateWindowExW(0, helper_class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, 0, hinstance, null_mut());
            if helper == 0 {
                return Err(last_error("CreateWindowExW (helper window)"));
            }
            // Dark common dialogs and menus (the title bar is set per window).
            darkmode::set(crate::appearance::env_scheme());
            // 0 on Windows before 10 version 1803: see `Shared::timer`.
            let timer = CreateWaitableTimerExW(null(), null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS);

            let shared = Rc::new(Shared {
                hinstance,
                helper,
                events: RefCell::new(Vec::new()),
                windows: RefCell::new(Vec::new()),
                wake: Arc::new(Wake { helper: AtomicIsize::new(helper), pending: AtomicBool::new(false) }),
                fibers: Fibers::off(),
                modal_depth: Cell::new(0),
                deadline: Cell::new(None),
                timer,
                settings: Cell::new(Settings::read()),
                pending_drag: RefCell::new(None),
                wait_log: Cell::new(Tally::new()),
                frozen: Cell::new(false),
                quit_told: Cell::new(false),
            });
            let ptr = Rc::as_ptr(&shared);
            SetWindowLongPtrW(helper, GWLP_USERDATA, ptr as isize);
            let fibers = shared.fibers.start(pump_fiber, ptr as *mut c_void);
            trace!("connected: fibers {}, precise timer {}, settings {:?}", fibers, timer != 0, shared.settings.get());
            Ok(WindowsBackend { shared })
        }
    }
}

impl Drop for WindowsBackend {
    fn drop(&mut self) {
        let sh = &self.shared;
        // Wakers may live longer than the backend: they must not post to
        // a window handle that Windows may give to somebody else.
        sh.wake.helper.store(0, Ordering::Release);
        sh.fibers.delete();
        // SAFETY: the helper window and the timer are ours. The pointer
        // in the helper window is cleared first: windows keep `Shared`
        // alive, but the helper must not use it while it is destroyed.
        unsafe {
            SetWindowLongPtrW(sh.helper, GWLP_USERDATA, 0);
            DestroyWindow(sh.helper);
            if sh.timer != 0 {
                CloseHandle(sh.timer);
            }
        }
    }
}

impl BackendImpl for WindowsBackend {
    fn kind(&self) -> Backend {
        Backend::Windows
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        window::create(&self.shared, id, desc)
    }

    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        let sh = &self.shared;
        // A timeout too large to add to a time means "no timeout".
        sh.deadline.set(timeout.and_then(|t| Instant::now().checked_add(t)));
        if sh.fibers.enabled() {
            if sh.modal_depth.get() > 0 {
                // The pump is inside a resize or menu loop of Windows.
                sh.arm_modal_timer();
            }
            sh.fibers.resume_pump();
        } else {
            sh.pump_until_ready();
        }
        std::mem::take(&mut *sh.events.borrow_mut())
    }

    fn inject(&mut self, event: Event) {
        self.shared.push(event);
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        self.shared.wake.clone()
    }

    fn appearance(&self) -> Appearance {
        self.shared.settings.get().appearance
    }

    fn set_preferred_dark(&mut self, dark: Option<bool>) {
        darkmode::set(dark);
    }

    fn monitors(&self) -> Vec<crate::Monitor> {
        settings::monitors()
    }
}
