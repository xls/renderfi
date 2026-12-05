//! The web backend: the window is a `<canvas>` of a page, and the program
//! is WebAssembly (`wasm32-unknown-unknown`).
//!
//! No crates: the page's side is the hand-written loader `web/renderfi.js`
//! of this repository. The two sides talk through plain C functions:
//!
//! - **Imports** (`env.rf_web_*`, [`js`]): what Rust asks of the page (set
//!   the cursor, ask for an animation frame, write the clipboard, ...).
//! - **Exports** (`rf_web_*`, [`exports`]): what the page tells Rust. Every
//!   DOM event becomes one call, which queues an [`Event`].
//!
//! # No blocking
//!
//! A browser never lets a program wait: `wait_events` gives the queued
//! events and returns at once. So an app cannot own a loop. It gives a
//! *driver* ([`crate::web::set_driver`]; `rf_app::run` does it): a
//! function that runs one turn of the app's loop. The backend calls it
//! after every event of the page, on every animation frame that was asked
//! for, and when a waker or a timer fires.
//!
//! # What maps to what
//!
//! | renderfi | the page |
//! |---|---|
//! | the window | the canvas the loader was given; one window per page |
//! | size and scale | a `ResizeObserver` on the canvas and `devicePixelRatio` |
//! | safe area | the page's `env(safe-area-inset-*)`, read from a hidden element |
//! | pointer | pointer events with capture, `contextmenu` turned off; a pen and a finger (`pointerType`, `pointerId`) become `Event::Pointer` |
//! | wheel | `wheel` with `deltaMode` (lines and pages become pixels) |
//! | keys | `keydown`/`keyup` (`key` and `code`, see `keycode::web_key`) |
//! | text and IME | a hidden `<textarea>` that has the keyboard focus: `input` and `composition*` events |
//! | autofill (`Window::set_autofill`) | a hidden `<form>` with one `<input>` per field of the form; the focused one has the keyboard focus (see below) |
//! | cursor | the CSS `cursor` of the canvas |
//! | clipboard | `navigator.clipboard`, and the `paste` event for Ctrl+V |
//! | drops | files become `blob:` URLs in a `text/uri-list` |
//! | device tilt | `deviceorientation` events while the app wants them (iOS Safari: `DeviceOrientationEvent.requestPermission` at the next tap) |
//! | appearance | the media queries `prefers-color-scheme`, `prefers-reduced-motion`, `prefers-contrast`, `pointer`, `hover`, `any-pointer`, `any-hover` |
//! | frame clock | `requestAnimationFrame` |
//! | waker | a task of the page that runs the driver |
//! | lifecycle | `visibilitychange` (shown, hidden), `freeze`, `resume`, `pageshow` from the back-forward cache (resume), `beforeunload` and `pagehide` (quit requested), `online`, `offline` |
//! | prevent quit | `beforeunload` calls `preventDefault`: the browser asks the user |
//! | saved state | `localStorage` ([`storage_get`], [`storage_set`]) |
//! | text no font of the app has | an `OffscreenCanvas` measures and draws it with the browser's fonts ([`measure_text`], [`draw_text`]) |
//!
//! Popups and more windows are not supported: `create_window` fails for them.
//!
//! # Autofill
//!
//! A browser fills in a login, and offers to save one, only for real
//! `<input>` elements of a real `<form>`. So while a field with an
//! `autocomplete` field name (or a password field) is edited, the page has
//! a hidden `<form>` with one `<input>` for each such field of the form,
//! as iOS has its hidden text fields (`crate::autofill`, which says what to
//! do; `crate::autofill::web_steps` is what the page gets):
//!
//! - The inputs lie over the fields that renderfi draws, with the field's
//!   box, type, `autocomplete`, `inputmode` and text. They are almost
//!   transparent (opacity 0.01, clear text and caret) but not
//!   `display: none` or `visibility: hidden`, so the browser counts them
//!   as shown and puts its list of saved logins under the field. They take
//!   no pointer events: clicks stay on the canvas.
//! - The input of the edited field has the keyboard focus instead of the
//!   hidden text area. It does the editing itself; its text and caret go
//!   to the app as `Event::Autofill` (`rf_web_field`), and so does what
//!   the browser fills into any input of the form. Keys that edit stay
//!   with the input; Tab, Enter, Escape and the other shortcuts reach the
//!   app as `Event::Key` (`crate::autofill::web_key_is_the_apps`).
//! - When a form that was sent ends, the page submits the `<form>`
//!   (`requestSubmit`; the `submit` event is stopped, so the page stays)
//!   and then removes it: Chrome and Safari offer to save the password
//!   then. A form that ends without being sent is emptied first.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use rf_util::time::Instant;

use super::clipboard::{Want, answer_from};
use super::frame_clock::{DEFAULT_FRAME_INTERVAL, DisplayClock};
use super::ime::Preedit;
use super::{BackendImpl, WHEEL_NOTCH_PX, WakeImpl, WindowImpl};
use crate::keycode::{web_key, web_key_stays};
use crate::{
    Appearance, Backend, CursorIcon, DragAction, DragIcon, Error, Event, FrameSource, FrameTime, MimeData, Modifiers, MouseButton, PointerAccuracy, PointerDevices, PointerKind, PointerPhase, RawHandle,
    Selection, WheelSource, WindowDesc, WindowId, mime,
};

