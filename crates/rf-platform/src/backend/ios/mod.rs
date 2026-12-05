//! iOS and iPadOS backend: UIKit through the Objective-C runtime
//! (`rf-objc`), with no crates and no Objective-C source files.
//!
//! # How it is put together
//!
//! - `view.rs`: the classes made at run time: the app delegate, the scene
//!   delegate, `RfViewController` and `RfView` (one per window). Every
//!   UIKit callback ends up there and becomes [`Event`]s.
//! - `ffi.rs`: UIKit links and constants (Core Foundation, Core Graphics
//!   and Core Animation are in `backend/apple.rs`, shared with macOS).
//! - `motion.rs`: the device's tilt from Core Motion.
//! - this file: launching, the backend and window objects, the event
//!   loop, the frame clock, appearance, the clipboard and haptics.
//!
//! # Launching, and an app that owns its loop
//!
//! UIKit must own the start of the process: `UIApplicationMain` sets the
//! app up and never returns. renderfi apps own their loop and call
//! `wait_events`. Both fit with [`launch`] (`rf_platform::launch`): it
//! keeps the app's code, calls `UIApplicationMain`, and runs the code
//! once the window scene is connected, from a timer of the main run
//! loop (zero delay). From then on the app's loop runs inside that
//! timer: `wait_events` runs the main run loop (`CFRunLoopRunInMode`),
//! and UIKit delivers touches, keys, scene changes and display frames
//! there. When the app's code returns, the process ends (`exit`): an iOS
//! app is not supposed to quit by itself, so apps should not end their
//! loop. `rf_app::run` calls `launch` itself, so an app made with it
//! needs no change. An app with a loop of its own wraps its `main` in
//! `rf_platform::launch(|| ...)`.
//!
//! The app uses the scene life cycle: the Info.plist's
//! `UIApplicationSceneManifest` names our scene delegate class
//! (`RfSceneDelegate`, made at run time; `scripts/build_ios.sh` writes the
//! entry). The delegate keeps the `UIWindowScene` for the window. (The app
//! delegate also answers `configurationForConnectingSceneSession`, for an
//! Info.plist with a manifest and no configuration; with the entry, UIKit
//! does not ask.)
//!
//! # One window
//!
//! An iPhone shows one window per scene, and this backend has one scene:
//! the first `create_window` gets the scene's window and fills the
//! screen, the size asked for is ignored. A second window and popup
//! windows are refused, the same as on the web (renderfi draws menus,
//! selects and tooltips inside the window when there are no popup
//! windows).
//!
//! # Pixels
//!
//! `RfView` is the root view of the window's view controller. CPU frames
//! are the contents of its layer (a `CGImage`). The Metal renderer
//! (`rf-metal`) gets the view from `RawHandle::UiKit` and adds a
//! `CAMetalLayer` that fills it.
//!
//! # The frame clock
//!
//! A `CADisplayLink` on the main run loop in the common modes, as on
//! macOS (`backend/apple.rs` has the shared timing): it runs while frame
//! events are asked for and pauses when the app is idle. ProMotion
//! screens need `CADisableMinimumFrameDurationOnPhone` in the Info.plist
//! to go above 60 Hz on an iPhone.
//!
//! # The background
//!
//! iOS ends an app that uses the GPU in the background. When the scene
//! goes to the background, the window becomes not ready
//! (`Window::is_ready`), the app gets `Lifecycle::Hidden` and `Freeze`,
//! and the display link stops; rf-app draws nothing until `Shown`.
//!
//! # Public API only
//!
//! Only classes, methods, functions and constants from Apple's public SDK
//! headers, so apps can go to the App Store.

mod ffi;
mod fields;
mod motion;
mod view;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rf_objc::{Bool, CGFloat, Id, NIL, NSInteger, NSRect, NSUInteger, Obj, Pool, YES, class, msg, msg_stret, nsstring, string_from};
use rf_util::time::Instant;

use super::clipboard::{self, Answer, Want};
use super::frame_clock::{DEFAULT_FRAME_INTERVAL, DisplayClock};
use super::touch::Touches;
use super::{BackendImpl, WakeImpl, WindowImpl, trace};
use crate::{
    AppEvent, Appearance, Backend, CursorIcon, DragAction, DragIcon, Error, Event, FrameSource, FrameTime, Haptic, Lifecycle, MimeData,
    Modifiers, MouseButton, PointerDevices, RawHandle, Selection, Subpixel, WindowDesc, WindowId,
};
use ffi::*;

/// Wakes the event loop from any thread: a run loop source of the main
/// run loop, signalled. The source's own callback does nothing; handling
/// it makes `CFRunLoopRunInMode` return.
pub(super) struct Wake {
    woken: AtomicBool,
    /// The `CFRunLoopSource` (never freed: one per process).
    source: usize,
    /// The main run loop.
    run_loop: usize,
}

impl WakeImpl for Wake {
    fn wake(&self) {
        self.woken.store(true, Ordering::SeqCst);
        // SAFETY: both live for the whole process; Core Foundation allows
        // these two calls from any thread.
        unsafe {
            CFRunLoopSourceSignal(self.source as *const c_void);
            CFRunLoopWakeUp(self.run_loop as *const c_void);
        }
    }
}

