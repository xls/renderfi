//! macOS backend: AppKit through the Objective-C runtime (`rf-objc`), with
//! no crates and no Objective-C source files.
//!
//! # How it is put together
//!
//! - `app.rs`: `NSApplication` set-up (activation policy, the main menu,
//!   the app delegate), the wake event, the system appearance, and what
//!   the OS asks of the app (open these URLs, the Dock icon was clicked).
//! - `view.rs`: `RfView`, one `NSView` subclass per window. It is the
//!   window's content view, its delegate, its `NSTextInputClient` (input
//!   methods), its `NSDraggingDestination` and its `NSDraggingSource`.
//!   Every AppKit callback ends up there and becomes [`Event`]s.
//! - `pasteboard.rs`: `NSPasteboard` formats to and from MIME types, for
//!   the clipboard and for drag and drop.
//! - `ffi.rs`: framework links and constants.
//! - this file: the backend and window objects, the event loop, redraw
//!   pacing, the frame clock and the CPU present path.
//!
//! # The frame clock
//!
//! `Window::request_frame` follows the display with a `CADisplayLink` of
//! the window's view (`-[NSView displayLinkWithTarget:selector:]`, macOS
//! 14): it follows the screen the window is on and its refresh rate
//! (ProMotion too), and it gives the time the next frame will be on the
//! screen. The link runs while frame events come one per callback (a
//! run: something animates; a frame shown during a run is the request
//! for the next one, see `frame_clock.rs`), and for a short grace after
//! the last one (three callbacks, at least 50 ms). Then it pauses, so an
//! idle app has no wake-ups. Before macOS 14 (and with
//! `RF_FRAME_CLOCK=timer`) a timer at the screen's refresh rate stands in.
//!
//! What makes the frames follow the display and not the mouse:
//!
//! - the link is on the main run loop in `NSRunLoopCommonModes`, so it
//!   fires inside our wait (default mode) and inside AppKit's own loops;
//! - its callback ends the wait at once: it posts the wake event and stops
//!   the run loop (`Shared::wake_if_waiting`). A posted event alone can
//!   wait in the queue until the next input event;
//! - and in case the wait still does not end (the frame event then waits
//!   for the next callback, and the app draws at half the display rate):
//!   while the app waits for a frame, the wait has a deadline just after
//!   the link's next callback (`WindowState::link_due`), so a frame event
//!   in the queue is seen at the latest then;
//! - the link asks for the screen's full rate
//!   (`preferredFrameRateRange`, minimum 80 on a ProMotion screen;
//!   `RF_MAX_FPS` lowers it);
//! - while frames run, the app holds an `NSProcessInfo` activity (no App
//!   Nap, no timer coalescing); it ends when the app is idle.
//!
//! `RF_PLATFORM_LOG=1` prints, once a second, the link's measured callback
//! rate, the frames served of those callbacks, the requests that came
//! after their callback, the frame events that the app had not taken by
//! the next callback, and why the waits ended (see
//! `docs/platforms/macos.md`, "Frame pacing").
//!
//! # Pixels
//!
//! The view hosts one layer. For CPU frames it is a plain `CALayer` whose
//! contents are a `CGImage` of the frame. The Metal renderer (`rf-metal`)
//! gets the view from `RawHandle::AppKit` and puts its own `CAMetalLayer`
//! in that place. Either way the backend only keeps the layer's scale and
//! gravity right.
//!
//! # The event loop
//!
//! renderfi apps own their loop and call `wait_events`. AppKit wants to own
//! the loop (`[NSApp run]`). We run `[NSApp run]` only once, to finish
//! launching (the delegate stops it again right away), and then pump by
//! hand: `nextEventMatchingMask:untilDate:inMode:dequeue:` blocks until an
//! event, a deadline or a wake-up, and `sendEvent:` hands the event to
//! AppKit, which calls `RfView`. While nothing happens the thread sleeps in
//! the kernel: no timers, no polling.
//!
//! A [`Waker`](crate::Waker) posts an `NSEventTypeApplicationDefined` event
//! from any thread, which makes the blocked call return.
//!
//! One known limit of pumping by hand: while the user drags a window edge
//! or holds a menu open, AppKit runs its own inner loop inside `sendEvent:`
//! and `wait_events` does not return until the mouse is released. The
//! window content is anchored top-left meanwhile (not stretched) and is
//! redrawn at the new size right after.
//!
//! # State and re-entrancy
//!
//! AppKit calls back into `RfView` from inside `sendEvent:`, and sometimes
//! from inside our own calls (`setTitle:`, `makeKeyAndOrderFront:`). So all
//! shared state is in `Cell`s and short-lived `RefCell` borrows; no borrow
//! is held across a message send.
//!
//! Everything here must run on the main thread (AppKit's rule). Only the
//! waker may be used from other threads.
//!
//! # Public API only
//!
//! App Store rules forbid private API. This backend uses only classes,
//! methods, notifications and constants from Apple's public SDK headers: no
//! selector or class with a leading underscore, no CGS/SkyLight calls, no
//! private defaults keys. It sends no Apple events and writes no files, so
//! it runs inside the App Sandbox with no extra entitlements.
//!
//! Frameworks: AppKit, Foundation, QuartzCore, CoreGraphics,
//! CoreFoundation, Metal (linked for `CAMetalLayer`), libobjc.
//!
//! The less common calls, all documented by Apple:
//!
//! - event loop: `-[NSApplication nextEventMatchingMask:untilDate:inMode:dequeue:]`,
//!   `sendEvent:`, `postEvent:atStart:`,
//!   `+[NSEvent otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:]`,
//!   `-[NSRunningApplication isFinishedLaunching]`, `-[NSApplication stop:]`;
//! - keys: `-[NSEvent charactersByApplyingModifiers:]` (macOS 10.15),
//!   `-[NSResponder interpretKeyEvents:]`, the `NSTextInputClient` protocol,
//!   `-[NSTextInputContext discardMarkedText]` and
//!   `invalidateCharacterCoordinates`;
//! - scrolling and gestures: `scrollingDeltaX/Y`, `hasPreciseScrollingDeltas`,
//!   `phase`, `momentumPhase`, `magnification`;
//! - pointer lock: `CGAssociateMouseAndMouseCursorPosition` (CoreGraphics),
//!   `+[NSCursor hide]` and `unhide`, `-[NSEvent deltaX]` and `deltaY`;
//! - cursors: the `NSCursor` class cursors, and
//!   `+[NSCursor frameResizeCursorFromPosition:inDirections:]` (macOS 15;
//!   older systems have no public diagonal resize cursor and get the arrow);
//! - appearance: `-[NSApplication effectiveAppearance]`,
//!   `-[NSAppearance bestMatchFromAppearancesWithNames:]`,
//!   `+[NSColor controlAccentColor]`, `-[NSView viewDidChangeEffectiveAppearance]`,
//!   `NSSystemColorsDidChangeNotification`,
//!   `-[NSWorkspace accessibilityDisplayShouldReduceMotion]`,
//!   `accessibilityDisplayShouldIncreaseContrast`,
//!   `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification`;
//! - drag and drop: `NSDraggingDestination`, `NSDraggingSource`,
//!   `-[NSView beginDraggingSessionWithItems:event:source:]`, `NSDraggingItem`,
//!   `NSPasteboardItem`;
//! - screens: `-[NSWindow backingScaleFactor]`, `-[NSScreen visibleFrame]`,
//!   `-[NSScreen maximumFramesPerSecond]` (macOS 12);
//! - CPU frames: `CGImageCreate`, `CGDataProviderCreateWithCFData`,
//!   `-[CALayer setContents:]`.
//!
//! The oldest supported system is macOS 11.

mod app;
mod ffi;
mod pasteboard;
mod view;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use rf_util::time::Instant;
use std::time::Duration;