/// What Rust asks of the page. `web/renderfi.js` has each of these.
mod js {
    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// `console.log` (0), `console.warn` (1) or `console.error` (2).
        pub fn rf_web_log(level: u32, text: *const u8, len: usize);
        /// Call `rf_web_frame` on the next animation frame.
        pub fn rf_web_request_frame();
        /// Call `rf_web_wake_up` soon, from a task of the page.
        pub fn rf_web_wake();
        /// Call `rf_web_wake_up` after this many milliseconds. A new call
        /// replaces the last one; a negative time stops the timer.
        pub fn rf_web_timer(ms: f64);
        pub fn rf_web_set_title(text: *const u8, len: usize);
        /// `navigator.vibrate(ms)`: 1 when the browser has it.
        pub fn rf_web_vibrate(ms: u32, delay_ms: u32) -> u32;
        /// The CSS `cursor` of the canvas.
        pub fn rf_web_set_cursor(name: *const u8, len: usize);
        pub fn rf_web_clipboard_write(text: *const u8, len: usize);
        /// Read the clipboard's text; the answer is `rf_web_clipboard_text`.
        pub fn rf_web_clipboard_read();
        /// Text input on or off, and where the caret is (CSS pixels in the canvas).
        pub fn rf_web_ime(allowed: u32, x: f32, y: f32, width: f32, height: f32);
        /// End the composition of the hidden field (the app kept its text).
        pub fn rf_web_ime_reset();
        /// Ask for or end the pointer lock; `rf_web_pointer_lock_changed` follows.
        pub fn rf_web_pointer_lock(lock: u32);
        pub fn rf_web_fullscreen(on: u32);
        /// Give the canvas the keyboard focus.
        pub fn rf_web_focus_canvas();
        /// `beforeunload` asks the user before the page goes (1) or not (0).
        pub fn rf_web_prevent_quit(on: u32);
        /// `navigator.onLine`: 1 or 0.
        pub fn rf_web_online() -> u32;
        /// Listen to `deviceorientation` (1) or stop (0); the page calls
        /// `rf_web_device_tilt` with each event, at most 30 a second.
        /// Returns 1 when the browser has `DeviceOrientationEvent`.
        pub fn rf_web_device_orientation(on: u32) -> u32;
        /// `localStorage.getItem`: 0 when there is no value, else 1 and
        /// the text (from `rf_web_alloc`) as pointer and length in `out`.
        pub fn rf_web_storage_get(key: *const u8, key_len: usize, out: *mut u32) -> u32;
        /// `localStorage.setItem`: 0 when the storage is full or missing.
        pub fn rf_web_storage_set(key: *const u8, key_len: usize, value: *const u8, value_len: usize) -> u32;
        /// 1 when the page can draw text for the program (it has an
        /// `OffscreenCanvas` with a 2D context), else 0.
        pub fn rf_web_text_ok() -> u32;
        /// The advance of `text` at 100 px in the browser's fonts, in
        /// `out`. `flags`: see [`super::TextFlags`]. 0: not measured.
        pub fn rf_web_text_measure(text: *const u8, len: usize, flags: u32, out: *mut f32) -> u32;
        /// Draw `text` at `size` px in `color` (0xRRGGBB). `out`: the
        /// pixels (straight RGBA, from `rf_web_alloc`), their width and
        /// height, and the x and y of the top-left pixel from the pen
        /// position on the baseline. 0: nothing drawn.
        pub fn rf_web_text_draw(text: *const u8, len: usize, flags: u32, size: f32, color: u32, out: *mut i32) -> u32;
        /// The steps for the hidden `<form>` of autofill, as JSON
        /// (`crate::autofill::web_steps`).
        pub fn rf_web_form(steps: *const u8, len: usize);
    }
}

/// How the page draws a text of [`measure_text`] and [`draw_text`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextFlags {
    /// The CSS `font-weight`.
    pub weight: u16,
    pub italic: bool,
    pub monospace: bool,
    /// Colour emoji: the emoji fonts come first.
    pub emoji: bool,
}

impl TextFlags {
    fn bits(self) -> u32 {
        self.weight.min(1000) as u32 | (self.italic as u32) << 10 | (self.monospace as u32) << 11 | (self.emoji as u32) << 12
    }
}

/// True when the page can measure and draw text ([`measure_text`],
/// [`draw_text`]): browsers with `OffscreenCanvas`. Asked once.
pub fn can_draw_text() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| unsafe { js::rf_web_text_ok() } != 0)
}

/// The advance of `text` at 100 px in the browser's own fonts.
pub fn measure_text(text: &str, flags: TextFlags) -> Option<f32> {
    let mut out = 0f32;
    let ok = unsafe { js::rf_web_text_measure(text.as_ptr(), text.len(), flags.bits(), &mut out) } != 0;
    (ok && out.is_finite() && out > 0.0).then_some(out)
}

/// Pixels of a text the browser drew: straight RGBA bytes, `width` by
/// `height`, the top-left pixel at `offset` from the pen position on the
/// baseline (y down).
pub struct TextPixels {
    pub width: u32,
    pub height: u32,
    pub offset: [i32; 2],
    pub rgba: Vec<u8>,
}

/// Draw `text` at `size` pixels in `color` (0xRRGGBB) with the browser's
/// own fonts.
pub fn draw_text(text: &str, flags: TextFlags, size: f32, color: u32) -> Option<TextPixels> {
    let mut out = [0i32; 5];
    if unsafe { js::rf_web_text_draw(text.as_ptr(), text.len(), flags.bits(), size, color & 0xFF_FFFF, out.as_mut_ptr()) } == 0 {
        return None;
    }
    let [ptr, width, height, x, y] = out;
    let len = width.max(0) as usize * height.max(0) as usize * 4;
    if ptr == 0 || len == 0 {
        return None;
    }
    // SAFETY: the page put the pixels in memory of `rf_web_alloc(len)`.
    let rgba = unsafe { Vec::from_raw_parts(ptr as usize as *mut u8, len, len) };
    Some(TextPixels { width: width as u32, height: height as u32, offset: [x, y], rgba })
}