impl Wake {
    fn new() -> Wake {
        unsafe extern "C" fn nothing(_info: *const c_void) {}
        let mut context = CFRunLoopSourceContext {
            version: 0,
            info: std::ptr::null_mut(),
            retain: std::ptr::null(),
            release: std::ptr::null(),
            copy_description: std::ptr::null(),
            equal: std::ptr::null(),
            hash: std::ptr::null(),
            schedule: std::ptr::null(),
            cancel: std::ptr::null(),
            perform: Some(nothing),
        };
        // SAFETY: main thread (the shared state is made there); the
        // context is copied by `CFRunLoopSourceCreate`.
        unsafe {
            let run_loop = CFRunLoopGetMain();
            let source = CFRunLoopSourceCreate(std::ptr::null(), 0, &mut context);
            CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
            Wake { woken: AtomicBool::new(false), source: source as usize, run_loop: run_loop as usize }
        }
    }
}

type AppHandler = Rc<dyn Fn(AppEvent)>;

/// State shared by the backend, its window and the UIKit callbacks. One
/// per process, in a thread-local of the main thread.
pub(super) struct Shared {
    events: RefCell<Vec<Event>>,
    windows: RefCell<Vec<Rc<WindowState>>>,
    /// True while `wait_events` runs the run loop.
    waiting: Cell<bool>,
    wake: Arc<Wake>,
    appearance: Cell<Appearance>,
    app_handler: RefCell<Option<AppHandler>>,
    app_events: RefCell<Vec<AppEvent>>,
    /// The `UIWindowScene` (retained), nil before it connects.
    pub scene: Cell<Id>,
    /// The scene is in the foreground: the app may draw.
    pub foreground: Cell<bool>,
    /// The app's code, kept by `launch` until the scene connects.
    main: RefCell<Option<Box<dyn FnOnce() -> i32>>>,
    /// `UIApplicationMain` runs (set by `launch`).
    launched: Cell<bool>,
    /// The fingers and pens that are down.
    pub touches: RefCell<Touches>,
    /// `UITouch*` of each finger that is down, its id, and the button of a
    /// mouse on an iPad (`None` for fingers and pens).
    pub touch_ids: RefCell<Vec<(usize, u32, Option<MouseButton>)>>,
    next_touch: Cell<u32>,
    /// The feedback generators, made at the first use (retained).
    haptics: RefCell<Vec<(Haptic, Obj)>>,
}

thread_local! {
    static SHARED: Rc<Shared> = Rc::new(Shared {
        events: RefCell::new(Vec::new()),
        windows: RefCell::new(Vec::new()),
        waiting: Cell::new(false),
        wake: Arc::new(Wake::new()),
        appearance: Cell::new(Appearance { pointer: PointerDevices::from_devices(false, true), ..Appearance::default() }),
        app_handler: RefCell::new(None),
        app_events: RefCell::new(Vec::new()),
        scene: Cell::new(NIL),
        foreground: Cell::new(true),
        main: RefCell::new(None),
        launched: Cell::new(false),
        touches: RefCell::default(),
        touch_ids: RefCell::default(),
        next_touch: Cell::new(1),
        haptics: RefCell::default(),
    });
}

pub(super) fn shared() -> Rc<Shared> {
    SHARED.with(Rc::clone)
}

/// See `rf_platform::launch`. `main` gives the exit code.
pub fn launch(main: Box<dyn FnOnce() -> i32>) -> ! {
    let shared = shared();
    if shared.launched.replace(true) {
        // already inside UIKit (a launched app calls `rf_app::run`): run it
        let code = main();
        std::process::exit(code);
    }
    *shared.main.borrow_mut() = Some(main);
    view::register_classes();
    trace!("ios: UIApplicationMain starts");
    // UIKit wants the C arguments; they live until the process ends.
    let args: Vec<std::ffi::CString> = std::env::args().filter_map(|a| std::ffi::CString::new(a).ok()).collect();
    let mut argv: Vec<*mut std::ffi::c_char> = args.iter().map(|a| a.as_ptr() as *mut _).collect();
    argv.push(std::ptr::null_mut());
    std::mem::forget(args);
    let argc = argv.len() as i32 - 1;
    let argv = Box::leak(argv.into_boxed_slice()).as_mut_ptr();
    // SAFETY: main thread (the process's `main`); the delegate class was
    // registered above.
    unsafe {
        let delegate = nsstring("RfAppDelegate");
        UIApplicationMain(argc, argv, NIL, delegate.id());
    }
    unreachable!("UIApplicationMain returned");
}

impl Shared {
    pub fn push(&self, event: Event) {
        self.events.borrow_mut().push(event);
        self.wake_if_waiting();
    }

    /// A pointer move: merged with the last move of the same pointer.
    pub fn push_move(&self, event: Event) {
        super::touch::push_move(&mut self.events.borrow_mut(), event);
        self.wake_if_waiting();
    }