use rf_objc::{Bool, CGFloat, Id, NIL, NO, NSPoint, NSRect, NSSize, NSUInteger, Pool, YES, class, msg, msg_stret, nsstring};

use super::clipboard::{Answer, Want};
use super::frame_clock::{DEFAULT_FRAME_INTERVAL, DisplayClock};
use super::Tally;
use super::ime::Preedit;
use super::popup::place_popup;
use super::{BackendImpl, WakeImpl, WindowImpl, trace};
use crate::{
    AppEvent, Appearance, Backend, CursorIcon, DragAction, DragIcon, Error, Event, FrameSource, FrameTime, Material, MimeData, Modifiers, RawHandle,
    Selection, Subpixel, WindowDesc, WindowId,
};
use ffi::*;


/// Wakes the event loop. `woken` is the request; `posted` says that a wake
/// event is (probably) in the AppKit queue, so a burst of wake-ups posts
/// one event. The loop clears `posted` before every blocking wait: a wake
/// event can get lost inside an AppKit inner loop, and a stale flag would
/// make later wake-ups post nothing.
#[derive(Default)]
pub(super) struct Wake {
    woken: AtomicBool,
    posted: AtomicBool,
}

impl WakeImpl for Wake {
    fn wake(&self) {
        // The order matters; see `MacosBackend::wait_events`.
        self.woken.store(true, Ordering::SeqCst);
        if !self.posted.swap(true, Ordering::SeqCst) {
            app::post_wake_event();
        }
    }
}

type AppHandler = Rc<dyn Fn(AppEvent)>;

/// State shared by the backend, its windows and the AppKit callbacks. One
/// per process (AppKit has one app object), kept in a thread-local of the
/// main thread, so windows stay usable after the backend is dropped.
pub(super) struct Shared {
    events: RefCell<Vec<Event>>,
    /// Open windows, oldest first.
    windows: RefCell<Vec<Rc<WindowState>>>,
    /// True while `wait_events` blocks in AppKit. An event queued then (by
    /// a notification or a drag callback, not an `NSEvent`) must wake it.
    waiting: Cell<bool>,
    wake: Arc<Wake>,
    pub appearance: Cell<Appearance>,
    /// Where requests to the app go (`Platform::set_app_handler`).
    app_handler: RefCell<Option<AppHandler>>,
    /// Requests that came before a handler was set: macOS sends the files
    /// to open while the app finishes launching.
    app_events: RefCell<Vec<AppEvent>>,
    /// The `NSProcessInfo` activity (retained) held while a window
    /// animates, or nil. See `Shared::update_activity`.
    activity: Cell<Id>,
    /// Why the waits of `wait_events` ended, for `RF_PLATFORM_LOG`: see
    /// `WAIT_*`.
    wait_log: Cell<Tally<4>>,
}

/// A wait of `wait_events` ended for our wake event (a display frame,
/// another thread, a notification), ...
const WAIT_WAKE: usize = 0;
/// ... for another event (input, a window event of AppKit), ...
const WAIT_INPUT: usize = 1;
/// ... or with no event: its time was over (a timer of the frame clock,
/// the app's timeout), or the run loop was stopped (`wake_if_waiting`), ...
const WAIT_NONE: usize = 2;
/// ... or at the deadline after a display link callback, with a frame
/// event in the queue: the callback's wake-up did not end the wait.
const WAIT_LATE_FRAME: usize = 3;

thread_local! {
    static SHARED: Rc<Shared> = Rc::new(Shared {
        events: RefCell::new(Vec::new()),
        windows: RefCell::new(Vec::new()),
        waiting: Cell::new(false),
        wake: Arc::default(),
        appearance: Cell::new(Appearance::default()),
        app_handler: RefCell::new(None),
        app_events: RefCell::new(Vec::new()),
        activity: Cell::new(NIL),
        wait_log: Cell::new(Tally::new()),
    });
}

pub(super) fn shared() -> Rc<Shared> {
    SHARED.with(Rc::clone)
}

impl Shared {
    pub fn push(&self, event: Event) {
        self.events.borrow_mut().push(event);
        self.wake_if_waiting();
    }

    /// Ends the wait of `wait_events` when it is blocked. This runs on
    /// the main thread, inside that wait: a display link callback, a
    /// notification or a drag callback queued an event.
    ///
    /// The wake event alone is not enough here: the wait is
    /// `nextEventMatchingMask:untilDate:...`, which runs the run loop and
    /// looks into its event queue only when the run loop returns. Whether
    /// a callback makes it return depends on how AppKit and Core
    /// Animation deliver it, and when it does not, the posted event waits
    /// for the next input event: frames then follow the mouse. So the run
    /// loop is also stopped (`CFRunLoopStop`, public CoreFoundation API):
    /// it returns at once, AppKit finds the wake event (or gives nil),
    /// and `wait_events` reads the queue. `waiting` is only true inside
    /// our own wait, never inside an inner loop of AppKit (a menu, a
    /// window resize), so only our wait is stopped.
    fn wake_if_waiting(&self) {
        if self.waiting.get() {
            self.wake.wake();
            // SAFETY: the main thread's own run loop; it runs (we are inside it).
            unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
        }
    }

    /// Holds an `NSProcessInfo` activity while a window animates (its
    /// display link gives frame events, or its timer does), and ends it
    /// when all are idle. With it, macOS does not put the app into App
    /// Nap or coalesce its timers while frames run, even when the window
    /// is not in front. An idle app holds none, so it still costs nothing.
    fn update_activity(&self) {
        let on = self.windows.borrow().iter().any(|w| w.animating.get());
        let token = self.activity.get();
        if on == !token.is_null() {
            return;
        }
        // SAFETY: main thread; `processInfo` is a shared object;
        // `beginActivityWithOptions:reason:` gives an autoreleased token
        // that we retain until `endActivity:`.
        unsafe {
            let _pool = Pool::new();
            let info = msg![Id; class!("NSProcessInfo"), "processInfo"];
            if on {
                let reason = nsstring("renderfi animation");
                let token = msg![Id; info, "beginActivityWithOptions:reason:", ACTIVITY_ANIMATING, reason.id()];
                self.activity.set(rf_objc::retain(token));
                trace!("macos: activity begins (an animation runs: no App Nap, no timer coalescing)");
            } else {
                msg![(); info, "endActivity:", token];
                rf_objc::release(token);
                self.activity.set(NIL);
                trace!("macos: activity ends (idle)");
            }
        }
    }

    /// Notes why a wait ended; prints the counts once a second.
    fn log_wait(&self, kind: usize) {
        if !super::log_enabled() {
            return;
        }
        let mut tally = self.wait_log.get();
        if let Some((secs, [wake, input, none, late])) = tally.add(kind, Instant::now()) {
            let per = |n: u32| n as f64 / secs;
            trace!(
                "macos: waits ended per second: {:.0} by the wake event (display frames, other threads), {:.0} by input or AppKit events, {:.0} by a timer or a stopped run loop, {:.0} by the deadline after a display link callback with a frame event waiting (the wake-up came late)",
                per(wake),
                per(input),
                per(none),
                per(late)
            );
        }
        self.wait_log.set(tally);
    }

    /// True when a frame event of `window` is still in the queue.
    fn queued_frame(&self, window: WindowId) -> bool {
        self.events.borrow().iter().any(|e| matches!(e, Event::Frame { window: w, .. } if *w == window))
    }

    /// Queues a `Resized`. A drag on the window edge sends many; only the
    /// last one of a window is kept.
    fn push_resized(&self, window: WindowId, width: u32, height: u32, scale: f32) {
        let event = Event::Resized { window, width, height, scale };
        let mut events = self.events.borrow_mut();
        match events.iter_mut().find(|e| matches!(e, Event::Resized { window: w, .. } if *w == window)) {
            Some(old) => *old = event,
            None => events.push(event),
        }
        drop(events);
        self.wake_if_waiting();
    }