/// The value of `key` in the page's `localStorage`.
pub fn storage_get(key: &str) -> Option<String> {
    let mut out = [0u32; 2];
    if unsafe { js::rf_web_storage_get(key.as_ptr(), key.len(), out.as_mut_ptr()) } == 0 {
        return None;
    }
    // SAFETY: the page gave the text from `rf_web_alloc`, with its length.
    Some(unsafe { take_text(out[0] as usize as *mut u8, out[1] as usize) })
}

/// Store `value` under `key` in the page's `localStorage`. False when the
/// storage is full or the page has none.
pub fn storage_set(key: &str, value: &str) -> bool {
    unsafe { js::rf_web_storage_set(key.as_ptr(), key.len(), value.as_ptr(), value.len()) != 0 }
}

fn js_str(f: unsafe extern "C" fn(*const u8, usize), text: &str) {
    unsafe { f(text.as_ptr(), text.len()) }
}

/// Write a line to the browser's console: `level` 0 is a note, 1 a
/// warning, 2 an error. (`println!` and `eprintln!` go nowhere on the web.)
pub fn log(level: u32, text: &str) {
    unsafe { js::rf_web_log(level, text.as_ptr(), text.len()) }
}

/// The driver: one turn of the app's loop. See the module docs.
pub fn set_driver(driver: Option<Box<dyn FnMut()>>) {
    DRIVER.with(|d| *d.borrow_mut() = driver);
    if DRIVER.with(|d| d.borrow().is_some()) {
        unsafe { js::rf_web_wake() };
    }
}

/// Run the driver after `after`, when nothing happens before (the timeout
/// of a native loop's `wait_events`). `None`: no timer.
pub fn set_timeout(after: Option<Duration>) {
    unsafe { js::rf_web_timer(after.map_or(-1.0, |d| d.as_secs_f64() * 1000.0)) }
}

struct State {
    events: VecDeque<Event>,
    /// The one window, once it was made.
    window: Option<WindowId>,
    /// CSS pixels.
    width: u32,
    height: u32,
    scale: f32,
    /// The page's `env(safe-area-inset-top, -right, -bottom, -left)`.
    safe_area: [f32; 4],
    /// The box the keyboard on the screen covers (`rf_web_keyboard`).
    keyboard: Option<[f32; 4]>,
    appearance: Appearance,
    clock: DisplayClock,
    /// The page was asked for an animation frame.
    frame_asked: bool,
    frames: u64,
    redraw_queued: bool,
    focused: bool,
    pointer_locked: bool,
    fullscreen: bool,
    preedit: Preedit,
    /// The app kept the composition (`Window::reset_ime`): the end of the
    /// field's composition that may still come is not typed again.
    drop_composition_end: bool,
    /// What this page put on the clipboard (all formats), and the primary
    /// selection, which only lives inside the page.
    clipboard: MimeData,
    primary: MimeData,
    /// Requests that wait for the clipboard's text.
    reads: VecDeque<Want>,
    /// The formats of the drag that is over the canvas.
    drag: Option<(String, DragAction)>,
    /// The hidden inputs of autofill (see the module docs).
    autofill: crate::autofill::Sync,
    /// `deviceorientation` events are on (`Platform::want_device_tilt`).
    tilt_on: bool,
    /// The start pose and the last tilt.
    tilt: crate::tilt::TiltSource,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        events: VecDeque::new(),
        window: None,
        width: 300,
        height: 150,
        scale: 1.0,
        safe_area: [0.0; 4],
        keyboard: None,
        appearance: Appearance::default(),
        clock: DisplayClock::new(DEFAULT_FRAME_INTERVAL, FrameSource::Display),
        frame_asked: false,
        frames: 0,
        redraw_queued: false,
        focused: false,
        pointer_locked: false,
        fullscreen: false,
        preedit: Preedit::default(),
        drop_composition_end: false,
        clipboard: MimeData::new(),
        primary: MimeData::new(),
        reads: VecDeque::new(),
        drag: None,
        autofill: crate::autofill::Sync::default(),
        tilt_on: false,
        tilt: crate::tilt::TiltSource::default(),
    });
    static DRIVER: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    /// The driver runs (0), or runs and must run again (1).
    static RUNNING: RefCell<Option<bool>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Queue the events `f` makes for the window, then run the driver.
fn deliver(f: impl FnOnce(&mut State, WindowId, &mut Vec<Event>)) {
    with(|s| {
        if let Some(window) = s.window {
            let mut out = Vec::new();
            f(s, window, &mut out);
            s.events.extend(out);
        }
    });
    drive();
}

/// Run one turn of the app's loop. A call from inside a turn (the page
/// can send an event while Rust calls it, for example a focus change)
/// makes the turn run once more when it ends.
fn drive() {
    let busy = RUNNING.with(|r| {
        let mut r = r.borrow_mut();
        match *r {
            Some(_) => {
                *r = Some(true);
                true
            }
            None => {
                *r = Some(false);
                false
            }
        }
    });
    if busy {
        return;
    }
    loop {
        // the driver is taken out while it runs, so it can replace itself
        let driver = DRIVER.with(|d| d.borrow_mut().take());
        if let Some(mut driver) = driver {
            driver();
            DRIVER.with(|d| {
                let mut d = d.borrow_mut();
                if d.is_none() {
                    *d = Some(driver);
                }
            });
        }
        let again = RUNNING.with(|r| r.borrow_mut().replace(false)) == Some(true);
        if !again {
            break;
        }
    }
    RUNNING.with(|r| *r.borrow_mut() = None);
}