    /// Ends the wait of `wait_events` when a UIKit callback queued an
    /// event inside it (the same as on macOS: the run loop is stopped, so
    /// the wait returns at once and reads the queue).
    fn wake_if_waiting(&self) {
        if self.waiting.get() {
            // SAFETY: the main thread's own run loop; it runs (we are inside it).
            unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
        }
    }

    /// The scene connected: the app's code runs (from a timer, so UIKit
    /// finishes the connection first).
    pub fn start_main(&self) {
        let Some(main) = self.main.borrow_mut().take() else { return };
        trace!("ios: the scene is connected; the app's code runs");
        let code = main();
        trace!("ios: the app's code returned {code}; the process ends");
        std::process::exit(code);
    }

    pub fn windows(&self) -> Vec<Rc<WindowState>> {
        self.windows.borrow().clone()
    }

    pub fn app_event(&self, event: AppEvent) {
        let handler = self.app_handler.borrow().clone();
        match handler {
            Some(f) => f(event),
            None => self.app_events.borrow_mut().push(event),
        }
    }

    /// The app as a whole changed (`WindowId::APP`).
    pub fn app_lifecycle(&self, change: Lifecycle) {
        self.push(Event::Lifecycle { window: WindowId::APP, change });
    }

    /// The scene went to the background (`false`) or came back.
    pub fn set_foreground(&self, on: bool) {
        if self.foreground.replace(on) == on {
            return;
        }
        trace!("ios: the scene is in the {}", if on { "foreground" } else { "background" });
        if !on {
            self.app_lifecycle(Lifecycle::Freeze);
        } else {
            self.app_lifecycle(Lifecycle::Resume);
        }
        for w in self.windows() {
            self.push(Event::Lifecycle { window: w.id, change: if on { Lifecycle::Shown } else { Lifecycle::Hidden } });
            if on {
                w.refresh_size(true);
                w.want_redraw();
            } else {
                w.pause_link();
            }
        }
    }

    /// Reads dark mode, the accent colour, reduced motion and more
    /// contrast again. When something changed every window draws again.
    pub fn read_appearance(&self) {
        let _pool = Pool::new();
        let view = self.windows.borrow().first().map(|w| w.view);
        // SAFETY: main thread; live view or class methods.
        let read = unsafe {
            let traits = match view {
                Some(v) => msg![Id; v, "traitCollection"],
                None => msg![Id; class!("UITraitCollection"), "currentTraitCollection"],
            };
            let dark = !traits.is_null() && msg![NSInteger; traits, "userInterfaceStyle"] == STYLE_DARK;
            let accent = view.and_then(|v| color_argb(msg![Id; v, "tintColor"]));
            Appearance {
                dark,
                accent,
                reduced_motion: UIAccessibilityIsReduceMotionEnabled().get(),
                high_contrast: UIAccessibilityDarkerSystemColorsEnabled().get(),
                reduced_transparency: UIAccessibilityIsReduceTransparencyEnabled().get(),
                ..self.appearance.get()
            }
        };
        if read != self.appearance.replace(read) {
            trace!("ios: appearance {read:?}");
            for w in self.windows() {
                w.want_redraw();
            }
        }
    }

    /// The feedback generator for `haptic` (made once).
    fn generator(&self, haptic: Haptic) -> Option<Id> {
        if let Some((_, g)) = self.haptics.borrow().iter().find(|(h, _)| *h == haptic) {
            return Some(g.id());
        }
        // SAFETY: main thread; class methods and initializers of UIKit's
        // public feedback generators (iOS 10).
        let g = unsafe {
            let made = match haptic {
                Haptic::Selection => rf_objc::new(class!("UISelectionFeedbackGenerator")),
                Haptic::Success | Haptic::Warning | Haptic::Error => rf_objc::new(class!("UINotificationFeedbackGenerator")),
                _ => {
                    let style = match haptic {
                        Haptic::Light => IMPACT_LIGHT,
                        Haptic::Heavy => IMPACT_HEAVY,
                        Haptic::Soft => IMPACT_SOFT,
                        Haptic::Rigid => IMPACT_RIGID,
                        _ => IMPACT_MEDIUM,
                    };
                    msg![Id; msg![Id; class!("UIImpactFeedbackGenerator"), "alloc"], "initWithStyle:", style]
                }
            };
            Obj::owned(made)?
        };
        let id = g.id();
        self.haptics.borrow_mut().push((haptic, g));
        Some(id)
    }
}

/// Writes `text` to the unified system log, where the Console app, `log
/// stream` and `idevicesyslog` see it. An app's stderr goes nowhere on a
/// device unless it was started with a console (`build_ios.sh --log`).
pub fn system_log(text: &str) {
    let _pool = Pool::new();
    let format = nsstring("%@");
    let text = nsstring(text);
    // SAFETY: two live NSStrings; the format takes one object.
    unsafe { NSLog(format.id(), text.id()) };
}