    /// A copy of the window list, so callers can send messages while
    /// walking it.
    pub fn windows(&self) -> Vec<Rc<WindowState>> {
        self.windows.borrow().clone()
    }

    fn by_id(&self, id: WindowId) -> Option<Rc<WindowState>> {
        self.windows.borrow().iter().find(|w| w.id == id).cloned()
    }

    /// A request to the app from the OS: to the handler, or kept until
    /// there is one.
    pub fn app_event(&self, event: AppEvent) {
        // The handler is called with no borrow held: it may set a new one.
        let handler = self.app_handler.borrow().clone();
        match handler {
            Some(f) => f(event),
            None => self.app_events.borrow_mut().push(event),
        }
    }

    /// Every window draws again (the appearance changed).
    pub fn redraw_all(&self) {
        for w in self.windows() {
            w.want_redraw();
        }
    }

    /// Cmd+Q, or Quit from the menu or the Dock: ask every normal window to
    /// close. False when there is none (then the app may just quit).
    pub fn close_all(&self) -> bool {
        let windows = self.windows();
        for w in windows.iter().filter(|w| w.popup.is_none()) {
            self.push(Event::CloseRequested { window: w.id });
        }
        windows.iter().any(|w| w.popup.is_none())
    }

    /// Popups with a grab close when the user clicks elsewhere. `clicked`
    /// is the `NSWindow` of the click, nil for "outside the app".
    pub fn close_popups_outside(&self, clicked: Id) {
        for w in self.windows() {
            if w.grab() && w.window != clicked {
                self.push(Event::CloseRequested { window: w.id });
            }
        }
    }

    /// The top popup that holds a grab: it gets the keys.
    fn grab_popup(&self) -> Option<Rc<WindowState>> {
        self.windows.borrow().iter().rev().find(|w| w.grab()).cloned()
    }

    /// Queues the `RedrawRequested` events that are due, and the `Frame`
    /// events that a timer owes. Returns how long to wait for the next
    /// one that is not due yet.
    fn collect_redraws(&self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        for w in self.windows.borrow().iter() {
            let mut clock = w.clock.get();
            if let Some(time) = clock.poll(now) {
                self.events.borrow_mut().push(Event::Frame { window: w.id, time });
                w.animating.set(true);
            }
            w.clock.set(clock);
            if let Some(wait) = clock.deadline().map(|d| d.saturating_duration_since(now)) {
                next = Some(next.map_or(wait, |n| n.min(wait)));
            }
            if !w.redraw.get() {
                continue;
            }
            let due = w.last_redraw.get().map_or(now, |t| t + w.frame_interval.get());
            if due <= now {
                w.redraw.set(false);
                w.last_redraw.set(Some(now));
                self.events.borrow_mut().push(Event::RedrawRequested { window: w.id });
            } else {
                let wait = due - now;
                next = Some(next.map_or(wait, |n| n.min(wait)));
            }
        }
        next
    }
}

/// One window: the AppKit objects and what the callbacks need. The view
/// holds a pointer to it (see `view::state`).
pub(super) struct WindowState {
    pub id: WindowId,
    /// `NSWindow`, owned.
    pub window: Id,
    /// `RfView`, owned. Its layer shows the frames: a plain `CALayer` for
    /// CPU frames at first; the Metal renderer puts its `CAMetalLayer` in
    /// its place (`-[NSView setLayer:]`). So the layer is always asked from
    /// the view, never kept.
    pub view: Id,
    /// `WindowDesc::transparent`: the window is not opaque and has a
    /// clear background.
    transparent: bool,
    /// `NSVisualEffectView` behind `view`, owned. Nil for a window that is
    /// not transparent. Hidden while no material is asked for.
    effect: Id,
    /// The material the effect view shows.
    material: Cell<Material>,
    /// The parent window and whether the popup holds a grab.
    pub popup: Option<(WindowId, bool)>,
    /// Logical width, logical height, scale.
    size: Cell<(u32, u32, f32)>,
    /// A `RedrawRequested` is owed.
    redraw: Cell<bool>,
    last_redraw: Cell<Option<Instant>>,
    frame_interval: Cell<Duration>,
    /// The frame clock (`Window::request_frame`).
    clock: Cell<DisplayClock>,
    /// The view's `CADisplayLink` (owned), or nil: not made yet, or this
    /// macOS has none (then a timer drives the clock).
    link: Cell<Id>,
    /// The link is not paused.
    link_running: Cell<bool>,
    /// The refresh rate of the window's screen (0: not known).
    screen_fps: Cell<u32>,
    /// Frame events come one after the other: an animation runs. See
    /// `Shared::update_activity`.
    animating: Cell<bool>,
    /// Display link callbacks without and with a frame event, and with
    /// the last frame event still in the queue, for `RF_PLATFORM_LOG`.
    link_log: Cell<Tally<3>>,
    /// When the link's last callback came: the next one is expected one
    /// link interval later (`link_due`).
    last_callback: Cell<Option<(Instant, Duration)>>,
    pub shared: Rc<Shared>,

    // input (used by view.rs)
    pub mods: Cell<Modifiers>,
    /// Which modifier keys are down, one bit per key (see `view::flags_changed`).
    pub mod_keys: Cell<u8>,
    pub cursor: Cell<CursorIcon>,
    pub pointer_inside: Cell<bool>,
    /// `Window::set_pointer_lock` is on (see `view::lock_pointer`).
    pub pointer_lock: Cell<bool>,
    /// The last mouse-down or drag `NSEvent`, retained: a drag out of the
    /// window must name the event that started it.
    pub last_mouse: Cell<Id>,
    pub ime_allowed: Cell<bool>,
    pub ime_area: Cell<(f32, f32, f32, f32)>,
    pub preedit: RefCell<Preedit>,
    /// True while a key press is inside `interpretKeyEvents:`. Text events
    /// made then wait in `key_events`, so they come after the `Key` event.
    pub in_key: Cell<bool>,
    pub key_events: RefCell<Vec<Event>>,

    // drag and drop (used by view.rs)
    /// The app's answer to the drag over this window.
    pub drop_accept: RefCell<Option<(String, DragAction)>>,
    pub drag_pos: Cell<(f32, f32)>,
    /// `NSDragOperation` bits that our own drag out allows.
    pub drag_out_mask: Cell<NSUInteger>,
    /// What the app was told last: `Lifecycle::Shown` (true) or `Hidden`.
    pub told_shown: Cell<bool>,
}

impl WindowState {
    pub fn grab(&self) -> bool {
        self.popup.is_some_and(|(_, grab)| grab)
    }

    /// Asks for a `RedrawRequested` (paced by `collect_redraws`).
    pub fn want_redraw(&self) {
        self.redraw.set(true);
        self.shared.wake_if_waiting();
    }

    /// Reads the view size and the screen scale. When they changed: the
    /// layers follow, and the app gets `Resized` and a redraw.
    pub fn refresh_size(&self) {
        // SAFETY: live view, window and layers; main thread.
        unsafe {
            let bounds = msg_stret![NSRect; self.view, "bounds"];
            let scale = msg![CGFloat; self.window, "backingScaleFactor"];
            let scale = if scale > 0.0 { scale } else { 1.0 };
            let size = ((bounds.size.width.round() as u32).max(1), (bounds.size.height.round() as u32).max(1), scale as f32);
            self.refresh_frame_interval();
            if size == self.size.get() {
                return;
            }
            self.size.set(size);
            let (pw, ph) = crate::physical_size(size.0, size.1, size.2);
            trace!("macos: window {} is {}x{} at scale {} ({pw}x{ph} px)", self.id.0, size.0, size.1, size.2);
            // One pixel of a frame is one pixel of the screen. While the
            // window is resized, the last frame stays at the top-left
            // corner and is not stretched. (The Metal renderer sets the
            // same scale on its layer, and the size of its drawables.)
            let layer = msg![Id; self.view, "layer"];
            without_animation(|| {
                msg![(); layer, "setContentsScale:", scale];
                msg![(); layer, "setContentsGravity:", kCAGravityTopLeft];
            });
            self.shared.push_resized(self.id, size.0, size.1, size.2);
            // a new size shows at once
            let mut clock = self.clock.get();
            clock.reset();
            self.clock.set(clock);
            self.want_redraw();
        }
    }