/// The bit of `rf_web_key`'s modifiers that says the key was typed into a
/// hidden input of autofill.
const KEY_IN_FORM: u32 = 16;

fn mods(bits: u32) -> Modifiers {
    Modifiers { shift: bits & 1 != 0, ctrl: bits & 2 != 0, alt: bits & 4 != 0, logo: bits & 8 != 0 }
}

/// The DOM's `MouseEvent.button`.
fn button(b: u32) -> MouseButton {
    match b {
        0 => MouseButton::Left,
        1 => MouseButton::Middle,
        2 => MouseButton::Right,
        // back and forward, numbered as on X11
        n => MouseButton::Other(n as u16 + 5),
    }
}

/// The pointing devices from the page's media queries (`rf_web_appearance`).
fn pointer_devices(bits: u32) -> PointerDevices {
    if bits & 1 == 0 {
        return PointerDevices::MOUSE;
    }
    let on = |bit: u32| bits & bit != 0;
    let pointer = if on(2) {
        PointerAccuracy::Coarse
    } else if on(4) {
        PointerAccuracy::Fine
    } else {
        PointerAccuracy::None
    };
    PointerDevices { pointer, hover: on(8), any_coarse: on(16), any_fine: on(32), any_hover: on(64) }
}

/// A wheel step in logical pixels, from the DOM's `deltaMode` (0: pixels,
/// 1: lines, 2: pages).
fn wheel_px(delta: f32, mode: u32, page: f32) -> f32 {
    match mode {
        1 => delta * WHEEL_NOTCH_PX / 3.0, // browsers send 3 lines per notch
        2 => delta * page,
        _ => delta,
    }
}

fn cursor_css(cursor: CursorIcon) -> &'static str {
    match cursor {
        CursorIcon::Default => "default",
        CursorIcon::Pointer => "pointer",
        CursorIcon::Text => "text",
        CursorIcon::Move => "move",
        CursorIcon::ResizeHorizontal => "ew-resize",
        CursorIcon::ResizeVertical => "ns-resize",
        CursorIcon::ResizeNwse => "nwse-resize",
        CursorIcon::ResizeNesw => "nesw-resize",
        CursorIcon::Grab => "grab",
        CursorIcon::Grabbing => "grabbing",
        CursorIcon::NotAllowed => "not-allowed",
        CursorIcon::Crosshair => "crosshair",
    }
}

/// Text the page gave: `len` bytes at `ptr`, from `rf_web_alloc`. The
/// memory is freed here.
unsafe fn take_text(ptr: *mut u8, len: usize) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // (`rf_web_alloc` gives one byte at least)
    let bytes = unsafe { Vec::from_raw_parts(ptr, len, len.max(1)) };
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What the page tells Rust. `web/renderfi.js` calls these.
pub mod exports {
    use super::*;