/// An `UIColor` as 0xAARRGGBB (sRGB), `None` when it has no RGB value.
unsafe fn color_argb(color: Id) -> Option<u32> {
    if color.is_null() {
        return None;
    }
    let (mut r, mut g, mut b, mut a): (CGFloat, CGFloat, CGFloat, CGFloat) = (0.0, 0.0, 0.0, 0.0);
    // SAFETY: a live UIColor; the four pointers are to our own values.
    let ok = unsafe { msg![Bool; color, "getRed:green:blue:alpha:", &mut r as *mut CGFloat, &mut g as *mut CGFloat, &mut b as *mut CGFloat, &mut a as *mut CGFloat] };
    if !ok.get() {
        return None;
    }
    let c = |v: CGFloat| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    Some((c(a) << 24) | (c(r) << 16) | (c(g) << 8) | c(b))
}

/// The one window: the UIKit objects and what the callbacks need. The
/// view and the view controller hold a pointer to it (see `view::attach`).
pub(super) struct WindowState {
    pub id: WindowId,
    /// `UIWindow`, owned.
    pub window: Id,
    /// `RfViewController`, owned.
    pub controller: Id,
    /// `RfView`, owned: the controller's view.
    pub view: Id,
    /// Logical width, logical height, scale.
    size: Cell<(u32, u32, f32)>,
    /// Top, right, bottom, left in points.
    safe_area: Cell<[f32; 4]>,
    /// The part of the view that the on-screen keyboard covers: x, y,
    /// width, height in points. `None` while it is not shown.
    pub keyboard: Cell<Option<[f32; 4]>>,
    /// How the keyboard slid to `keyboard`: seconds and a cubic Bezier.
    pub keyboard_slide: Cell<(f32, [f32; 4])>,
    /// `Window::set_fullscreen`: the status bar and the home bar hide.
    pub fullscreen: Cell<bool>,
    redraw: Cell<bool>,
    last_redraw: Cell<Option<Instant>>,
    frame_interval: Cell<Duration>,
    clock: Cell<DisplayClock>,
    /// The `CADisplayLink` (owned), nil until the first frame request.
    link: Cell<Id>,
    link_running: Cell<bool>,
    last_callback: Cell<Option<(Instant, Duration)>>,
    screen_fps: Cell<u32>,
    pub shared: Rc<Shared>,
    // input (used by view.rs)
    pub ime_allowed: Cell<bool>,
    /// What the keyboard on the screen should be like (`set_text_input`);
    /// the view's text input traits read it.
    pub hints: RefCell<crate::TextInputHints>,
    /// The hardware keys that are down (their press gives the key; the
    /// text system must not give it a second time).
    pub keys_down: RefCell<Vec<crate::Key>>,
    pub mods: Cell<Modifiers>,
    // autofill (fields.rs)
    /// What the hidden text fields are, and the steps to the next form.
    pub autofill: RefCell<crate::autofill::Sync>,
    /// The hidden text fields: the slot and the `UITextField` (owned).
    pub fields: RefCell<Vec<(i32, Id)>>,
    /// The view the text fields are in (owned), nil until the first one.
    pub field_holder: Cell<Id>,
    /// The text fields are being changed by us: their callbacks wait.
    pub applying: Cell<bool>,
}

impl WindowState {
    /// Asks for a `RedrawRequested` (paced by `collect_redraws`).
    pub fn want_redraw(&self) {
        self.redraw.set(true);
        self.shared.wake_if_waiting();
    }

    /// Reads the view's size, scale and safe area. When one changed the
    /// app gets `Resized` and a redraw. `always`: tell it anyway.
    pub fn refresh_size(&self, always: bool) {
        // SAFETY: live view; main thread.
        let (size, safe) = unsafe {
            let bounds = msg_stret![NSRect; self.view, "bounds"];
            let traits = msg![Id; self.view, "traitCollection"];
            let mut scale = if traits.is_null() { 0.0 } else { msg![CGFloat; traits, "displayScale"] };
            if scale <= 0.0 {
                scale = msg![CGFloat; msg![Id; class!("UIScreen"), "mainScreen"], "scale"];
            }
            let scale = if scale > 0.0 { scale } else { 1.0 };
            let insets = msg_stret![UIEdgeInsets; self.view, "safeAreaInsets"];
            let size = ((bounds.size.width.round() as u32).max(1), (bounds.size.height.round() as u32).max(1), scale as f32);
            (size, [insets.top as f32, insets.right as f32, insets.bottom as f32, insets.left as f32])
        };
        self.refresh_frame_interval();
        // (both are stored: no `||` that stops early)
        let size_changed = size != self.size.replace(size);
        let safe_changed = safe != self.safe_area.replace(safe);
        let changed = size_changed || safe_changed;
        if !changed && !always {
            return;
        }
        trace!("ios: window {} is {}x{} at scale {}, safe area {safe:?}", self.id.0, size.0, size.1, size.2);
        // SAFETY: live view; main thread.
        unsafe {
            let layer = msg![Id; self.view, "layer"];
            without_animation(|| {
                msg![(); layer, "setContentsScale:", size.2 as CGFloat];
                msg![(); layer, "setContentsGravity:", kCAGravityTopLeft];
            });
        }
        let event = Event::Resized { window: self.id, width: size.0, height: size.1, scale: size.2 };
        {
            let mut events = self.shared.events.borrow_mut();
            match events.iter_mut().find(|e| matches!(e, Event::Resized { window, .. } if *window == self.id)) {
                Some(old) => *old = event,
                None => events.push(event),
            }
        }
        let mut clock = self.clock.get();
        clock.reset();
        self.clock.set(clock);
        self.want_redraw();
    }