    /// Redraws are paced by the refresh rate of the window's screen
    /// (`RF_MAX_FPS` can lower it).
    fn refresh_frame_interval(&self) {
        // SAFETY: live window; `maximumFramesPerSecond` is checked first
        // (macOS 12 and later).
        let fps = unsafe {
            let screen = msg![Id; self.window, "screen"];
            if !screen.is_null() && rf_objc::responds_to(screen, rf_objc::sel!("maximumFramesPerSecond")) {
                msg![isize; screen, "maximumFramesPerSecond"].clamp(0, 1000) as u32
            } else {
                0
            }
        };
        let paced = match (fps, super::max_fps()) {
            (0, cap) => cap.unwrap_or(0),
            (fps, Some(cap)) => fps.min(cap),
            (fps, None) => fps,
        };
        self.frame_interval.set(if paced > 0 { Duration::from_secs_f64(1.0 / paced as f64) } else { DEFAULT_FRAME_INTERVAL });
        if self.screen_fps.replace(fps) != fps {
            trace!("macos: window {} is on a screen of {fps} Hz (0: not known); frame interval {:.2} ms", self.id.0, self.frame_interval.get().as_secs_f64() * 1e3);
            self.apply_rate_range();
        }
    }

    /// Asks the display link for the screen's full frame rate. A
    /// ProMotion screen changes its rate by what is shown: without this,
    /// macOS may run the link at a lower rate than the screen can, and
    /// only go up while the user moves the mouse. `RF_MAX_FPS` lowers it.
    fn apply_rate_range(&self) {
        let link = self.link.get();
        if link.is_null() {
            return;
        }
        let range = rate_range(self.screen_fps.get(), super::max_fps());
        // SAFETY: our live link; `setPreferredFrameRateRange:` (macOS 14)
        // is checked first. `CAFrameRateRange` is three floats by value.
        unsafe {
            if rf_objc::responds_to(link, rf_objc::sel!("setPreferredFrameRateRange:")) {
                msg![(); link, "setPreferredFrameRateRange:", range];
                trace!(
                    "macos: window {} display link frame rate range: minimum {}, maximum {}, preferred {}",
                    self.id.0,
                    range.minimum,
                    range.maximum,
                    range.preferred
                );
            } else {
                trace!("macos: window {} display link has no preferredFrameRateRange: the system picks the rate", self.id.0);
            }
        }
    }

}

impl WindowState {
    /// Show `material` behind the window's content: the visual effect view
    /// with the blur of what is behind the window, or with the vibrant
    /// sidebar material. Mica and acrylic (Windows) give the blur. A window
    /// that is not transparent has no effect view and shows none.
    fn set_material(&self, material: Material) {
        if self.effect.is_null() {
            return;
        }
        let shown = material.closest(&[Material::Blur, Material::Vibrancy]);
        // SAFETY: main thread; the effect view lives as long as `self`.
        unsafe {
            match shown {
                Material::None => msg![(); self.effect, "setHidden:", YES],
                _ => {
                    let kind = if shown == Material::Vibrancy { EFFECT_MATERIAL_SIDEBAR } else { EFFECT_MATERIAL_UNDER_WINDOW };
                    msg![(); self.effect, "setMaterial:", kind];
                    msg![(); self.effect, "setHidden:", NO];
                }
            }
        }
        self.material.set(shown);
    }

    /// See `Window::request_frame`.
    fn request_frame(&self) -> Option<FrameTime> {
        let mut clock = self.clock.get();
        if clock.source() == FrameSource::Timer {
            // (the window may be on a screen with another rate now)
            clock.set_source(self.frame_interval.get(), FrameSource::Timer);
        }
        let time = clock.request(Instant::now());
        self.clock.set(clock);
        if time.is_none() {
            self.run_link();
        }
        time
    }

    /// A frame was shown: the clock waits for the display's next frame.
    /// The link runs until then, so the clock is free again one frame
    /// later even if the app asks for nothing (the first frame after a
    /// pause must not wait).
    fn frame_shown(&self) {
        let mut clock = self.clock.get();
        clock.presented(Instant::now());
        self.clock.set(clock);
        self.run_link();
    }

    /// Lets the display link fire at the display's next frame. It keeps
    /// running while the app takes a frame event at every callback, and
    /// pauses itself at the first callback that nobody waited for. Makes
    /// the link at the first call. Without
    /// `-[NSView displayLinkWithTarget:selector:]` (before macOS 14) the
    /// clock goes to its timer for good.
    fn run_link(&self) {
        if self.clock.get().source() != FrameSource::Display {
            return;
        }
        // SAFETY: live view; main thread. The selector is checked first.
        // The link retains its target (the view) until `stop_link`.
        unsafe {
            if self.link.get().is_null() {
                if !rf_objc::responds_to(self.view, rf_objc::sel!("displayLinkWithTarget:selector:")) {
                    trace!(
                        "macos: window {}: no -[NSView displayLinkWithTarget:selector:] (before macOS 14): a timer at {:.1} Hz drives the frame clock",
                        self.id.0,
                        1.0 / self.frame_interval.get().as_secs_f64()
                    );
                    let mut clock = self.clock.get();
                    clock.set_source(self.frame_interval.get(), FrameSource::Timer);
                    self.clock.set(clock);
                    return;
                }
                let link = msg![Id; self.view, "displayLinkWithTarget:selector:", self.view, rf_objc::sel!("rfDisplayFrame:")];
                if link.is_null() {
                    trace!("macos: window {}: displayLinkWithTarget:selector: gave nil", self.id.0);
                    return;
                }
                // Common modes: the default mode (our wait) and the modes
                // of AppKit's own loops.
                msg![(); link, "addToRunLoop:forMode:", msg![Id; class!("NSRunLoop"), "mainRunLoop"], NSRunLoopCommonModes];
                self.link.set(rf_objc::retain(link));
                self.link_running.set(false);
                trace!("macos: window {} display link made (-[NSView displayLinkWithTarget:selector:]), on the main run loop in NSRunLoopCommonModes", self.id.0);
                self.apply_rate_range();
            }
            if !self.link_running.replace(true) {
                msg![(); self.link.get(), "setPaused:", NO];
            }
        }
    }