    /// Memory for text and bytes the page passes in. The function that
    /// gets them frees them.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_alloc(len: usize) -> *mut u8 {
        let mut v = Vec::<u8>::with_capacity(len.max(1));
        let p = v.as_mut_ptr();
        std::mem::forget(v);
        p
    }

    /// Free memory of `rf_web_alloc` that no other function took.
    ///
    /// # Safety
    /// `ptr` and `len` are from one `rf_web_alloc` call.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_web_free(ptr: *mut u8, len: usize) {
        if !ptr.is_null() {
            drop(unsafe { Vec::from_raw_parts(ptr, 0, len.max(1)) });
        }
    }

    /// The canvas has this size (CSS pixels) and `devicePixelRatio`. The
    /// page calls it before `main` and on every change.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_resize(width: f32, height: f32, scale: f32) {
        let (width, height) = ((width.round() as u32).max(1), (height.round() as u32).max(1));
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let changed = with(|s| {
            if (s.width, s.height, s.scale) == (width, height, scale) {
                return false;
            }
            (s.width, s.height, s.scale) = (width, height, scale);
            // a new size shows at once
            s.clock.reset();
            if let Some(window) = s.window {
                s.events.push_back(Event::Resized { window, width, height, scale });
            }
            s.window.is_some()
        });
        if changed {
            drive();
        }
    }

    /// The page's safe area insets in CSS pixels (its own
    /// `env(safe-area-inset-*)`). The page calls it before `main` and when
    /// they change.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_safe_area(top: f32, right: f32, bottom: f32, left: f32) {
        let area = [top, right, bottom, left].map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
        let changed = with(|s| {
            if s.safe_area == area {
                return false;
            }
            s.safe_area = area;
            if let Some(window) = s.window {
                s.events.push_back(Event::Resized { window, width: s.width, height: s.height, scale: s.scale });
            }
            s.window.is_some()
        });
        if changed {
            drive();
        }
    }

    /// A `deviceorientation` event: `alpha`, `beta` and `gamma` in degrees,
    /// and `angle`, the screen's `screen.orientation.angle`. The page
    /// sends at most 30 a second, only while the app wants them.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_device_tilt(alpha: f64, beta: f64, gamma: f64, angle: f64) {
        if ![alpha, beta, gamma, angle].iter().all(|v| v.is_finite()) {
            return;
        }
        let changed = with(|s| s.tilt_on && s.tilt.reading(crate::tilt::quat_from_web(alpha, beta, gamma), angle));
        if changed {
            drive();
        }
    }

    /// The box the keyboard on the screen covers, in CSS pixels of the
    /// page (a height of 0: none). The page calls it when the keyboard
    /// comes, goes or changes (the VirtualKeyboard API, or the visual
    /// viewport).
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_keyboard(x: f32, y: f32, width: f32, height: f32) {
        let r = [x, y, width, height];
        let keyboard = (r.iter().all(|v| v.is_finite()) && height > 0.0).then_some(r);
        let changed = with(|s| {
            if s.keyboard == keyboard {
                return false;
            }
            s.keyboard = keyboard;
            if let Some(window) = s.window {
                s.events.push_back(Event::Resized { window, width: s.width, height: s.height, scale: s.scale });
            }
            s.window.is_some()
        });
        if changed {
            drive();
        }
    }

    /// The media queries: dark mode, less motion, more contrast, and the
    /// pointing devices as bits of `pointer`: 1 the page tells them (else
    /// a mouse), 2 `(pointer: coarse)`, 4 `(pointer: fine)`, 8
    /// `(hover: hover)`, 16 `(any-pointer: coarse)`, 32
    /// `(any-pointer: fine)`, 64 `(any-hover: hover)`; and less
    /// transparency (`transparency`, `prefers-reduced-transparency`).
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_appearance(dark: u32, reduced_motion: u32, high_contrast: u32, pointer: u32, transparency: u32) {
        let appearance =
            Appearance { dark: dark != 0, reduced_motion: reduced_motion != 0, high_contrast: high_contrast != 0, reduced_transparency: transparency != 0, pointer: pointer_devices(pointer), ..Appearance::default() };
        let changed = with(|s| {
            let changed = s.appearance != appearance;
            s.appearance = appearance;
            if changed && let Some(window) = s.window {
                s.events.push_back(Event::RedrawRequested { window });
            }
            changed && s.window.is_some()
        });
        if changed {
            drive();
        }
    }

    /// A pointer event. `kind`: 0 moved, 1 pressed, 2 released, 3 left,
    /// 4 cancelled. `x`, `y`: CSS pixels in the canvas. `device`: the
    /// `pointerType`, 0 mouse (or not known), 1 pen, 2 touch; `id` its
    /// `pointerId`. A pen and a finger become [`Event::Pointer`].
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_pointer(kind: u32, x: f32, y: f32, button_index: u32, mod_bits: u32, device: u32, id: u32) {
        let device = match device {
            1 => Some(PointerKind::Pen),
            2 => Some(PointerKind::Touch),
            _ => None,
        };
        if let Some(device) = device {
            let phase = match kind {
                0 => PointerPhase::Moved,
                1 => PointerPhase::Down,
                2 => PointerPhase::Up,
                3 => PointerPhase::Left,
                _ => PointerPhase::Cancelled,
            };
            deliver(|s, window, out| {
                if !s.pointer_locked {
                    out.push(Event::Pointer { window, x, y, phase, kind: device, id, button: button(button_index), mods: mods(mod_bits) });
                }
            });
            return;
        }
        deliver(|s, window, out| match kind {
            0 if !s.pointer_locked => out.push(Event::PointerMoved { window, x, y }),
            1 | 2 => {
                if !s.pointer_locked {
                    // the press is at this place, also when no move came first (touch)
                    out.push(Event::PointerMoved { window, x, y });
                }
                out.push(Event::PointerButton { window, x, y, button: button(button_index), pressed: kind == 1, mods: mods(mod_bits) });
            }
            3 | 4 => out.push(Event::PointerLeft { window }),
            _ => {}
        });
    }

    /// Raw pointer motion while the pointer is locked (`movementX`, `movementY`).
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_pointer_delta(dx: f32, dy: f32) {
        deliver(|s, window, out| {
            if s.pointer_locked {
                out.push(Event::PointerDelta { window, dx, dy });
            }
        });
    }

    /// The browser gave or took the pointer lock.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_pointer_lock_changed(locked: u32) {
        deliver(|s, window, out| {
            let locked = locked != 0;
            if std::mem::replace(&mut s.pointer_locked, locked) != locked {
                out.push(Event::PointerLockChanged { window, locked });
            }
        });
    }

    /// A `wheel` event with its `deltaMode`.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_wheel(dx: f32, dy: f32, mode: u32, mod_bits: u32) {
        deliver(|s, window, out| {
            let (dx, dy) = (wheel_px(dx, mode, s.width as f32), wheel_px(dy, mode, s.height as f32));
            // lines and pages come from a wheel with notches; pixels can be either
            let source = if mode == 0 { WheelSource::Unknown } else { WheelSource::Wheel };
            out.push(Event::Wheel { window, dx, dy, mods: mods(mod_bits), source });
        });
    }

    /// A `keydown` or `keyup` with its `key` and `code` (both from
    /// `rf_web_alloc`). Returns 1 when the page must call `preventDefault`.
    /// `mod_bits` has 16 when the key was typed into a hidden input of
    /// autofill: a key that edits is the input's then, not the app's.
    ///
    /// # Safety
    /// The pointers are from `rf_web_alloc`, with these lengths.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_web_key(pressed: u32, repeat: u32, mod_bits: u32, key: *mut u8, key_len: usize, code: *mut u8, code_len: usize) -> u32 {
        let (key, code) = unsafe { (take_text(key, key_len), take_text(code, code_len)) };
        let key = web_key(&key, &code);
        let m = mods(mod_bits);
        let stays = web_key_stays(&key, m.ctrl, m.shift, m.alt, m.logo);
        if mod_bits & KEY_IN_FORM != 0 && !crate::autofill::web_key_is_the_apps(&key, m) {
            return 0;
        }
        deliver(|_, window, out| out.push(Event::Key { window, key, pressed: pressed != 0, repeat: repeat != 0, mods: m }));
        !stays as u32
    }

    /// Text was typed (the `input` event of the hidden text field).
    ///
    /// # Safety
    /// The pointer is from `rf_web_alloc`, with this length.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_web_text(text: *mut u8, len: usize) {
        let text = unsafe { take_text(text, len) };
        deliver(|s, window, out| {
            let mut events = Vec::new();
            s.preedit.update(window, Some(text), String::new(), None, &mut events);
            out.extend(events);
        });
    }

    /// The IME's text while it is composed (`compositionupdate`). `done`:
    /// the composition ended (`compositionend`) and `text` is its result.
    ///
    /// # Safety
    /// The pointer is from `rf_web_alloc`, with this length.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_web_composition(done: u32, text: *mut u8, len: usize) {
        let text = unsafe { take_text(text, len) };
        deliver(|s, window, out| {
            let mut events = Vec::new();
            if std::mem::take(&mut s.drop_composition_end) && done != 0 {
                // (the app has this text already)
            } else if done != 0 {
                s.preedit.update(window, Some(text), String::new(), None, &mut events);
            } else {
                // the DOM does not tell where the caret is: it is at the end
                let end = text.len();
                s.preedit.update(window, None, text, Some((end, end)), &mut events);
            }
            out.extend(events);
        });
    }

    /// A hidden input of autofill has this text now (the `input` event:
    /// typed, pasted, composed or filled in by the browser), and this
    /// selection (UTF-16 units; -1: not known, the input has no focus).
    ///
    /// # Safety
    /// The pointer is from `rf_web_alloc`, with this length.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_web_field(slot: i32, text: *mut u8, len: usize, start: i32, end: i32) {
        use crate::autofill::byte_offset;
        let text = unsafe { take_text(text, len) };
        let selection = (start >= 0 && end >= 0).then(|| (byte_offset(&text, start as usize), byte_offset(&text, end as usize)));
        let (restore, news) = with(|s| {
            // the browser wrote into a read-only input: its text goes back
            if let Some(keep) = s.autofill.readonly_text(slot).filter(|t| **t != text) {
                return (Some(keep.to_string()), false);
            }
            let Some(window) = s.window else { return (None, false) };
            let field = s.autofill.reported(slot, &text, selection);
            if let Some(field) = field {
                s.events.push_back(Event::Autofill { window, field, text, selection });
            }
            (None, field.is_some())
        });
        if let Some(keep) = restore {
            let op = crate::autofill::Op::Text { slot, text: keep };
            if let Some(steps) = with(|s| crate::autofill::web_steps(&[op], &s.autofill)) {
                js_str(js::rf_web_form, &steps);
            }
        }
        if news {
            drive();
        }
    }

    /// The canvas (its text field) got or lost the keyboard focus.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_focus(focused: u32) {
        deliver(|s, window, out| {
            let focused = focused != 0;
            if std::mem::replace(&mut s.focused, focused) == focused {
                return;
            }
            if !focused {
                let mut events = Vec::new();
                s.preedit.clear(window, &mut events);
                out.extend(events);
            }
            out.push(Event::Focused { window, focused });
        });
    }

    /// The page's life changed: 0 shown, 1 hidden (`visibilitychange`), 2
    /// frozen (`freeze`, `pagehide` into the back-forward cache), 3
    /// resumed (`resume`, `pageshow` from that cache), 4 the page goes
    /// (`beforeunload`, `pagehide`), 5 online, 6 offline.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_lifecycle(kind: u32) {
        deliver(|_, window, out| {
            let (window, change) = match kind {
                0 => (window, crate::Lifecycle::Shown),
                1 => (window, crate::Lifecycle::Hidden),
                2 => (WindowId::APP, crate::Lifecycle::Freeze),
                3 => (WindowId::APP, crate::Lifecycle::Resume),
                4 => (WindowId::APP, crate::Lifecycle::QuitRequested),
                5 => (WindowId::APP, crate::Lifecycle::Online),
                6 => (WindowId::APP, crate::Lifecycle::Offline),
                _ => return,
            };
            out.push(Event::Lifecycle { window, change });
        });
    }

    /// The animation frame that `rf_web_request_frame` asked for.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_frame() {
        deliver(|s, window, out| {
            s.frame_asked = false;
            if let Some(time) = s.clock.display_frame(Instant::now()) {
                out.push(Event::Frame { window, time });
            }
        });
    }

    /// A waker or the timer fired: run the app's loop once.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_wake_up() {
        drive();
    }

    /// The clipboard's text, for the oldest request. `ok` 0: the browser
    /// gave nothing (no permission, or the clipboard is empty).
    ///
    /// # Safety
    /// The pointer is from `rf_web_alloc`, with this length.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_web_clipboard_text(ok: u32, text: *mut u8, len: usize) {
        let text = unsafe { take_text(text, len) };
        deliver(|s, window, out| {
            let Some(want) = s.reads.pop_front() else { return };
            // our own copy has all formats; the browser only gives the text
            let data = match (ok != 0, s.clipboard.text()) {
                (true, Some(own)) if own == text => s.clipboard.clone(),
                (true, _) => MimeData::from_text(&text),
                (false, _) => MimeData::new(),
            };
            out.push(answer_from(&data, window, Selection::Clipboard, &want));
        });
    }

    /// A drag of another program over the canvas. `kind`: 0 entered,
    /// 1 moved, 2 left. `files`: it carries files (else text).
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_web_drag(kind: u32, x: f32, y: f32, files: u32) {
        deliver(|s, window, out| match kind {
            0 => {
                s.drag = None;
                let mimes = vec![if files != 0 { mime::URI_LIST } else { mime::TEXT }.to_string()];
                out.push(Event::DragEnter { window, x, y, mimes });
            }
            1 => out.push(Event::DragMove { window, x, y }),
            _ => {
                s.drag = None;
                out.push(Event::DragLeave { window });
            }
        });
    }

    /// The drag was dropped. `data` is text, or for files a `text/uri-list`
    /// of `blob:` URLs (the app reads them like other URLs, with rf-http).
    ///
    /// # Safety
    /// The pointer is from `rf_web_alloc`, with this length.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_web_drop(x: f32, y: f32, files: u32, data: *mut u8, len: usize) {
        let text = unsafe { take_text(data, len) };
        deliver(|s, window, out| {
            let offered = if files != 0 { mime::URI_LIST } else { mime::TEXT };
            match s.drag.take() {
                Some((accepted, action)) if crate::same_mime(&accepted, offered) => {
                    out.push(Event::Drop { window, x, y, action, data: Some(crate::DataItem::new(offered, text.into_bytes())) });
                }
                _ => out.push(Event::DragLeave { window }),
            }
        });
    }
}