    /// Redraws follow the screen's refresh rate (`RF_MAX_FPS` can lower it).
    fn refresh_frame_interval(&self) {
        // SAFETY: class method; main thread.
        let fps = unsafe { msg![NSInteger; msg![Id; class!("UIScreen"), "mainScreen"], "maximumFramesPerSecond"] }.clamp(0, 1000) as u32;
        let paced = match (fps, super::max_fps()) {
            (0, cap) => cap.unwrap_or(0),
            (fps, Some(cap)) => fps.min(cap),
            (fps, None) => fps,
        };
        self.frame_interval.set(if paced > 0 { Duration::from_secs_f64(1.0 / paced as f64) } else { DEFAULT_FRAME_INTERVAL });
        if self.screen_fps.replace(fps) != fps {
            self.apply_rate_range();
        }
    }

    fn apply_rate_range(&self) {
        let link = self.link.get();
        if link.is_null() {
            return;
        }
        let range = rate_range(self.screen_fps.get(), super::max_fps());
        // SAFETY: our live link; `setPreferredFrameRateRange:` (iOS 15) is
        // checked first.
        unsafe {
            if rf_objc::responds_to(link, rf_objc::sel!("setPreferredFrameRateRange:")) {
                msg![(); link, "setPreferredFrameRateRange:", range];
            }
        }
    }

    fn request_frame(&self) -> Option<FrameTime> {
        let mut clock = self.clock.get();
        let time = clock.request(Instant::now());
        self.clock.set(clock);
        if time.is_none() {
            self.run_link();
        }
        time
    }

    fn frame_shown(&self) {
        let mut clock = self.clock.get();
        clock.presented(Instant::now());
        self.clock.set(clock);
        self.run_link();
    }

    /// Lets the display link fire at the next display frame. Makes it at
    /// the first call. Not in the background: the app does not draw there.
    fn run_link(&self) {
        if !self.shared.foreground.get() {
            return;
        }
        // SAFETY: live view; main thread. The link retains its target (the
        // view) until `stop_link`.
        unsafe {
            if self.link.get().is_null() {
                let link = msg![Id; class!("CADisplayLink"), "displayLinkWithTarget:selector:", self.view, rf_objc::sel!("rfDisplayFrame:")];
                if link.is_null() {
                    return;
                }
                msg![(); link, "addToRunLoop:forMode:", msg![Id; class!("NSRunLoop"), "mainRunLoop"], NSRunLoopCommonModes];
                self.link.set(rf_objc::retain(link));
                self.link_running.set(false);
                self.apply_rate_range();
                trace!("ios: window {} display link made", self.id.0);
            }
            if !self.link_running.replace(true) {
                msg![(); self.link.get(), "setPaused:", Bool::new(false)];
            }
        }
    }

    pub fn pause_link(&self) {
        if self.link_running.replace(false) {
            // SAFETY: our live link; main thread.
            unsafe { msg![(); self.link.get(), "setPaused:", YES] };
        }
    }

    /// The display link fired: the display takes a new frame.
    pub fn display_frame(&self, link: Id) {
        let now = Instant::now();
        // SAFETY: UIKit gives the live link; main thread.
        let (shown, known, _, _) = unsafe { link_times(link, now) };
        let mut clock = self.clock.get();
        let interval = known.unwrap_or(clock.interval());
        if known.is_some() {
            clock.feedback(shown, Some(interval), None);
        }
        self.last_callback.set(Some((now, interval)));
        let frame = clock.display_frame(now);
        let holds = clock.holds(now);
        self.clock.set(clock);
        match frame {
            Some(time) => {
                // one frame event, the newest: never a burst
                self.shared.events.borrow_mut().retain(|e| !matches!(e, Event::Frame { window, .. } if *window == self.id));
                self.shared.push(Event::Frame { window: self.id, time });
            }
            None if holds => {}
            None => self.pause_link(),
        }
    }

    fn link_due(&self, now: Instant) -> Option<Instant> {
        if !self.link_running.get() || !self.clock.get().is_requested() {
            return None;
        }
        Some(link_due(self.last_callback.get()?, now))
    }

    fn stop_link(&self) {
        // SAFETY: the link is ours (or nil); main thread.
        unsafe {
            msg![(); self.link.get(), "invalidate"];
            rf_objc::release(self.link.replace(NIL));
        }
        self.link_running.set(false);
    }

    /// The keyboard came, moved or went: `frame` is its frame on the
    /// screen (`None`: hidden), `slide` how it slides there.
    pub fn set_keyboard(&self, rect: Option<[f32; 4]>, slide: (f32, [f32; 4])) {
        if self.keyboard.get() != rect {
            self.keyboard_slide.set(slide);
        }
        if self.keyboard.replace(rect) != rect {
            trace!("ios: the keyboard covers {rect:?}");
            self.refresh_size(true);
        }
    }
}