    /// The display link fired (`rfDisplayFrame:` of the view): the display
    /// takes a new frame, and says when that frame will be on the screen.
    pub fn display_frame(&self, link: Id) {
        let now = Instant::now();
        // SAFETY: AppKit gives the live link; main thread. The times are
        // seconds of the clock that `CACurrentMediaTime` reads.
        let (target, duration, media_now) = unsafe { (msg![f64; link, "targetTimestamp"], msg![f64; link, "duration"], CACurrentMediaTime()) };
        let ahead = target - media_now;
        let shown = if ahead >= 0.0 { now + Duration::from_secs_f64(ahead.min(1.0)) } else { now.checked_sub(Duration::from_secs_f64((-ahead).min(1.0))).unwrap_or(now) };
        let mut clock = self.clock.get();
        let known = duration.is_finite() && duration > 0.0;
        let link_interval = if known { Duration::from_secs_f64(duration.min(1.0)) } else { clock.interval() };
        if known {
            clock.feedback(shown, Some(link_interval), None);
        }
        self.last_callback.set(Some((now, link_interval)));
        // The frame event of the last callback is still in the queue: the
        // app has not woken up for it (that callback's wake-up did not end
        // its wait). Counted for the log.
        let stale = self.shared.queued_frame(self.id);
        let frame = clock.display_frame(now);
        let holds = clock.holds(now);
        self.clock.set(clock);
        self.log_link(now, if stale { 2 } else { frame.is_some() as usize }, duration, ahead);
        match frame {
            Some(time) => {
                // An animation runs: the link keeps running, so the app's
                // next request costs nothing and the display keeps seeing
                // that we want every frame.
                self.animating.set(true);
                self.shared.update_activity();
                // one frame event, the newest: never a burst
                if stale {
                    self.shared.events.borrow_mut().retain(|e| !matches!(e, Event::Frame { window, .. } if *window == self.id));
                }
                self.shared.push(Event::Frame { window: self.id, time });
            }
            // Nobody waited for this frame, but a run goes on (the grace):
            // the link keeps running and the activity is held, so a
            // request that comes a little late still makes this display
            // frame (the clock answers it at once).
            None if holds => {}
            None => {
                // Idle: pause until the next request. An idle app has no
                // wake-ups.
                // SAFETY: AppKit gives the live link; main thread.
                unsafe { msg![(); link, "setPaused:", YES] };
                self.link_running.set(false);
                self.animating.set(false);
                self.shared.update_activity();
            }
        }
    }

    /// When the wait of `wait_events` must end at the latest for this
    /// window: just after the link's next callback, while the app waits
    /// for a frame event. The callback ends the wait by itself
    /// (`Shared::wake_if_waiting`); this deadline is for the case that
    /// it does not, so that a frame event never waits in the queue for
    /// the callback after (that halves the frame rate). `None`: no
    /// deadline is needed.
    fn link_due(&self, now: Instant) -> Option<Instant> {
        if !self.link_running.get() || !self.clock.get().is_requested() {
            return None;
        }
        let (last, interval) = self.last_callback.get()?;
        // A little after the expected callback (callbacks come a little
        // early or late). While a callback is late, look every millisecond
        // for half an interval; then wait for the one after.
        let margin = Duration::from_micros(1500);
        let step = Duration::from_millis(1);
        let n = (now.saturating_duration_since(last).as_nanos() / interval.as_nanos().max(1)).clamp(1, u32::MAX as u128) as u32;
        for k in [n, n + 1] {
            let expected = last + interval * k;
            if now < expected + margin {
                return Some(expected + margin);
            }
            if now < expected + interval / 2 {
                return Some(now + step);
            }
        }
        Some(now + interval)
    }

    /// `RF_PLATFORM_LOG`: once a second, the measured callback rate of the
    /// display link, the frames it served and the requests that came late.
    /// `kind`: 0 no frame event, 1 a frame event, 2 the last frame event
    /// was still in the queue.
    fn log_link(&self, now: Instant, kind: usize, duration: f64, ahead: f64) {
        if !super::log_enabled() {
            return;
        }
        let mut tally = self.link_log.get();
        if let Some((secs, [idle, frames, stale])) = tally.add(kind, now) {
            let hz = if duration > 0.0 { 1.0 / duration } else { 0.0 };
            let mut clock = self.clock.get();
            let counts = clock.take_counts();
            self.clock.set(clock);
            let per = |n: u32| n as f64 / secs;
            trace!(
                "macos: window {} display link: {:.1} callbacks/s, {:.1} frames served/s ({} of {} callbacks served a frame); {} requests came after their callback; {} frame events were not taken by the next callback; the link's interval {:.2} ms ({hz:.0} Hz); the frame is on the screen in {:.2} ms",
                self.id.0,
                per(idle + frames + stale),
                per(counts.served),
                counts.served,
                counts.display_frames,
                counts.late_requests,
                stale,
                duration * 1e3,
                ahead * 1e3,
            );
        }
        self.link_log.set(tally);
    }

    /// The window closes: the link lets go of the view.
    fn stop_link(&self) {
        // SAFETY: the link is ours (or nil); main thread.
        unsafe {
            msg![(); self.link.get(), "invalidate"];
            rf_objc::release(self.link.replace(NIL));
        }
        self.link_running.set(false);
        self.animating.set(false);
    }
}

/// The frame rates to ask a display link for: the screen's own rate
/// (`screen_fps`, 0: not known, then up to 120), at most `max_fps`
/// (`RF_MAX_FPS`). The minimum is 80 where the screen can do more (a
/// ProMotion screen then does not drop to 60 or lower), else the maximum.
fn rate_range(screen_fps: u32, max_fps: Option<u32>) -> CAFrameRateRange {
    let screen = if screen_fps > 0 { screen_fps } else { 120 };
    let max = max_fps.map_or(screen, |cap| cap.min(screen)) as f32;
    CAFrameRateRange { minimum: max.min(80.0), maximum: max, preferred: max }
}

impl Drop for WindowState {
    fn drop(&mut self) {
        // SAFETY: we own one reference of each (nil is fine).
        unsafe {
            rf_objc::release(self.last_mouse.get());
            rf_objc::release(self.effect);
            rf_objc::release(self.view);
            rf_objc::release(self.window);
        }
    }
}

/// Runs layer changes without Core Animation's implicit animations (a
/// resized layer would fade and slide otherwise).
unsafe fn without_animation(f: impl FnOnce()) {
    // SAFETY: CATransaction class methods; begin and commit pair up.
    unsafe {
        msg![(); class!("CATransaction"), "begin"];
        msg![(); class!("CATransaction"), "setDisableActions:", YES];
        f();
        msg![(); class!("CATransaction"), "commit"];
    }
}

/// A `CGImage` (owned; release with `CGImageRelease`) of tightly packed
/// 0xAARRGGBB pixels. The pixels are copied. `bitmap_info` says how alpha
/// is read.
pub(super) unsafe fn cg_image(pixels: &[u32], width: u32, height: u32, bitmap_info: u32) -> *const c_void {
    debug_assert!(pixels.len() >= width as usize * height as usize);
    let bytes = width as usize * height as usize * 4;
    // SAFETY: `pixels` holds `bytes` bytes; CoreFoundation copies them. The
    // image retains the provider, the provider retains the data.
    unsafe {
        let data = CFDataCreate(std::ptr::null(), pixels.as_ptr().cast(), bytes as isize);
        let provider = CGDataProviderCreateWithCFData(data);
        let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        let image = CGImageCreate(width as usize, height as usize, 8, 32, width as usize * 4, space, bitmap_info, provider, std::ptr::null(), false, 0);
        CGColorSpaceRelease(space);
        CGDataProviderRelease(provider);
        CFRelease(data);
        image
    }
}

pub struct MacosBackend {
    shared: Rc<Shared>,
}

impl MacosBackend {
    pub fn connect() -> Result<Self, Error> {
        let shared = shared();
        app::setup(&shared)?;
        Ok(MacosBackend { shared })
    }

    /// Hands every queued `NSEvent` to AppKit without waiting.
    fn pump(&self) {
        // SAFETY: main thread (checked in `connect`); class objects.
        unsafe {
            let past = msg![Id; class!("NSDate"), "distantPast"];
            loop {
                let event = next_event(past);
                if event.is_null() {
                    break;
                }
                self.dispatch(event);
            }
        }
    }