struct WebWake;
impl WakeImpl for WebWake {
    fn wake(&self) {
        unsafe { js::rf_web_wake() }
    }
}

pub struct WebBackend;

impl WebBackend {
    pub fn connect() -> Result<WebBackend, Error> {
        // a panic shows in the console; the default hook prints to stderr,
        // which the web does not have
        std::panic::set_hook(Box::new(|info| log(2, &format!("renderfi: {info}"))));
        Ok(WebBackend)
    }
}

impl BackendImpl for WebBackend {
    fn kind(&self) -> Backend {
        Backend::Web
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        if desc.popup.is_some() {
            return Err(Error("the web backend has no popup windows".into()));
        }
        with(|s| {
            if s.window.is_some() {
                return Err(Error("the web backend has one window: the page's canvas".into()));
            }
            s.window = Some(id);
            // the first events of a window, the same as on every backend
            let (width, height, scale) = (s.width, s.height, s.scale);
            s.events.push_back(Event::Resized { window: id, width, height, scale });
            s.events.push_back(Event::RedrawRequested { window: id });
            s.redraw_queued = true;
            Ok(())
        })?;
        js_str(js::rf_web_set_title, &desc.title);
        unsafe { js::rf_web_wake() };
        Ok(Box::new(WebWindow { id, cursor: CursorIcon::Default, ime_allowed: None, ime_area: [-1.0; 4] }))
    }