impl Drop for WindowState {
    fn drop(&mut self) {
        // SAFETY: we own one reference of each.
        unsafe {
            rf_objc::release(self.view);
            rf_objc::release(self.controller);
            rf_objc::release(self.window);
        }
    }
}

pub struct IosBackend {
    shared: Rc<Shared>,
}

impl IosBackend {
    pub fn connect() -> Result<Self, Error> {
        let shared = shared();
        if !shared.launched.get() || shared.scene.get().is_null() {
            return Err(Error(
                "iOS: UIKit is not running. Start the app with rf_platform::launch(|| ...) around its main code (rf_app::run does it)".into(),
            ));
        }
        shared.read_appearance();
        Ok(IosBackend { shared })
    }

    /// Runs the run loop once without waiting: handles what is due.
    fn pump(&self) {
        for _ in 0..64 {
            // SAFETY: main thread; the default mode.
            if unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.0, 1) } != RUN_HANDLED_SOURCE {
                break;
            }
        }
    }

    fn collect_redraws(&self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        if !self.shared.foreground.get() {
            return None;
        }
        for w in self.shared.windows.borrow().iter() {
            let mut clock = w.clock.get();
            if let Some(time) = clock.poll(now) {
                self.shared.events.borrow_mut().push(Event::Frame { window: w.id, time });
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
                self.shared.events.borrow_mut().push(Event::RedrawRequested { window: w.id });
            } else {
                let wait = due - now;
                next = Some(next.map_or(wait, |n| n.min(wait)));
            }
        }
        next
    }
}

impl BackendImpl for IosBackend {
    fn kind(&self) -> Backend {
        Backend::Ios
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        if desc.popup.is_some() {
            return Err(Error("the iOS backend has no popup windows".into()));
        }
        if !self.shared.windows.borrow().is_empty() {
            return Err(Error("the iOS backend has one window: the scene's".into()));
        }
        let _pool = Pool::new();
        let scene = self.shared.scene.get();
        // SAFETY: main thread; the scene is live (retained); every message
        // goes to an object made here.
        let st = unsafe {
            let window = msg![Id; msg![Id; class!("UIWindow"), "alloc"], "initWithWindowScene:", scene];
            if window.is_null() {
                return Err(Error("UIWindow could not be made".into()));
            }
            let controller = rf_objc::new(view::controller_class());
            let bounds = msg_stret![NSRect; window, "bounds"];
            let view = msg![Id; msg![Id; view::view_class(), "alloc"], "initWithFrame:", bounds];
            msg![(); view, "setMultipleTouchEnabled:", YES];
            msg![(); view, "setOpaque:", if desc.transparent { Bool::new(false) } else { YES }];
            let st = Rc::new(WindowState {
                id,
                window,
                controller,
                view,
                size: Cell::new((0, 0, 0.0)),
                safe_area: Cell::new([0.0; 4]),
                keyboard: Cell::new(None),
                keyboard_slide: Cell::new((0.0, [0.0; 4])),
                fullscreen: Cell::new(false),
                redraw: Cell::new(false),
                last_redraw: Cell::new(None),
                frame_interval: Cell::new(DEFAULT_FRAME_INTERVAL),
                clock: Cell::new(DisplayClock::new(DEFAULT_FRAME_INTERVAL, FrameSource::Display)),
                link: Cell::new(NIL),
                link_running: Cell::new(false),
                last_callback: Cell::new(None),
                screen_fps: Cell::new(0),
                shared: self.shared.clone(),
                ime_allowed: Cell::new(false),
                hints: RefCell::default(),
                keys_down: RefCell::default(),
                mods: Cell::default(),
                autofill: RefCell::default(),
                fields: RefCell::default(),
                field_holder: Cell::new(NIL),
                applying: Cell::new(false),
            });
            view::attach(&st);
            self.shared.windows.borrow_mut().push(st.clone());
            msg![(); controller, "setView:", view];
            msg![(); window, "setRootViewController:", controller];
            msg![(); window, "makeKeyAndVisible"];
            // the controller takes the hardware keys while no text field has focus
            msg![Bool; controller, "becomeFirstResponder"];
            msg![(); scene, "setTitle:", nsstring(&desc.title).id()];
            view::observe(&st);
            st
        };
        self.shared.read_appearance();
        st.refresh_size(true);
        Ok(Box::new(IosWindow { st }))
    }

    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        let _pool = Pool::new();
        let deadline = timeout.map(|t| Instant::now() + t);
        let wake = &self.shared.wake;
        loop {
            self.pump();
            let now = Instant::now();
            let next_redraw = self.collect_redraws(now);
            let woken = wake.woken.swap(false, Ordering::SeqCst);
            if woken || !self.shared.events.borrow().is_empty() || deadline.is_some_and(|d| d <= now) {
                break;
            }
            let link_due = self.shared.windows.borrow().iter().filter_map(|w| w.link_due(now)).min();
            let until = [deadline, next_redraw.map(|d| now + d), link_due].into_iter().flatten().min();
            // a year stands for "until something happens"
            let secs = until.map_or(3.15e7, |t| t.saturating_duration_since(now).as_secs_f64());
            self.shared.waiting.set(true);
            // SAFETY: main thread; the default mode. It returns after one
            // source was handled (touches, keys, the display link, the
            // waker), at the time, or when a callback stops it.
            let result = unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, secs, 1) };
            self.shared.waiting.set(false);
            if result == RUN_FINISHED {
                // no source in the mode (cannot happen on the main thread
                // of a UIKit app): do not spin
                std::thread::sleep(Duration::from_millis(1));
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

    /// Core Motion's device attitude (motion.rs).
    fn set_device_tilt(&mut self, on: bool) -> bool {
        motion::set(on)
    }

    fn device_tilt(&self) -> Option<[f32; 2]> {
        motion::tilt()
    }

    fn device_tilt_running(&self) -> bool {
        motion::running()
    }

    fn haptic(&self, haptic: Haptic) -> bool {
        let _pool = Pool::new();
        let Some(g) = self.shared.generator(haptic) else { return false };
        // SAFETY: a live generator of the kind the selector belongs to.
        unsafe {
            match haptic {
                Haptic::Selection => msg![(); g, "selectionChanged"],
                Haptic::Success => msg![(); g, "notificationOccurred:", NOTIFY_SUCCESS],
                Haptic::Warning => msg![(); g, "notificationOccurred:", NOTIFY_WARNING],
                Haptic::Error => msg![(); g, "notificationOccurred:", NOTIFY_ERROR],
                _ => msg![(); g, "impactOccurred"],
            }
            // the next one comes sooner
            msg![(); g, "prepare"];
        }
        true
    }

    fn has_haptics(&self) -> bool {
        true
    }

    /// Makes the generator of `haptic` (it is kept) and wakes the taptic
    /// engine for its next tap.
    fn prepare_haptic(&self, haptic: Haptic) -> bool {
        let _pool = Pool::new();
        let Some(g) = self.shared.generator(haptic) else { return false };
        // SAFETY: a live feedback generator; `prepare` takes no argument.
        unsafe { msg![(); g, "prepare"] };
        true
    }
}