    /// One `NSEvent`: ours (a wake-up), a special case, or AppKit's.
    unsafe fn dispatch(&self, event: Id) {
        // SAFETY: a live event from the queue; main thread.
        unsafe {
            let app = app::app();
            let kind = msg![NSUInteger; event, "type"];
            match kind {
                // A wake-up. The loop reads the flag itself.
                EVENT_APPLICATION_DEFINED => return,
                EVENT_LEFT_MOUSE_DOWN | EVENT_RIGHT_MOUSE_DOWN | EVENT_OTHER_MOUSE_DOWN => {
                    self.shared.close_popups_outside(msg![Id; event, "window"]);
                }
                EVENT_KEY_DOWN | EVENT_KEY_UP | EVENT_FLAGS_CHANGED => {
                    // A menu popup takes the keys, but its parent stays the
                    // key window (it keeps its active look, like under a
                    // native menu).
                    if let Some(popup) = self.shared.grab_popup() {
                        msg![(); popup.window, "sendEvent:", event];
                        return;
                    }
                    // AppKit does not send key-up to the window while
                    // Command is held. Send it ourselves, so every press
                    // gets its release.
                    if kind == EVENT_KEY_UP && msg![NSUInteger; event, "modifierFlags"] & MOD_COMMAND != 0 {
                        msg![(); msg![Id; app, "keyWindow"], "sendEvent:", event];
                        return;
                    }
                }
                _ => {}
            }
            msg![(); app, "sendEvent:", event];
        }
    }
}

/// `nextEventMatchingMask:untilDate:inMode:dequeue:`: the next event, or
/// nil when `until` (an `NSDate`) passes first.
unsafe fn next_event(until: Id) -> Id {
    // SAFETY: main thread; `until` is a live NSDate.
    unsafe {
        msg![Id; app::app(), "nextEventMatchingMask:untilDate:inMode:dequeue:", EVENT_MASK_ANY, until, NSDefaultRunLoopMode, YES]
    }
}

impl BackendImpl for MacosBackend {
    fn kind(&self) -> Backend {
        Backend::Macos
    }

    fn monitors(&self) -> Vec<crate::Monitor> {
        let _pool = Pool::new();
        let mut out = Vec::new();
        // SAFETY: main thread; `screens` is an NSArray of live NSScreens.
        // The frames are in points, from the bottom-left of the main
        // screen: the units of `Window::position`.
        unsafe {
            let screens = msg![Id; class!("NSScreen"), "screens"];
            let n = if screens.is_null() { 0 } else { msg![NSUInteger; screens, "count"] };
            for i in 0..n {
                let screen = msg![Id; screens, "objectAtIndex:", i];
                let f = msg_stret![NSRect; screen, "frame"];
                let named = msg![Bool; screen, "respondsToSelector:", rf_objc::sel!("localizedName")].get();
                let name = if named { rf_objc::string_from(msg![Id; screen, "localizedName"]) } else { format!("screen {i}") };
                let (width, height) = (f.size.width.max(0.0) as u32, f.size.height.max(0.0) as u32);
                out.push(crate::Monitor {
                    name,
                    x: f.origin.x as i32,
                    y: f.origin.y as i32,
                    width,
                    height,
                    logical_size: (width, height),
                    scale: msg![CGFloat; screen, "backingScaleFactor"] as f32,
                    // the first screen has the menu bar
                    primary: i == 0,
                });
            }
        }
        out
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        let _pool = Pool::new();
        let parent = match &desc.popup {
            Some(p) => Some(
                self.shared.by_id(p.parent).ok_or_else(|| Error(format!("popup: the parent window {} is closed", p.parent.0)))?,
            ),
            None => None,
        };
        let (width, height) = (desc.width.max(1) as CGFloat, desc.height.max(1) as CGFloat);
        let rect = NSRect::new(0.0, 0.0, width, height);
        let mut style = match (&desc.popup, desc.resizable) {
            (Some(_), _) => STYLE_BORDERLESS,
            (None, true) => STYLE_TITLED | STYLE_CLOSABLE | STYLE_MINIATURIZABLE | STYLE_RESIZABLE,
            (None, false) => STYLE_TITLED | STYLE_CLOSABLE | STYLE_MINIATURIZABLE,
        };
        // No decorations: a titled window (it can still take the keyboard)
        // whose content covers the title bar, with the title and buttons hidden.
        let bare = !desc.decorations && desc.popup.is_none();
        if bare {
            style |= STYLE_FULL_SIZE_CONTENT_VIEW;
        }
        // SAFETY: main thread (checked in `connect`). Every message goes to
        // an object made a few lines above; argument types follow the SDK
        // headers.
        let st = unsafe {
            let window = msg![Id; msg![Id; class!("NSWindow"), "alloc"], "initWithContentRect:styleMask:backing:defer:", rect, style, BACKING_BUFFERED, NO];
            if window.is_null() {
                return Err(Error("NSWindow could not be made".into()));
            }
            // We release the window ourselves when the `Window` is dropped.
            msg![(); window, "setReleasedWhenClosed:", NO];
            msg![(); window, "setRestorable:", NO];
            msg![(); window, "setTitle:", nsstring(&desc.title).id()];
            if bare {
                msg![(); window, "setTitlebarAppearsTransparent:", YES];
                msg![(); window, "setTitleVisibility:", TITLE_HIDDEN];
                // NSWindowCloseButton, NSWindowMiniaturizeButton, NSWindowZoomButton
                for button in 0..3usize {
                    let b = msg![Id; window, "standardWindowButton:", button];
                    if !b.is_null() {
                        msg![(); b, "setHidden:", YES];
                    }
                }
            }
            if let Some((w, h)) = desc.min_size.filter(|_| desc.resizable && desc.popup.is_none()) {
                msg![(); window, "setContentMinSize:", NSSize { width: w as CGFloat, height: h as CGFloat }];
            }

            let view = msg![Id; msg![Id; view::class(), "alloc"], "initWithFrame:", rect];
            // A layer-hosting view (set the layer first, then wantsLayer):
            // we own what the layer shows, AppKit never draws into it.
            let layer = rf_objc::new(class!("CALayer"));
            msg![(); layer, "setOpaque:", if desc.transparent { NO } else { YES }];
            msg![(); view, "setLayer:", layer];
            msg![(); view, "setWantsLayer:", YES];
            rf_objc::release(layer);

            // A transparent window: not opaque, a clear background, and a
            // visual effect view behind our view for the OS material. Both
            // views fill a plain container, which is the content view (our
            // view hosts its own layer, so it can have no views inside).
            let mut effect = NIL;
            if desc.transparent {
                msg![(); window, "setOpaque:", NO];
                msg![(); window, "setBackgroundColor:", msg![Id; class!("NSColor"), "clearColor"]];
                effect = msg![Id; msg![Id; class!("NSVisualEffectView"), "alloc"], "initWithFrame:", rect];
                msg![(); effect, "setAutoresizingMask:", AUTORESIZE_FILL];
                msg![(); effect, "setBlendingMode:", EFFECT_BEHIND_WINDOW];
                msg![(); effect, "setState:", EFFECT_STATE_ACTIVE];
                msg![(); effect, "setHidden:", YES];
                msg![(); view, "setAutoresizingMask:", AUTORESIZE_FILL];
            }

            let st = Rc::new(WindowState {
                id,
                window,
                view,
                transparent: desc.transparent,
                effect,
                material: Cell::new(Material::None),
                popup: desc.popup.map(|p| (p.parent, p.grab)),
                size: Cell::new((0, 0, 0.0)),
                redraw: Cell::new(false),
                last_redraw: Cell::new(None),
                frame_interval: Cell::new(DEFAULT_FRAME_INTERVAL),
                clock: Cell::new(DisplayClock::new(DEFAULT_FRAME_INTERVAL, if super::timer_clock_forced() { FrameSource::Timer } else { FrameSource::Display })),
                link: Cell::new(NIL),
                link_running: Cell::new(false),
                screen_fps: Cell::new(0),
                animating: Cell::new(false),
                link_log: Cell::new(Tally::new()),
                told_shown: Cell::new(true),
                last_callback: Cell::new(None),
                shared: self.shared.clone(),
                mods: Cell::default(),
                mod_keys: Cell::new(0),
                cursor: Cell::new(CursorIcon::Default),
                pointer_inside: Cell::new(false),
                pointer_lock: Cell::new(false),
                last_mouse: Cell::new(NIL),
                ime_allowed: Cell::new(false),
                ime_area: Cell::new((0.0, 0.0, 0.0, 0.0)),
                preedit: RefCell::default(),
                in_key: Cell::new(false),
                key_events: RefCell::default(),
                drop_accept: RefCell::new(None),
                drag_pos: Cell::new((-1.0, -1.0)),
                drag_out_mask: Cell::new(DRAG_NONE),
            });
            view::attach(&st);
            view::configure(view);
            self.shared.windows.borrow_mut().push(st.clone());

            if effect.is_null() {
                msg![(); window, "setContentView:", view];
            } else {
                let container = msg![Id; msg![Id; class!("NSView"), "alloc"], "initWithFrame:", rect];
                msg![(); container, "addSubview:", effect];
                msg![(); container, "addSubview:", view];
                msg![(); window, "setContentView:", container];
                rf_objc::release(container);
                st.set_material(desc.material);
            }
            msg![Bool; window, "makeFirstResponder:", view];
            msg![(); window, "setDelegate:", view];

            match (&desc.popup, &parent) {
                (Some(popup), Some(parent)) => {
                    msg![(); window, "setHasShadow:", YES];
                    msg![(); window, "setLevel:", LEVEL_POP_UP_MENU];
                    let origin = popup_origin(parent, popup.anchor, (width, height));
                    msg![(); window, "setFrameOrigin:", origin];
                    // A child window moves with its parent and is shown
                    // above it. It never becomes the key window; see
                    // `dispatch` for its keys.
                    msg![(); parent.window, "addChildWindow:ordered:", window, WINDOW_ABOVE];
                }
                _ => {
                    if desc.resizable {
                        msg![(); window, "setCollectionBehavior:", BEHAVIOR_FULL_SCREEN_PRIMARY];
                    }
                    match desc.position {
                        // opened again where it was: the frame's bottom-left corner
                        Some((x, y)) => msg![(); window, "setFrameOrigin:", NSPoint { x: x as CGFloat, y: y as CGFloat }],
                        None => msg![(); window, "center"],
                    }
                    msg![(); window, "makeKeyAndOrderFront:", NIL];
                    app::activate();
                }
            }
            st
        };
        // The first `Resized` and `RedrawRequested`, like every backend.
        st.refresh_size();
        Ok(Box::new(MacWindow { st }))
    }

    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        // Objects that AppKit autoreleases while we pump die with this pool.
        let _pool = Pool::new();
        let deadline = timeout.map(|t| Instant::now() + t);
        let wake = &self.shared.wake;
        let mut woken = false;
        loop {
            self.pump();
            let now = Instant::now();
            let next_redraw = self.shared.collect_redraws(now);
            // First forget the posted wake event, then read the request.
            // A `wake()` that comes after this read sees `posted == false`
            // and posts an event, which ends the wait below. The other
            // order could lose a wake-up.
            wake.posted.store(false, Ordering::SeqCst);
            woken |= wake.woken.swap(false, Ordering::SeqCst);
            if woken || !self.shared.events.borrow().is_empty() || deadline.is_some_and(|d| d <= now) {
                break;
            }
            // (just after the display link's next callback, while a frame
            // is asked for: see `WindowState::link_due`)
            let link_due = self.shared.windows.borrow().iter().filter_map(|w| w.link_due(now)).min();
            let until = [deadline, next_redraw.map(|d| now + d), link_due].into_iter().flatten().min();
            if until.is_none() {
                // Nothing is timed: windows that a timer drove are idle.
                // (A running display link wakes us; its window stays.)
                for w in self.shared.windows.borrow().iter().filter(|w| !w.link_running.get()) {
                    w.animating.set(false);
                }
                self.shared.update_activity();
            }
            // SAFETY: main thread; NSDate class methods give live dates.
            unsafe {
                let date = match until {
                    Some(t) => msg![Id; class!("NSDate"), "dateWithTimeIntervalSinceNow:", t.saturating_duration_since(now).as_secs_f64()],
                    None => msg![Id; class!("NSDate"), "distantFuture"],
                };
                self.shared.waiting.set(true);
                let event = next_event(date);
                self.shared.waiting.set(false);
                if event.is_null() {
                    // a frame event that waited for this deadline: the
                    // callback's wake-up did not end the wait
                    let late = link_due.is_some_and(|d| Instant::now() >= d) && self.shared.events.borrow().iter().any(|e| matches!(e, Event::Frame { .. }));
                    self.shared.log_wait(if late { WAIT_LATE_FRAME } else { WAIT_NONE });
                } else {
                    let ours = msg![NSUInteger; event, "type"] == EVENT_APPLICATION_DEFINED;
                    self.shared.log_wait(if ours { WAIT_WAKE } else { WAIT_INPUT });
                    self.dispatch(event);
                }
            }
        }
        std::mem::take(&mut *self.shared.events.borrow_mut())
    }

    fn inject(&mut self, event: Event) {
        self.shared.push(event);
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        self.shared.wake.clone()
    }

    fn appearance(&self) -> Appearance {
        self.shared.appearance.get()
    }

    fn set_app_handler(&self, handler: Box<dyn Fn(AppEvent)>) {
        let handler: AppHandler = Rc::from(handler);
        *self.shared.app_handler.borrow_mut() = Some(handler.clone());
        for event in std::mem::take(&mut *self.shared.app_events.borrow_mut()) {
            handler(event);
        }
    }
}