    fn wait_events(&mut self, _timeout: Option<Duration>) -> Vec<Event> {
        // never waits: the page calls the driver when something happens
        with(|s| {
            s.redraw_queued = false;
            s.events.drain(..).collect()
        })
    }

    fn inject(&mut self, event: Event) {
        with(|s| s.events.push_back(event));
        unsafe { js::rf_web_wake() };
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        Arc::new(WebWake)
    }

    fn online(&self) -> bool {
        unsafe { js::rf_web_online() != 0 }
    }

    /// `deviceorientation` events (`rf_web_device_tilt`). iOS Safari
    /// sends them only after the user allowed it: the page asks at the
    /// next tap (see `web/renderfi.js`).
    fn set_device_tilt(&mut self, on: bool) -> bool {
        // SAFETY: an import of the loader; no pointers.
        let has = unsafe { js::rf_web_device_orientation(on as u32) } != 0;
        with(|s| {
            s.tilt_on = on && has;
            if !s.tilt_on {
                s.tilt.stop();
            }
        });
        has
    }

    fn device_tilt(&self) -> Option<[f32; 2]> {
        with(|s| s.tilt.last)
    }

    fn device_tilt_running(&self) -> bool {
        with(|s| s.tilt_on)
    }

    /// `navigator.vibrate` (Android browsers; Safari has none): a short
    /// buzz, longer for the heavier kinds.
    fn haptic(&self, haptic: crate::Haptic) -> bool {
        self.haptic_after(haptic, Duration::ZERO).unwrap_or(false)
    }

    fn has_haptics(&self) -> bool {
        true
    }

    /// The same after `delay`, with `setTimeout`.
    fn haptic_after(&self, haptic: crate::Haptic, delay: Duration) -> Option<bool> {
        use crate::Haptic as H;
        let ms = match haptic {
            H::Selection | H::Rigid => 8,
            H::Light => 10,
            H::Medium | H::Soft => 15,
            H::Heavy | H::Success => 25,
            H::Warning => 35,
            H::Error => 50,
        };
        let delay = ((delay.as_micros() + 500) / 1000).min(u32::MAX as u128) as u32;
        Some(unsafe { js::rf_web_vibrate(ms, delay) != 0 })
    }

    fn set_prevent_quit(&self, prevent: bool) {
        unsafe { js::rf_web_prevent_quit(prevent as u32) }
    }

    fn appearance(&self) -> Appearance {
        with(|s| s.appearance)
    }
}

struct WebWindow {
    id: WindowId,
    cursor: CursorIcon,
    /// What the page was last told about text input: apps say it after
    /// every frame, the page only hears changes.
    ime_allowed: Option<bool>,
    ime_area: [f32; 4],
}

impl Drop for WebWindow {
    fn drop(&mut self) {
        with(|s| s.window = None);
    }
}