struct IosWindow {
    st: Rc<WindowState>,
}

impl WindowImpl for IosWindow {
    fn id(&self) -> WindowId {
        self.st.id
    }

    fn size(&self) -> (u32, u32, f32) {
        self.st.size.get()
    }

    fn safe_area(&self) -> [f32; 4] {
        self.st.safe_area.get()
    }

    fn keyboard_rect(&self) -> Option<[f32; 4]> {
        self.st.keyboard.get()
    }

    fn keyboard_slide(&self) -> (f32, [f32; 4]) {
        self.st.keyboard_slide.get()
    }

    /// Phone and tablet screens are OLED or have no LCD text.
    fn subpixel(&self) -> Subpixel {
        Subpixel::None
    }

    fn set_title(&mut self, title: &str) {
        // SAFETY: the live scene; main thread. (Shown in the app switcher
        // of an iPad.)
        unsafe { msg![(); self.st.shared.scene.get(), "setTitle:", nsstring(title).id()] }
    }

    fn transparent(&self) -> bool {
        false
    }

    /// Full screen hides the status bar and the home bar.
    fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.st.fullscreen.replace(fullscreen) != fullscreen {
            // SAFETY: the live controller; main thread.
            unsafe {
                msg![(); self.st.controller, "setNeedsStatusBarAppearanceUpdate"];
                msg![(); self.st.controller, "setNeedsUpdateOfHomeIndicatorAutoHidden"];
                msg![(); self.st.controller, "setNeedsUpdateOfScreenEdgesDeferringSystemGestures"];
            }
        }
    }

    fn is_fullscreen(&self) -> bool {
        self.st.fullscreen.get()
    }

    fn is_maximized(&self) -> bool {
        true
    }

    fn is_visible(&self) -> bool {
        self.st.shared.foreground.get()
    }

    /// The window can draw while the scene is in the foreground.
    fn ready(&self) -> bool {
        self.st.shared.foreground.get()
    }

    fn set_cursor(&mut self, _cursor: CursorIcon) {}

    fn set_pointer_lock(&mut self, _lock: bool) -> bool {
        false
    }

    fn pointer_locked(&self) -> bool {
        false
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
        let tight = tight_rows(pixels, width, height, stride);
        // SAFETY: `tight` holds width * height pixels; live layer; main
        // thread. The layer retains the image.
        unsafe {
            let image = cg_image(&tight, width, height, BITMAP_BGRX);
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
        RawHandle::UiKit { ui_view: self.st.view }
    }

    fn set_selection(&mut self, selection: Selection, data: MimeData) {
        if selection != Selection::Clipboard {
            return;
        }
        let _pool = Pool::new();
        // SAFETY: main thread; the general pasteboard; each item a live
        // NSString or NSData.
        unsafe {
            let item = msg![Id; class!("NSMutableDictionary"), "dictionary"];
            for d in &data.items {
                let key = nsstring(uti_for(&d.mime));
                let value = match d.text() {
                    Some(text) if crate::same_mime(&d.mime, crate::mime::TEXT) => msg![Id; nsstring(&text).id(), "copy"],
                    _ => rf_objc::retain(msg![Id; class!("NSData"), "dataWithBytes:length:", d.bytes.as_ptr() as *const c_void, d.bytes.len()]),
                };
                msg![(); item, "setObject:forKey:", value, key.id()];
                rf_objc::release(value);
            }
            let items = rf_objc::ns_array(&[item]);
            msg![(); msg![Id; class!("UIPasteboard"), "generalPasteboard"], "setItems:", items];
        }
    }

    fn request_selection(&mut self, selection: Selection, want: Want) {
        let _pool = Pool::new();
        let event = match selection {
            // SAFETY: main thread.
            Selection::Clipboard => unsafe { pasteboard_answer(self.st.id, selection, &want) },
            Selection::Primary => Answer::for_want(self.st.id, selection, &want).event(None),
        };
        self.st.shared.push(event);
    }

    fn accept_drop(&mut self, _mime: Option<&str>, _action: DragAction) {}

    /// Not done yet: the drag ends at once, so the app's state is right.
    fn start_drag(&mut self, _data: MimeData, _actions: &[DragAction], _icon: Option<&DragIcon>) {
        self.st.shared.push(Event::DragEnded { window: self.st.id, action: None });
    }

    /// On: the view becomes the first responder and the keyboard shows
    /// (the hidden text field of the edited field instead, when autofill
    /// has one: fields.rs). Off: the controller takes the keys back and the
    /// keyboard hides.
    fn set_ime_allowed(&mut self, allowed: bool) {
        if self.st.ime_allowed.replace(allowed) == allowed {
            return;
        }
        fields::first_responder(&self.st);
    }

    /// The app kept the marked text: the hidden text field that has the
    /// keyboard unmarks it (the view itself has no marked text: it is
    /// `UIKeyInput`, whose text is always committed).
    fn reset_ime(&mut self) {
        fields::unmark(&self.st);
    }

    fn takes_autofill(&self) -> bool {
        true
    }

    /// One hidden `UITextField` per field of the form that iOS can fill
    /// in: see fields.rs.
    fn set_autofill(&mut self, state: &rf_util::autofill::FormState) {
        let ops = self.st.autofill.borrow_mut().update(state, fields::usable);
        fields::apply(&self.st, &ops);
    }

    fn set_ime_cursor_area(&mut self, _x: f32, _y: f32, _width: f32, _height: f32) {}

    /// The view's text input traits read the hints; a keyboard that is up
    /// takes them at once.
    fn set_text_input(&mut self, hints: &crate::TextInputHints) {
        *self.st.hints.borrow_mut() = hints.clone();
        if self.st.ime_allowed.get() {
            // SAFETY: the live view; main thread.
            unsafe { msg![(); self.st.view, "reloadInputViews"] };
        }
    }
}