/// Where a popup goes: the bottom-left corner of its frame in screen
/// coordinates (AppKit's: y grows upwards). `anchor` is a rectangle in the
/// parent's view, `size` the popup's size, all in points.
unsafe fn popup_origin(parent: &WindowState, anchor: (i32, i32, u32, u32), size: (CGFloat, CGFloat)) -> NSPoint {
    // SAFETY: live parent view and window; main thread.
    unsafe {
        let rect = NSRect::new(anchor.0 as CGFloat, anchor.1 as CGFloat, anchor.2 as CGFloat, anchor.3 as CGFloat);
        let in_window = msg_stret![NSRect; parent.view, "convertRect:toView:", rect, NIL];
        let on_screen = msg_stret![NSRect; parent.window, "convertRectToScreen:", in_window];
        let screen = msg![Id; parent.window, "screen"];
        if screen.is_null() {
            return NSPoint { x: on_screen.origin.x, y: on_screen.origin.y - size.1 };
        }
        // The part of the screen without the menu bar and the Dock.
        let area = msg_stret![NSRect; screen, "visibleFrame"];
        let top = area.origin.y + area.size.height;
        // `place_popup` counts from the top-left corner of the area.
        let anchor = (
            (on_screen.origin.x - area.origin.x).round() as i32,
            (top - (on_screen.origin.y + on_screen.size.height)).round() as i32,
            on_screen.size.width.round() as i32,
            on_screen.size.height.round() as i32,
        );
        let (x, y) = place_popup(anchor, (size.0.round() as i32, size.1.round() as i32), (0, 0, area.size.width as i32, area.size.height as i32));
        NSPoint { x: area.origin.x + x as CGFloat, y: top - y as CGFloat - size.1 }
    }
}

struct MacWindow {
    st: Rc<WindowState>,
}

impl WindowImpl for MacWindow {
    fn id(&self) -> WindowId {
        self.st.id
    }

    fn size(&self) -> (u32, u32, f32) {
        self.st.size.get()
    }

    /// The frame's bottom-left corner in screen points.
    fn position(&self) -> Option<(i32, i32)> {
        let _pool = Pool::new();
        // SAFETY: main thread; the window lives as long as `st`.
        let frame = unsafe { msg_stret![NSRect; self.st.window, "frame"] };
        Some((frame.origin.x.round() as i32, frame.origin.y.round() as i32))
    }