impl WindowImpl for WebWindow {
    fn id(&self) -> WindowId {
        self.id
    }
    fn size(&self) -> (u32, u32, f32) {
        with(|s| (s.width, s.height, s.scale))
    }
    fn safe_area(&self) -> [f32; 4] {
        with(|s| s.safe_area)
    }
    fn keyboard_rect(&self) -> Option<[f32; 4]> {
        with(|s| s.keyboard)
    }
    fn keyboard_slide(&self) -> (f32, [f32; 4]) {
        // (a browser tells no time)
        (crate::KEYBOARD_SLIDE_WEB, [0.0, 0.0, 0.58, 1.0])
    }
    fn set_title(&mut self, title: &str) {
        js_str(js::rf_web_set_title, title);
    }
    fn focus(&mut self) {
        unsafe { js::rf_web_focus_canvas() };
    }
    fn set_fullscreen(&mut self, fullscreen: bool) {
        with(|s| s.fullscreen = fullscreen);
        unsafe { js::rf_web_fullscreen(fullscreen as u32) };
    }
    fn is_fullscreen(&self) -> bool {
        with(|s| s.fullscreen)
    }
    fn set_cursor(&mut self, cursor: CursorIcon) {
        if self.cursor != cursor {
            self.cursor = cursor;
            js_str(js::rf_web_set_cursor, cursor_css(cursor));
        }
    }
    fn set_pointer_lock(&mut self, lock: bool) -> bool {
        // the browser answers later (`rf_web_pointer_lock_changed`); it
        // only gives the lock after a click
        unsafe { js::rf_web_pointer_lock(lock as u32) };
        true
    }
    fn pointer_locked(&self) -> bool {
        with(|s| s.pointer_locked)
    }
    fn request_redraw(&mut self) {
        let queued = with(|s| {
            if s.redraw_queued {
                return false;
            }
            s.redraw_queued = true;
            s.events.push_back(Event::RedrawRequested { window: self.id });
            true
        });
        if queued {
            unsafe { js::rf_web_wake() };
        }
    }
    fn request_frame(&mut self) -> Option<FrameTime> {
        let (time, ask) = with(|s| {
            let time = s.clock.request(Instant::now());
            let ask = time.is_none() && !std::mem::replace(&mut s.frame_asked, true);
            (time, ask)
        });
        if ask {
            unsafe { js::rf_web_request_frame() };
        }
        time
    }
    fn will_present(&mut self, _width: u32, _height: u32) {}
    fn frame_count(&self) -> u64 {
        with(|s| s.frames)
    }
    fn present(&mut self, _pixels: &[u32], _width: u32, _height: u32, _stride: u32) -> Result<(), Error> {
        Err(Error("the web backend shows no CPU pixels: it draws with WebGPU".into()))
    }
    fn raw_handle(&self) -> RawHandle {
        RawHandle::Web
    }
    fn presented(&mut self, at: Instant) {
        with(|s| {
            s.frames += 1;
            s.clock.presented(at);
        });
    }
    fn set_selection(&mut self, selection: Selection, data: MimeData) {
        match selection {
            Selection::Clipboard => {
                // the browser takes the text; the other formats stay in the page
                if let Some(text) = data.text() {
                    js_str(js::rf_web_clipboard_write, &text);
                }
                with(|s| s.clipboard = data);
            }
            Selection::Primary => with(|s| s.primary = data),
        }
    }
    fn request_selection(&mut self, selection: Selection, want: Want) {
        match selection {
            Selection::Clipboard => {
                with(|s| s.reads.push_back(want));
                unsafe { js::rf_web_clipboard_read() };
            }
            Selection::Primary => {
                let id = self.id;
                with(|s| {
                    let event = answer_from(&s.primary, id, selection, &want);
                    s.events.push_back(event);
                });
                unsafe { js::rf_web_wake() };
            }
        }
    }
    fn accept_drop(&mut self, mime: Option<&str>, action: DragAction) {
        with(|s| s.drag = mime.map(|m| (m.to_string(), action)));
    }
    fn start_drag(&mut self, _data: MimeData, _actions: &[DragAction], _icon: Option<&DragIcon>) {
        // A drag to other programs must start in a DOM `dragstart` event,
        // which a canvas does not get: the drag ends at once.
        let id = self.id;
        with(|s| s.events.push_back(Event::DragEnded { window: id, action: None }));
        unsafe { js::rf_web_wake() };
    }
    fn set_ime_allowed(&mut self, allowed: bool) {
        if self.ime_allowed != Some(allowed) {
            self.ime_allowed = Some(allowed);
            // (a place below zero: the text field stays where it is)
            unsafe { js::rf_web_ime(allowed as u32, -1.0, -1.0, 0.0, 0.0) };
        }
    }
    /// The hidden field ends its composition (a blur and a focus again);
    /// its end is not typed a second time.
    fn reset_ime(&mut self) {
        let composing = with(|s| {
            let composing = !s.preedit.text().is_empty();
            s.preedit.reset();
            s.drop_composition_end = composing;
            composing
        });
        if composing {
            unsafe { js::rf_web_ime_reset() };
        }
    }
    fn takes_autofill(&self) -> bool {
        true
    }
    /// The hidden `<form>` of the page: see the module docs.
    fn set_autofill(&mut self, state: &rf_util::autofill::FormState) {
        // (the page's calls can send events back: not inside `with`)
        let steps = with(|s| {
            let ops = s.autofill.update(state, crate::autofill::web_usable);
            crate::autofill::web_steps(&ops, &s.autofill)
        });
        if let Some(steps) = steps {
            js_str(js::rf_web_form, &steps);
        }
    }
    fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        if self.ime_area != [x, y, width, height] {
            self.ime_area = [x, y, width, height];
            unsafe { js::rf_web_ime(self.ime_allowed.unwrap_or(true) as u32, x, y, width, height) };
        }
    }
}