impl Drop for IosWindow {
    fn drop(&mut self) {
        let _pool = Pool::new();
        let st = &self.st;
        st.shared.windows.borrow_mut().retain(|w| !Rc::ptr_eq(w, st));
        // SAFETY: live objects; main thread. After `detach` no callback
        // reaches the state any more.
        unsafe {
            st.stop_link();
            fields::remove_all(st);
            view::detach(st);
            msg![(); st.window, "setHidden:", YES];
        }
    }
}

/// The answer to a clipboard request from `UIPasteboard`.
unsafe fn pasteboard_answer(window: WindowId, selection: Selection, want: &Want) -> Event {
    // SAFETY: main thread; the general pasteboard and the arrays it gives.
    unsafe {
        let board = msg![Id; class!("UIPasteboard"), "generalPasteboard"];
        let mut offers: Vec<String> = Vec::new();
        for t in rf_objc::array_items(msg![Id; board, "pasteboardTypes"]) {
            if let Some(m) = mime_for(&string_from(t))
                && !offers.iter().any(|o| o == m)
            {
                offers.push(m.to_string());
            }
        }
        let Some(pick) = clipboard::pick(&offers, |o| o.as_str(), want) else {
            return Answer::for_want(window, selection, want).event(None);
        };
        let mime = pick.offer.clone();
        let bytes = if crate::same_mime(&mime, crate::mime::TEXT) {
            let s = msg![Id; board, "string"];
            (!s.is_null()).then(|| string_from(s).into_bytes())
        } else {
            let data = msg![Id; board, "dataForPasteboardType:", nsstring(uti_for(&mime)).id()];
            (!data.is_null()).then(|| {
                let len = msg![NSUInteger; data, "length"];
                let p = msg![*const u8; data, "bytes"];
                if p.is_null() { Vec::new() } else { std::slice::from_raw_parts(p, len).to_vec() }
            })
        };
        Answer::for_pick(window, selection, want, &pick).event(bytes)
    }
}