    /// macOS draws text in gray levels only (no LCD text since 10.14).
    fn subpixel(&self) -> Subpixel {
        Subpixel::None
    }

    fn set_title(&mut self, title: &str) {
        // SAFETY: live window; main thread.
        unsafe { msg![(); self.st.window, "setTitle:", nsstring(title).id()] }
    }

    fn transparent(&self) -> bool {
        self.st.transparent
    }

    fn set_material(&mut self, material: Material) {
        self.st.set_material(material);
    }

    fn material(&self) -> Material {
        self.st.material.get()
    }

    fn set_size(&mut self, width: u32, height: u32) {
        let _pool = Pool::new();
        // SAFETY: live window; main thread. The delegate reports the new size.
        unsafe { msg![(); self.st.window, "setContentSize:", NSSize { width: width as CGFloat, height: height as CGFloat }] }
    }

    fn set_min_size(&mut self, size: Option<(u32, u32)>) {
        let (w, h) = size.unwrap_or((1, 1));
        // SAFETY: live window; main thread.
        unsafe { msg![(); self.st.window, "setContentMinSize:", NSSize { width: w as CGFloat, height: h as CGFloat }] }
    }

    /// The frame's bottom-left corner in screen points, as `position` gives it.
    fn set_position(&mut self, x: i32, y: i32) {
        // SAFETY: live window; main thread.
        unsafe { msg![(); self.st.window, "setFrameOrigin:", NSPoint { x: x as CGFloat, y: y as CGFloat }] }
    }

    fn set_visible(&mut self, visible: bool) {
        let _pool = Pool::new();
        // SAFETY: live window; main thread.
        unsafe {
            if visible {
                msg![(); self.st.window, "orderFront:", NIL];
            } else {
                msg![(); self.st.window, "orderOut:", NIL];
            }
        }
    }

    fn is_visible(&self) -> bool {
        // SAFETY: live window; main thread.
        unsafe { msg![Bool; self.st.window, "isVisible"].get() }
    }

    fn focus(&mut self) {
        let _pool = Pool::new();
        // SAFETY: live window; main thread.
        unsafe {
            msg![(); self.st.window, "makeKeyAndOrderFront:", NIL];
            app::activate();
        }
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.is_fullscreen() != fullscreen && self.st.popup.is_none() {
            let _pool = Pool::new();
            // SAFETY: live window; main thread. The window animates into
            // its own space; the delegate reports the new size.
            unsafe {
                msg![(); self.st.window, "setCollectionBehavior:", BEHAVIOR_FULL_SCREEN_PRIMARY];
                msg![(); self.st.window, "toggleFullScreen:", NIL];
            }
        }
    }

    fn is_fullscreen(&self) -> bool {
        // SAFETY: live window; main thread.
        unsafe { msg![NSUInteger; self.st.window, "styleMask"] & STYLE_FULL_SCREEN != 0 }
    }

    fn set_maximized(&mut self, maximized: bool) {
        // macOS "zooms" a window to fill the screen: `zoom:` goes both ways
        if self.is_maximized() != maximized && self.st.popup.is_none() && !self.is_fullscreen() {
            // SAFETY: live window; main thread.
            unsafe { msg![(); self.st.window, "zoom:", NIL] };
        }
    }

    fn is_maximized(&self) -> bool {
        // SAFETY: live window; main thread.
        unsafe { msg![Bool; self.st.window, "isZoomed"].get() }
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        if self.st.cursor.replace(cursor) != cursor {
            view::apply_cursor(&self.st);
        }
    }

    fn set_pointer_lock(&mut self, lock: bool) -> bool {
        if lock {
            return view::lock_pointer(&self.st);
        }
        view::unlock_pointer(&self.st, false);
        false
    }

    fn pointer_locked(&self) -> bool {
        self.st.pointer_lock.get()
    }

    fn request_redraw(&mut self) {
        self.st.want_redraw();
    }

    fn request_frame(&mut self) -> Option<FrameTime> {
        self.st.request_frame()
    }

    fn will_present(&mut self, _width: u32, _height: u32) {
        self.st.frame_shown();
    }

    fn presented(&mut self, _at: Instant) {
        self.st.frame_shown();
    }

    fn frame_interval(&self) -> Duration {
        self.st.clock.get().interval()
    }

    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        let _pool = Pool::new();
        // CoreGraphics wants rows without padding.
        let packed: Vec<u32>;
        let tight = if stride == width {
            &pixels[..width as usize * height as usize]
        } else {
            packed = pixels.chunks(stride as usize).take(height as usize).flat_map(|row| &row[..width as usize]).copied().collect();
            &packed
        };
        // SAFETY: `tight` holds width * height pixels; live layers; main
        // thread. The layer retains the image.
        unsafe {
            let image = cg_image(tight, width, height, BITMAP_BGRX);
            if image.is_null() {
                return Err(Error(format!("present: no CGImage for {width}x{height}")));
            }
            let layer = msg![Id; self.st.view, "layer"];
            without_animation(|| msg![(); layer, "setContents:", image as Id]);
            CGImageRelease(image);
        }
        self.st.frame_shown();
        Ok(())
    }

    fn raw_handle(&self) -> RawHandle {
        RawHandle::AppKit { ns_view: self.st.view, ns_window: self.st.window }
    }

    fn set_selection(&mut self, selection: Selection, data: MimeData) {
        // macOS has no primary selection.
        if selection == Selection::Clipboard {
            let _pool = Pool::new();
            // SAFETY: main thread.
            unsafe { pasteboard::write(pasteboard::general(), &data) };
        }
    }

    fn request_selection(&mut self, selection: Selection, want: Want) {
        let _pool = Pool::new();
        let event = match selection {
            // The pasteboard answers at once; the app still gets the answer
            // as an event, like on every OS.
            // SAFETY: main thread.
            Selection::Clipboard => unsafe { pasteboard::answer(pasteboard::general(), self.st.id, selection, &want) },
            Selection::Primary => Answer::for_want(self.st.id, selection, &want).event(None),
        };
        self.st.shared.push(event);
    }

    fn accept_drop(&mut self, mime: Option<&str>, action: DragAction) {
        *self.st.drop_accept.borrow_mut() = mime.map(|m| (m.to_string(), action));
    }

    fn start_drag(&mut self, data: MimeData, actions: &[DragAction], icon: Option<&DragIcon>) {
        let _pool = Pool::new();
        view::start_drag(&self.st, &data, actions, icon);
    }

    fn set_ime_allowed(&mut self, allowed: bool) {
        if self.st.ime_allowed.replace(allowed) != allowed && !allowed {
            view::discard_preedit(&self.st);
        }
    }

    fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        let area = (x, y, width, height);
        if self.st.ime_area.replace(area) != area {
            // SAFETY: live view; main thread. The input method asks for the
            // new place (`firstRectForCharacterRange:`) when it needs it.
            unsafe { msg![(); msg![Id; self.st.view, "inputContext"], "invalidateCharacterCoordinates"] }
        }
    }
}

impl Drop for MacWindow {
    fn drop(&mut self) {
        let _pool = Pool::new();
        let st = &self.st;
        st.shared.windows.borrow_mut().retain(|w| !Rc::ptr_eq(w, st));
        st.shared.update_activity();
        view::unlock_pointer(st, false);
        // SAFETY: live objects; main thread. After `detach` no callback
        // reaches the state any more.
        unsafe {
            st.stop_link();
            view::detach(st);
            msg![(); st.window, "setDelegate:", NIL];
            let parent = msg![Id; st.window, "parentWindow"];
            msg![(); parent, "removeChildWindow:", st.window];
            msg![(); st.window, "close"];
        }
    }
}

