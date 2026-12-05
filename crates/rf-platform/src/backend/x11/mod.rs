//! X11 backend (fallback). Simpler than the Wayland one.
//!
//! libX11 is loaded at run time. Frames are sent with `XPutImage` (no
//! shared memory, no vsync). Text input uses XIM with `Xutf8LookupString`
//! (see `xim.rs` for pre-edit and input styles). The clipboard and the
//! primary selection are in `selection.rs`, drag and drop (XDND version 5,
//! into and out of windows) in `dnd.rs` and `xdnd.rs`.
//!
//! Popups ([`crate::Popup`]) are override-redirect windows placed next to
//! their anchor and flipped to stay inside the monitor under the anchor
//! (`XRRGetMonitors` of RandR 1.5 from libXrandr, loaded at run time;
//! without it the whole screen). With `grab` they take the pointer and
//! keyboard. A press in another of our windows (or, with the grab,
//! anywhere) closes the popups it is not in (`popup::popups_to_close`).
//!
//! # Pointer lock
//!
//! `Window::set_pointer_lock` grabs the pointer for the window (confined
//! to it, with an empty cursor) and puts it back to the middle of the
//! window after every batch of events, so it never reaches an edge. The
//! motion comes from XInput2 (`XI_RawMotion` selected on the root window
//! for the time of the lock; libXi is loaded at the first lock): the
//! device's own values, without acceleration. Without XInput2 it is the
//! difference of the normal motion events (`pointer_lock::WarpDelta`),
//! with acceleration. At unlock the pointer goes back where it was.
//!
//! # Touch
//!
//! With XInput 2.2 (libXi, loaded with the first window) every window
//! asks for touch events (`XI_TouchBegin`, `XI_TouchUpdate`,
//! `XI_TouchEnd`). Each finger of a touch screen then comes as
//! `Event::Pointer` with `PointerKind::Touch` and its touch id, and the
//! server sends us no pointer events made of the first finger. Touches
//! of a touchpad (a dependent touch device) are left out: the touchpad
//! moves the pointer as before. Without XInput 2.2 a touch screen is a
//! mouse (the server's pointer events of the first finger). No pens: a
//! pen on X11 is a mouse.
//!
//! # Limits
//!
//! - One scale for all windows: `RF_SCALE`, else `Xft.dpi / 96`, else 1.
//!   It does not change while the app runs.
//! - `request_redraw` is paced by a 60 Hz timer. The frame clock
//!   (`request_frame`) follows the display: see `present.rs`.
//! - Xlib ends the process when the X server goes away. We do not
//!   replace its error handlers for good (they are global to the
//!   process); calls on other apps' windows catch errors for a moment
//!   ([`Conn::trap`]).
//! - No XShm. Without a grab, a press in another app does not close a
//!   popup (X11 does not tell us about it).

mod dnd;
mod ffi;
mod present;
mod selection;
mod xdnd;
mod xim;

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use rf_util::time::Instant;
use std::time::Duration;

use self::ffi::*;
use self::dnd::{DragOut, DropIn};
use self::selection::{Atoms, OWNED, Transfers, owned_none};
use self::xdnd::DndAtoms;
use self::xim::{SharedPreedit, query_styles};
use super::clipboard::Want;
use super::frame_clock::{DEFAULT_FRAME_INTERVAL, DisplayClock, frame_interval};
use super::ime::Preedit;
use super::linux_appearance::Watcher;
use super::pointer_lock::{WarpDelta, xi_raw_delta};
use super::touch::{Touches, push_move};
use super::popup::{self, Rect};
use super::linux_sys::{LC_CTYPE, POLLIN, PollFd, WakeFd, poll_fds, setlocale};
use super::{BackendImpl, WHEEL_NOTCH_PX, WakeImpl, WindowImpl, trace};
use crate::DamageRect;
use crate::keysym::{is_text, key_from_keysyms};
use crate::{
    Backend, CursorIcon, DragAction, DragIcon, Error, Event, FrameSource, FrameTime, Lifecycle, MimeData, Modifiers, Monitor, MouseButton,
    PointerKind, RawHandle, Selection, Subpixel, WheelSource, WindowDesc, WindowId,
};
use std::collections::HashMap;

/// Shortest time between two frames asked for with `request_redraw`.
const FRAME_INTERVAL: Duration = Duration::from_micros(16_600);
/// Data larger than this is sent with INCR, in chunks of this size (or
/// smaller when the server's requests are smaller).
const INCR_CHUNK: usize = 1 << 20;

// ---------------------------------------------------------------------------
// Pure helpers (unit tested)
// ---------------------------------------------------------------------------

/// The value of `name` (like "Xft.dpi") in the X resource database text.
fn resource<'a>(resources: &'a str, name: &str) -> Option<&'a str> {
    resources.lines().find_map(|line| line.trim().strip_prefix(name)?.trim_start().strip_prefix(':')).map(str::trim)
}

/// Finds `Xft.dpi` in the X resource database text.
fn parse_xft_dpi(resources: &str) -> Option<f32> {
    resource(resources, "Xft.dpi").and_then(|v| v.parse::<f32>().ok()).filter(|dpi| dpi.is_finite() && *dpi > 0.0)
}

/// `Xft.rgba` in the X resource database text: the stripe layout the
/// desktop draws its text for.
fn parse_xft_rgba(resources: &str) -> Subpixel {
    resource(resources, "Xft.rgba").and_then(Subpixel::parse).unwrap_or_default()
}

/// The scale: `RF_SCALE` wins, then `Xft.dpi`, then 1. Kept in a sane range.
fn pick_scale(rf_scale: Option<&str>, resources: Option<&str>) -> f32 {
    let ok = |s: &f32| s.is_finite() && (0.25..=8.0).contains(s);
    rf_scale
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(ok)
        .or_else(|| resources.and_then(parse_xft_dpi).map(|dpi| dpi / 96.0).filter(ok))
        .unwrap_or(1.0)
}

/// Device pixels to logical pixels for a window size.
fn logical_size(px: u32, scale: f32) -> u32 {
    ((px as f32 / scale).round() as u32).max(1)
}

/// X button number to our button. `None` for the wheel buttons 4 to 7.
fn x_button(button: c_uint) -> Option<MouseButton> {
    match button {
        1 => Some(MouseButton::Left),
        2 => Some(MouseButton::Middle),
        3 => Some(MouseButton::Right),
        4..=7 => None,
        other => Some(MouseButton::Other(other as u16)),
    }
}

/// Wheel buttons to `(dx, dy)` in logical pixels.
fn x_wheel(button: c_uint) -> Option<(f32, f32)> {
    match button {
        4 => Some((0.0, -WHEEL_NOTCH_PX)),
        5 => Some((0.0, WHEEL_NOTCH_PX)),
        6 => Some((-WHEEL_NOTCH_PX, 0.0)),
        7 => Some((WHEEL_NOTCH_PX, 0.0)),
        _ => None,
    }
}

/// X modifier state bits to our modifiers.
fn x_mods(state: c_uint) -> Modifiers {
    Modifiers { shift: state & 1 != 0, ctrl: state & 4 != 0, alt: state & 8 != 0, logo: state & 64 != 0 }
}

/// Glyph index in the X cursor font for a cursor.
fn cursor_glyph(cursor: CursorIcon) -> c_uint {
    match cursor {
        CursorIcon::Default => 68,           // XC_left_ptr
        CursorIcon::Pointer => 60,           // XC_hand2
        CursorIcon::Text => 152,             // XC_xterm
        CursorIcon::Move => 52,              // XC_fleur
        CursorIcon::ResizeHorizontal => 108, // XC_sb_h_double_arrow
        CursorIcon::ResizeVertical => 116,   // XC_sb_v_double_arrow
        CursorIcon::ResizeNwse => 14,        // XC_bottom_right_corner
        CursorIcon::ResizeNesw => 12,        // XC_bottom_left_corner
        CursorIcon::Grab => 58,              // XC_hand1
        CursorIcon::Grabbing => 52,          // XC_fleur
        CursorIcon::NotAllowed => 24,        // XC_circle
        CursorIcon::Crosshair => 34,         // XC_crosshair
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

struct XWin {
    id: WindowId,
    window: XID,
    gc: GC,
    /// Input context for text, or null.
    ic: XIC,
    /// Input style of `ic`.
    ic_style: c_ulong,
    /// Changed by the IC's pre-edit callbacks. Must outlive `ic`.
    xim: SharedPreedit,
    /// The pre-edit the app was told about.
    preedit: Preedit,
    ime_allowed: bool,
    /// Caret position for the input method, in device pixels.
    spot: (i16, i16),
    focused: bool,
    /// Size in device pixels.
    px: (u32, u32),
    /// A `RedrawRequested` is owed.
    redraw: bool,
    /// Time of the last present, to pace redraws. `None` also says that
    /// the server lost pixels of the window (it was resized or uncovered).
    presented: Option<Instant>,
    /// The size of the last frame the window got.
    shown: Option<(u32, u32)>,
    /// The frame clock (`Window::request_frame`).
    clock: DisplayClock,
    /// The screen's frame events for the clock (the Present extension);
    /// `None`: a timer drives the clock.
    frames: Option<present::WindowFrames>,
    /// The parent of a popup.
    popup_parent: Option<WindowId>,
    /// A popup that holds the pointer and keyboard grab.
    grab: bool,
    /// The last `accept_drop`: format and action.
    accept: Option<(String, DragAction)>,
    resizable: bool,
    visible: bool,
    /// Asked for with `set_fullscreen` (the window manager does it).
    fullscreen: bool,
    /// Asked for with `set_maximized` (the window manager does it).
    maximized: bool,
    /// Mapped on the screen (`MapNotify` .. `UnmapNotify`: a window
    /// manager unmaps a minimized window).
    mapped: bool,
    /// The X server says the window is fully covered (`VisibilityNotify`;
    /// a compositing manager never says so).
    obscured: bool,
    /// What the app was told last: `Lifecycle::Shown` (true) or `Hidden`.
    told_shown: bool,
    /// The window lets what is behind it through (see `transparent_now`).
    transparent: bool,
}

/// XInput2, when the server and libXi have it.
struct Xi2 {
    lib: Xi,
    /// The major opcode of the extension: its events carry it.
    opcode: c_int,
    /// The server speaks 2.2 or later: touch events.
    touch: bool,
}

/// A pointer lock (`Window::set_pointer_lock`). One at a time.
struct PointerLock {
    window: WindowId,
    /// Where the pointer was on the screen (root coordinates): it goes
    /// back there.
    start: (c_int, c_int),
    /// The home point (the middle of the window, device pixels) and,
    /// without XInput2, the moves between motion events.
    warp: WarpDelta,
    /// The motion comes from XInput2 raw events.
    raw: bool,
    /// The pointer left home: put it back after this batch of events.
    moved: bool,
}

struct Conn {
    display: *mut Display,
    root: XID,
    visual: *mut Visual,
    depth: c_int,
    /// Our own colormap (needed for the 32-bit visual), or 0.
    colormap: XID,
    wm_protocols: Atom,
    wm_delete_window: Atom,
    net_wm_name: Atom,
    utf8_string: Atom,
    /// Input method, or null.
    im: XIM,
    /// Input styles `im` supports.
    im_styles: Vec<c_ulong>,
    /// Hidden window that owns the clipboard and receives pastes.
    helper: XID,
    atoms: Atoms,
    /// Our data while we own the clipboard, the primary selection and the
    /// data of our drag (`selection::DND`).
    owned: [Option<MimeData>; OWNED],
    transfers: Transfers,
    /// Atoms by name and names by atom (formats are arbitrary names).
    atom_ids: RefCell<HashMap<String, Atom>>,
    atom_names: RefCell<HashMap<Atom, String>>,
    dnd: DndAtoms,
    /// A drag over one of our windows.
    drop_in: Option<DropIn>,
    /// A drag out of one of our windows.
    drag_out: Option<DragOut>,
    /// Mouse buttons held (presses minus releases on our windows).
    buttons: u32,
    screen: c_int,
    /// Largest data we send in one property, in bytes; larger data goes
    /// in INCR chunks of this size.
    incr_chunk: usize,
    /// Server time of the last input event (0 = CurrentTime).
    last_time: c_ulong,
    /// Root position and modifier keys of the last pointer or key event.
    last_root: (i32, i32),
    last_mods: Modifiers,
    /// RandR 1.5 (monitors for popups), when the library and the server
    /// have it.
    xrandr: Option<Xrandr>,
    /// The Present extension, for the frame clocks; `None`: timers.
    present: Option<present::Present>,
    /// The SHAPE extension 1.1 (an input shape for the drag icon), when
    /// the library and the server have it.
    xext: Option<Xext>,
    scale: f32,
    /// From `Xft.rgba`.
    subpixel: Subpixel,
    windows: Vec<XWin>,
    events: Vec<Event>,
    /// Font cursors made so far.
    cursors: Vec<(CursorIcon, XID)>,
    /// A cursor that shows nothing (made at the first pointer lock), or 0.
    blank_cursor: XID,
    /// XInput2: `None` until the first window or pointer lock looked for it.
    xi2: Option<Option<Xi2>>,
    /// The fingers that are down (XInput2 touch events).
    touches: Touches,
    /// Devices that sent touch events: true for a touch screen (direct
    /// touch), false for a touchpad. Asked once per device.
    touch_devices: HashMap<c_int, bool>,
    lock: Option<PointerLock>,
    /// Keys that are down, by keycode. Used to mark repeats.
    down: [bool; 256],
    wake: Arc<WakeFd>,
    /// Wake from sleep, low memory and the network (`linux_life`).
    life: super::linux_life::SystemWatch,
    /// The library. Last field: dropped after `Conn::drop` closed the display.
    x: Xlib,
}

/// Inside `Conn::trap`: an X error is expected and only noted.
static TRAPPING: AtomicBool = AtomicBool::new(false);
/// An X error came inside `Conn::trap`.
static TRAP_ERROR: AtomicBool = AtomicBool::new(false);
/// X errors outside `Conn::trap` since the start.
static X_ERRORS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Only the first errors are printed: a broken app must not flood the log.
const X_ERRORS_PRINTED: u32 = 16;

/// The error handler of the process for X protocol errors. Xlib's own
/// handler prints the error and calls `exit(1)`. But most protocol errors
/// are harmless races: a window of another app (the requestor of a
/// selection, a drag source) is gone before the answer arrives. So an
/// error is logged and the app goes on. Installed once, in `connect`.
unsafe extern "C" fn on_x_error(_: *mut Display, event: *mut std::ffi::c_void) -> c_int {
    if TRAPPING.load(Ordering::Relaxed) {
        TRAP_ERROR.store(true, Ordering::Relaxed);
        return 0;
    }
    let n = X_ERRORS.fetch_add(1, Ordering::Relaxed);
    // SAFETY: Xlib passes a valid XErrorEvent (NULL is checked).
    if let (true, Some(e)) = (n < X_ERRORS_PRINTED, unsafe { (event as *const XErrorEvent).as_ref() }) {
        eprintln!("[rf-platform] X error {} ({}) in request {}.{} for resource {:#x}; the app goes on", e.error_code, x_error_name(e.error_code), e.request_code, e.minor_code, e.resourceid);
        if n + 1 == X_ERRORS_PRINTED {
            eprintln!("[rf-platform] more X errors are not printed");
        }
    }
    0 // (Xlib ignores the value)
}

/// The name of a core X error code.
fn x_error_name(code: u8) -> &'static str {
    const NAMES: [&str; 18] = [
        "Success", "BadRequest", "BadValue", "BadWindow", "BadPixmap", "BadAtom", "BadCursor", "BadFont", "BadMatch", "BadDrawable", "BadAccess", "BadAlloc", "BadColor", "BadGC", "BadIDChoice", "BadName",
        "BadLength", "BadImplementation",
    ];
    NAMES.get(code as usize).copied().unwrap_or("an extension's error")
}

#[cfg(test)]
mod error_tests {
    use super::*;

    /// The handler returns (it does not end the process), counts the error,
    /// and inside a trap it only sets the trap's flag.
    #[test]
    fn an_x_error_is_noted_and_the_process_goes_on() {
        let mut e = XErrorEvent { type_: 0, display: ptr::null_mut(), resourceid: 0x1234, serial: 1, error_code: 3, request_code: 18, minor_code: 0 };
        let p = &mut e as *mut XErrorEvent as *mut std::ffi::c_void;
        let before = X_ERRORS.load(Ordering::Relaxed);
        // SAFETY: a valid event; the display is not used.
        assert_eq!(unsafe { on_x_error(ptr::null_mut(), p) }, 0);
        assert_eq!(X_ERRORS.load(Ordering::Relaxed), before + 1);
        TRAPPING.store(true, Ordering::Relaxed);
        TRAP_ERROR.store(false, Ordering::Relaxed);
        // SAFETY: as above.
        unsafe { on_x_error(ptr::null_mut(), p) };
        TRAPPING.store(false, Ordering::Relaxed);
        assert!(TRAP_ERROR.load(Ordering::Relaxed));
        assert_eq!(X_ERRORS.load(Ordering::Relaxed), before + 1, "a trapped error is not counted");
        assert_eq!(x_error_name(3), "BadWindow");
        assert_eq!(x_error_name(200), "an extension's error");
    }
}

impl Conn {
    fn win_index(&self, id: WindowId) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    fn logical(&self, w: &XWin) -> (u32, u32) {
        (logical_size(w.px.0, self.scale), logical_size(w.px.1, self.scale))
    }

    fn flush(&self) {
        // SAFETY: the display is open until `Conn::drop`.
        unsafe { (self.x.XFlush)(self.display) };
    }

    /// Runs `f` and tells if an X error came from it. For calls on other
    /// apps' windows, which can go away at any time: there an error is
    /// normal, so it is not logged. `None` when an error came. Costs two
    /// round trips.
    fn trap<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        // SAFETY: open display. Xlib is used from this thread only.
        unsafe {
            (self.x.XSync)(self.display, 0); // errors of earlier calls are not ours
            TRAP_ERROR.store(false, Ordering::Relaxed);
            TRAPPING.store(true, Ordering::Relaxed);
            let value = f();
            (self.x.XSync)(self.display, 0);
            TRAPPING.store(false, Ordering::Relaxed);
            (!TRAP_ERROR.load(Ordering::Relaxed)).then_some(value)
        }
    }

    /// Puts premultiplied 0xAARRGGBB rows (`stride` in pixels) into a
    /// window or pixmap of our visual.
    fn put_pixels(&self, drawable: XID, gc: GC, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        self.put_boxes(drawable, gc, pixels, width, height, stride, &[DamageRect { x: 0, y: 0, width, height }])
    }

    /// Copy the boxes `boxes` of the frame to the same places of `drawable`.
    #[allow(clippy::too_many_arguments)]
    fn put_boxes(&self, drawable: XID, gc: GC, pixels: &[u32], width: u32, height: u32, stride: u32, boxes: &[DamageRect]) -> Result<(), Error> {
        if width == 0 || height == 0 || stride < width || pixels.len() < (stride * (height - 1) + width) as usize {
            return Err(Error("put_pixels: the pixels do not fill the size".into()));
        }
        let native_order = if cfg!(target_endian = "big") { 1 } else { 0 };
        let mut image = XImage {
            width: width as c_int,
            height: height as c_int,
            xoffset: 0,
            format: Z_PIXMAP,
            // Xlib only reads the pixels in XPutImage.
            data: pixels.as_ptr() as *mut c_char,
            byte_order: native_order,
            bitmap_unit: 32,
            bitmap_bit_order: native_order,
            bitmap_pad: 32,
            depth: self.depth,
            bytes_per_line: (stride * 4) as c_int,
            bits_per_pixel: 32,
            red_mask: 0xff0000,
            green_mask: 0x00ff00,
            blue_mask: 0x0000ff,
            obdata: ptr::null_mut(),
            funcs: [ptr::null_mut(); 6],
        };
        // SAFETY: `image` describes `pixels` exactly (`height` rows of
        // `stride` pixels; the length was checked above). XPutImage copies
        // the pixels into the request before it returns.
        unsafe {
            if (self.x.XInitImage)(&mut image) == 0 {
                return Err(Error("XInitImage failed".into()));
            }
            // XPutImage sends only the box it is asked for
            for b in boxes.iter().filter_map(|b| b.inside(width, height)) {
                (self.x.XPutImage)(self.display, drawable, gc, &mut image, b.x as c_int, b.y as c_int, b.x as c_int, b.y as c_int, b.width, b.height);
            }
            (self.x.XFlush)(self.display);
        }
        Ok(())
    }

    /// Tell the app when window `i` became visible or not. A window that
    /// was never mapped yet counts as shown (it opens).
    fn tell_shown(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let shown = w.mapped && !w.obscured;
        if std::mem::replace(&mut w.told_shown, shown) != shown {
            let change = if shown { Lifecycle::Shown } else { Lifecycle::Hidden };
            self.events.push(Event::Lifecycle { window: w.id, change });
        }
    }

    /// The monitors with their names, for `Platform::monitors`.
    fn monitor_list(&self) -> Vec<Monitor> {
        let mut out = Vec::new();
        if let Some(r) = &self.xrandr {
            let mut n: c_int = 0;
            // SAFETY: open display; the list has `n` entries and is freed
            // with XRRFreeMonitors; each name from XGetAtomName is freed with XFree.
            unsafe {
                let list = (r.XRRGetMonitors)(self.display, self.root, 1, &mut n);
                if !list.is_null() {
                    for m in std::slice::from_raw_parts(list, n.max(0) as usize) {
                        let p = (self.x.XGetAtomName)(self.display, m.name);
                        let name = if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() };
                        if !p.is_null() {
                            (self.x.XFree)(p.cast());
                        }
                        let (width, height) = (m.width.max(0) as u32, m.height.max(0) as u32);
                        let logical = (logical_size(width, self.scale), logical_size(height, self.scale));
                        out.push(Monitor { name, x: m.x, y: m.y, width, height, logical_size: logical, scale: self.scale, primary: m.primary != 0 });
                    }
                    (r.XRRFreeMonitors)(list);
                }
            }
        }
        if out.is_empty() {
            let (x, y, width, height) = self.monitors()[0];
            let (width, height) = (width.max(0) as u32, height.max(0) as u32);
            let logical = (logical_size(width, self.scale), logical_size(height, self.scale));
            out.push(Monitor { name: "screen".into(), x, y, width, height, logical_size: logical, scale: self.scale, primary: true });
        }
        out
    }

    /// The monitors (root coordinates, device pixels). The whole screen
    /// when RandR 1.5 is missing.
    fn monitors(&self) -> Vec<Rect> {
        let mut out = Vec::new();
        if let Some(r) = &self.xrandr {
            let mut n: c_int = 0;
            // SAFETY: open display; the list has `n` entries and is freed
            // with XRRFreeMonitors.
            unsafe {
                let list = (r.XRRGetMonitors)(self.display, self.root, 1, &mut n);
                if !list.is_null() {
                    let monitors = std::slice::from_raw_parts(list, n.max(0) as usize);
                    out.extend(monitors.iter().map(|m| (m.x, m.y, m.width, m.height)));
                    (r.XRRFreeMonitors)(list);
                }
            }
        }
        if out.is_empty() {
            // SAFETY: open display.
            let (w, h) = unsafe { ((self.x.XDisplayWidth)(self.display, self.screen), (self.x.XDisplayHeight)(self.display, self.screen)) };
            out.push((0, 0, w, h));
        }
        out
    }

    /// Reads and handles all X events that are ready.
    fn pump(&mut self) {
        // SAFETY: the display is open. `ev` is a full-size XEvent that
        // XNextEvent fills before we read it.
        unsafe {
            while (self.x.XPending)(self.display) > 0 {
                let mut ev: XEvent = std::mem::zeroed();
                (self.x.XNextEvent)(self.display, &mut ev);
                // The input method may use the event (compose, IME). Its
                // pre-edit callbacks run in here.
                let filtered = (self.x.XFilterEvent)(&mut ev, 0) != 0;
                self.sync_preedits();
                if !filtered {
                    self.handle(&mut ev);
                }
            }
        }
        self.hold_pointer();
    }

    // -- pointer lock -------------------------------------------------------

    fn pointer_locked(&self, id: WindowId) -> bool {
        self.lock.as_ref().is_some_and(|l| l.window == id)
    }

    /// A cursor without a picture.
    fn blank_cursor(&mut self) -> XID {
        if self.blank_cursor == 0 {
            let (bits, mut color) = ([0 as c_char; 1], XColor::default());
            // SAFETY: open display. A 1x1 bitmap with no bit set is both
            // the picture and the mask, so no pixel shows. The cursor
            // keeps its own copy of the bitmap.
            unsafe {
                let bitmap = (self.x.XCreateBitmapFromData)(self.display, self.root, bits.as_ptr(), 1, 1);
                self.blank_cursor = (self.x.XCreatePixmapCursor)(self.display, bitmap, bitmap, &mut color, &mut color, 0, 0);
                (self.x.XFreePixmap)(self.display, bitmap);
            }
        }
        self.blank_cursor
    }

    /// Asks for (or stops) XInput2 raw motion events. False when there is
    /// no XInput2.
    fn select_raw_motion(&mut self, on: bool) -> bool {
        let (display, x) = (self.display, &self.x);
        let Some(xi) = self.xi2.get_or_insert_with(|| load_xi2(x, display)) else { return false };
        let mut bits = [0u8; 4];
        if on {
            bits[XI_RAW_MOTION as usize / 8] |= 1 << (XI_RAW_MOTION % 8);
        }
        let mut mask = XIEventMask { deviceid: XI_ALL_MASTER_DEVICES, mask_len: bits.len() as c_int, mask: bits.as_mut_ptr() };
        // SAFETY: open display; the mask lives across the call. Raw
        // events are selected on the root window. An empty mask ends it.
        unsafe { (xi.lib.XISelectEvents)(display, self.root, &mut mask, 1) == 0 }
    }

    /// Asks for XInput2 touch events on our window `xwin`: then each
    /// finger of a touch screen comes as a touch, and the server makes no
    /// pointer events of the first one for us. Needs XInput 2.2.
    fn select_touch(&mut self, xwin: XID) {
        let (display, x) = (self.display, &self.x);
        let Some(xi) = self.xi2.get_or_insert_with(|| load_xi2(x, display)) else { return };
        if !xi.touch {
            return;
        }
        let select = xi.lib.XISelectEvents;
        let mut bits = [0u8; 4];
        for e in [XI_TOUCH_BEGIN, XI_TOUCH_UPDATE, XI_TOUCH_END] {
            bits[e as usize / 8] |= 1 << (e % 8);
        }
        let mut mask = XIEventMask { deviceid: XI_ALL_MASTER_DEVICES, mask_len: bits.len() as c_int, mask: bits.as_mut_ptr() };
        // SAFETY: open display, our window; the mask lives across the
        // call. The three touch events must be asked for together. Only
        // one client may ask on a window; an error (it should not come)
        // is caught, not fatal.
        let ok = self.trap(|| unsafe { select(display, xwin, &mut mask, 1) });
        trace!("x11: touch events on window {xwin:#x}: {}", ok.is_some());
    }

    /// True when `device` is a touch screen (direct touch). Asked of the
    /// server once per device.
    fn is_touch_screen(&mut self, device: c_int) -> bool {
        if let Some(direct) = self.touch_devices.get(&device) {
            return *direct;
        }
        let Some(Some(xi)) = &self.xi2 else { return false };
        let (query, free, display) = (xi.lib.XIQueryDevice, xi.lib.XIFreeDeviceInfo, self.display);
        // SAFETY: open display, a valid out pointer. The result has `n`
        // devices, each with `num_classes` class pointers, until it is
        // freed. A device that went away is an error (caught).
        let direct = self.trap(|| unsafe {
            let mut n: c_int = 0;
            let info = query(display, device, &mut n);
            if info.is_null() {
                return false;
            }
            let direct = n >= 1 && {
                let d = &*info;
                let classes = if d.classes.is_null() || d.num_classes <= 0 { &[][..] } else { std::slice::from_raw_parts(d.classes, d.num_classes as usize) };
                classes.iter().any(|&c| !c.is_null() && (*c).type_ == XI_TOUCH_CLASS && (*c.cast::<XITouchClassInfo>()).mode == XI_DIRECT_TOUCH)
            };
            free(info);
            direct
        });
        let direct = direct.unwrap_or(false);
        trace!("x11: device {device} has touches; a touch screen: {direct}");
        self.touch_devices.insert(device, direct);
        direct
    }

    /// See `Window::set_pointer_lock`.
    fn lock_pointer(&mut self, id: WindowId) -> bool {
        if self.pointer_locked(id) {
            return true;
        }
        let Some(i) = self.win_index(id) else { return false };
        // A drag out and an open menu hold the pointer grab themselves.
        if self.drag_out.is_some() || self.windows.iter().any(|w| w.grab) {
            return false;
        }
        // the lock of another window ends: there is one pointer
        self.end_lock(true);
        let (xwin, px) = (self.windows[i].window, self.windows[i].px);
        let home = (px.0 as i32 / 2, px.1 as i32 / 2);
        let cursor = self.blank_cursor();
        let (mut root, mut child, mut mask) = (0 as XID, 0 as XID, 0 as c_uint);
        let (mut root_x, mut root_y, mut win_x, mut win_y) = (0 as c_int, 0 as c_int, 0 as c_int, 0 as c_int);
        // SAFETY: open display, our window, valid out pointers. The grab
        // sends all pointer events to the window (owner_events 0), keeps
        // the pointer inside it (confine_to) and shows the empty cursor.
        let grabbed = unsafe {
            (self.x.XQueryPointer)(self.display, xwin, &mut root, &mut child, &mut root_x, &mut root_y, &mut win_x, &mut win_y, &mut mask);
            let events = (BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK) as c_uint;
            (self.x.XGrabPointer)(self.display, xwin, 0, events, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, xwin, cursor, CURRENT_TIME)
        };
        if grabbed != GRAB_SUCCESS {
            trace!("x11: pointer lock: the grab failed ({grabbed})");
            return false;
        }
        let raw = self.select_raw_motion(true);
        // `moved`: the pointer goes home right away
        self.lock = Some(PointerLock { window: id, start: (root_x, root_y), warp: WarpDelta::new((win_x, win_y), home), raw, moved: true });
        self.hold_pointer();
        trace!("x11: pointer locked to window {} (XInput2 raw motion: {raw})", id.0);
        true
    }

    /// Puts a locked pointer back to its home point when it moved.
    fn hold_pointer(&mut self) {
        let Some(lock) = &mut self.lock else { return };
        if !std::mem::take(&mut lock.moved) {
            return;
        }
        let (id, (x, y)) = (lock.window, lock.warp.home());
        if let Some(i) = self.win_index(id) {
            // SAFETY: open display, our window. No source window: the
            // pointer moves from wherever it is.
            unsafe { (self.x.XWarpPointer)(self.display, 0, self.windows[i].window, 0, 0, 0, 0, x, y) };
            self.flush();
        }
    }

    /// Ends the pointer lock, if there is one: the pointer is free, back
    /// where it was, and the cursor shows. `by_system`: the app did not
    /// ask for it, so it is told.
    fn end_lock(&mut self, by_system: bool) {
        let Some(lock) = self.lock.take() else { return };
        if lock.raw {
            self.select_raw_motion(false);
        }
        // SAFETY: open display. First the grab (it holds the pointer in
        // the window), then the way back.
        unsafe {
            (self.x.XUngrabPointer)(self.display, CURRENT_TIME);
            (self.x.XWarpPointer)(self.display, 0, self.root, 0, 0, 0, 0, lock.start.0, lock.start.1);
        }
        self.flush();
        if by_system {
            self.events.push(Event::PointerLockChanged { window: lock.window, locked: false });
        }
        trace!("x11: pointer lock of window {} ended (by the system: {by_system})", lock.window.0);
    }

    /// An extension event: XInput2 raw motion while the pointer is
    /// locked, or a touch.
    ///
    /// SAFETY: `ev` is a `GenericEvent` that XNextEvent returned.
    unsafe fn on_generic_event(&mut self, ev: &mut XEvent) {
        let Some(Some(xi)) = &self.xi2 else { return };
        // SAFETY: a GenericEvent is an `XGenericEventCookie`.
        let cookie = unsafe { &mut ev.cookie };
        if cookie.extension != xi.opcode {
            return;
        }
        match cookie.evtype {
            XI_RAW_MOTION => {}
            // SAFETY: a touch event of XInput2.
            XI_TOUCH_BEGIN | XI_TOUCH_UPDATE | XI_TOUCH_END => return unsafe { self.on_touch(cookie) },
            _ => return,
        }
        // SAFETY: after XGetEventData says so, `data` points at the event
        // of its `evtype` (an `XIRawEvent`) until XFreeEventData. The mask
        // has `mask_len` bytes and `raw_values` one number per set bit.
        let delta = unsafe {
            if (self.x.XGetEventData)(self.display, cookie) == 0 {
                return;
            }
            let raw = &*(cookie.data as *const XIRawEvent);
            let mut delta = None;
            if raw.valuators.mask_len > 0 && !raw.valuators.mask.is_null() && !raw.raw_values.is_null() {
                let mask = std::slice::from_raw_parts(raw.valuators.mask, raw.valuators.mask_len as usize);
                let count: u32 = mask.iter().map(|b| b.count_ones()).sum();
                delta = xi_raw_delta(mask, std::slice::from_raw_parts(raw.raw_values, count as usize));
            }
            (self.x.XFreeEventData)(self.display, cookie);
            delta
        };
        if let (Some((dx, dy)), Some(lock)) = (delta, &mut self.lock)
            && lock.raw
        {
            lock.moved = true;
            super::push_event(&mut self.events, Event::PointerDelta { window: lock.window, dx, dy });
        }
    }

    /// An XInput2 touch event: a finger of a touch screen as
    /// `Event::Pointer`.
    ///
    /// SAFETY: `cookie` is a touch event of XInput2 that XNextEvent returned.
    unsafe fn on_touch(&mut self, cookie: &mut XGenericEventCookie) {
        // SAFETY: after XGetEventData says so, `data` points at an
        // `XIDeviceEvent` until XFreeEventData. Only plain values are kept.
        let (evtype, e) = unsafe {
            if (self.x.XGetEventData)(self.display, cookie) == 0 {
                return;
            }
            let e = &*(cookie.data as *const XIDeviceEvent);
            let values = (e.sourceid, e.detail, e.event, e.event_x, e.event_y, e.root_x, e.root_y, e.mods.effective, e.time);
            (self.x.XFreeEventData)(self.display, cookie);
            (cookie.evtype, values)
        };
        let (device, touch_id, xwin, x, y, root_x, root_y, state, time) = e;
        // a touchpad's touches: it moves the pointer anyway
        if !self.is_touch_screen(device) {
            return;
        }
        let Some(i) = self.windows.iter().position(|w| w.window == xwin) else { return };
        let window = self.windows[i].id;
        let mods = x_mods(state as c_uint);
        if evtype != XI_TOUCH_UPDATE {
            self.last_time = time;
        }
        if evtype == XI_TOUCH_BEGIN {
            self.close_popups_outside(i, root_x as i32, root_y as i32);
        }
        let s = self.scale;
        if let Some(event) = touch_event(&mut self.touches, window, evtype, touch_id as u32, x as f32 / s, y as f32 / s, mods) {
            push_move(&mut self.events, event);
        }
    }

    /// Sends `ImePreedit` for windows whose pre-edit callbacks ran.
    fn sync_preedits(&mut self) {
        for w in &mut self.windows {
            let change = w.xim.borrow_mut().take_change();
            if let Some((text, cursor)) = change {
                w.preedit.update(w.id, None, text, cursor, &mut self.events);
            }
        }
    }

    /// SAFETY: `ev` was filled by XNextEvent. Each union field is only read
    /// for the event type it belongs to.
    unsafe fn handle(&mut self, ev: &mut XEvent) {
        unsafe {
            let kind = ev.type_;
            if kind == MAPPING_NOTIFY {
                (self.x.XRefreshKeyboardMapping)(ev);
                return;
            }
            if kind == GENERIC_EVENT {
                self.on_generic_event(ev);
                return;
            }
            // ConfigureNotify has the window in another field.
            let xid = if kind == CONFIGURE_NOTIFY { ev.configure.window } else { ev.any.window };
            if matches!(kind, KEY_PRESS | KEY_RELEASE | BUTTON_PRESS | BUTTON_RELEASE | MOTION_NOTIFY) {
                let k = ev.key;
                self.last_time = k.time;
                self.last_root = (k.x_root, k.y_root);
                self.last_mods = x_mods(k.state);
            }
            // our drag owns the pointer and keys of its window
            if self.drag_out.is_some() && self.drag_event(ev) {
                return;
            }
            // a requestor took a chunk of data we send with INCR
            if kind == PROPERTY_NOTIFY && self.on_incr_property(&ev.property) {
                return;
            }
            if xid == self.helper {
                match kind {
                    SELECTION_REQUEST => self.on_selection_request(&ev.selection_request),
                    SELECTION_NOTIFY => self.on_selection_notify(&ev.selection),
                    SELECTION_CLEAR => self.on_selection_clear(&ev.selection_clear),
                    PROPERTY_NOTIFY => self.on_property_notify(&ev.property),
                    _ => {}
                }
                return;
            }
            let Some(i) = self.windows.iter().position(|w| w.window == xid) else { return };
            let window = self.windows[i].id;
            let s = self.scale;
            match kind {
                KEY_PRESS => self.on_key_press(i, &mut ev.key),
                KEY_RELEASE => {
                    let mut k = ev.key;
                    self.down[(k.detail & 0xff) as usize] = false;
                    let mut sym: KeySym = 0;
                    (self.x.XLookupString)(&mut k, ptr::null_mut(), 0, &mut sym, ptr::null_mut());
                    let base = (self.x.XLookupKeysym)(&mut k, 0);
                    let key = key_from_keysyms(sym as u32, base as u32, |_| None);
                    self.events.push(Event::Key { window, key, pressed: false, repeat: false, mods: x_mods(k.state) });
                }
                BUTTON_PRESS | BUTTON_RELEASE => {
                    let b = ev.key;
                    let pressed = kind == BUTTON_PRESS;
                    if x_button(b.detail).is_some() {
                        self.buttons = if pressed { self.buttons + 1 } else { self.buttons.saturating_sub(1) };
                    }
                    if pressed {
                        self.close_popups_outside(i, b.x_root, b.y_root);
                    }
                    let mods = x_mods(b.state);
                    if let Some(button) = x_button(b.detail) {
                        let (x, y) = (b.x as f32 / s, b.y as f32 / s);
                        self.events.push(Event::PointerButton { window, x, y, button, pressed, mods });
                    } else if let (true, Some((dx, dy))) = (pressed, x_wheel(b.detail)) {
                        // core wheel buttons are notches (no XInput2 smooth scrolling yet)
                        self.events.push(Event::Wheel { window, dx, dy, mods, source: WheelSource::Wheel });
                    }
                }
                MOTION_NOTIFY => {
                    let m = ev.key;
                    match &mut self.lock {
                        // Locked: no positions. Without XInput2 the
                        // motion is the difference of these events.
                        Some(lock) if lock.window == window => {
                            if !lock.raw
                                && let Some((dx, dy)) = lock.warp.motion(m.x, m.y)
                            {
                                lock.moved = true;
                                super::push_event(&mut self.events, Event::PointerDelta { window, dx: dx as f32 / s, dy: dy as f32 / s });
                            }
                        }
                        _ => super::push_event(&mut self.events, Event::PointerMoved { window, x: m.x as f32 / s, y: m.y as f32 / s }),
                    }
                }
                // (the grab of a lock may make crossing events: the pointer
                // did not really enter or leave)
                ENTER_NOTIFY if !self.pointer_locked(window) => {
                    let c = ev.crossing;
                    super::push_event(&mut self.events, Event::PointerMoved { window, x: c.x as f32 / s, y: c.y as f32 / s });
                }
                LEAVE_NOTIFY if !self.pointer_locked(window) => self.events.push(Event::PointerLeft { window }),
                FOCUS_IN | FOCUS_OUT => {
                    let focused = kind == FOCUS_IN;
                    if !focused && self.pointer_locked(window) {
                        self.end_lock(true);
                    }
                    let w = &mut self.windows[i];
                    w.focused = focused;
                    if !w.ic.is_null() {
                        if focused { (self.x.XSetICFocus)(w.ic) } else { (self.x.XUnsetICFocus)(w.ic) }
                    }
                    if !focused {
                        self.down = [false; 256];
                        w.preedit.clear(window, &mut self.events);
                    }
                    self.events.push(Event::Focused { window, focused });
                }
                EXPOSE => {
                    // `count` is the number of expose events still to come.
                    if ev.expose.count == 0 {
                        let w = &mut self.windows[i];
                        w.redraw = true;
                        w.presented = None;
                        w.clock.reset();
                    }
                }
                CONFIGURE_NOTIFY => {
                    let c = ev.configure;
                    let px = (c.width.max(1) as u32, c.height.max(1) as u32);
                    if px != self.windows[i].px {
                        if let Some(lock) = self.lock.as_mut().filter(|l| l.window == window) {
                            // the middle of the window is elsewhere now
                            lock.warp.set_home((px.0 as i32 / 2, px.1 as i32 / 2));
                            lock.moved = true;
                        }
                        let w = &mut self.windows[i];
                        w.px = px;
                        w.redraw = true;
                        w.presented = None;
                        w.clock.reset();
                        let (width, height) = self.logical(&self.windows[i]);
                        trace!("x11: window {} resized to {}x{} px", window.0, px.0, px.1);
                        self.events.push(Event::Resized { window, width, height, scale: s });
                    }
                }
                MAP_NOTIFY | UNMAP_NOTIFY => {
                    self.windows[i].mapped = kind == MAP_NOTIFY;
                    self.tell_shown(i);
                }
                VISIBILITY_NOTIFY => {
                    self.windows[i].obscured = ev.visibility.state == VISIBILITY_FULLY_OBSCURED;
                    self.tell_shown(i);
                }
                CLIENT_MESSAGE => {
                    let c = ev.client;
                    if self.on_dnd_message(xid, &c) {
                        return;
                    }
                    if c.message_type == self.wm_protocols && c.data[0] as Atom == self.wm_delete_window {
                        self.events.push(Event::CloseRequested { window });
                    }
                }
                _ => {}
            }
        }
    }

    /// SAFETY: `k` is the key event of a KeyPress that XNextEvent returned.
    unsafe fn on_key_press(&mut self, i: usize, k: &mut XKeyEvent) {
        let window = self.windows[i].id;
        let ic = self.windows[i].ic;
        let mods = x_mods(k.state);
        let mut buf = [0u8; 128];
        let mut sym: KeySym = 0;
        // SAFETY: the buffer is as long as we say. `ic` is a live input
        // context of this window (or null: then we use XLookupString).
        let text = unsafe {
            if !ic.is_null() {
                let mut status: c_int = 0;
                let n = (self.x.Xutf8LookupString)(ic, k, buf.as_mut_ptr().cast(), buf.len() as c_int, &mut sym, &mut status);
                // Status 2 = text, 4 = text and keysym, -1 = buffer too small.
                let has_text = (status == 2 || status == 4) && n > 0;
                has_text.then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
            } else {
                let n = (self.x.XLookupString)(k, buf.as_mut_ptr().cast(), buf.len() as c_int, &mut sym, ptr::null_mut());
                // Without an input method the bytes are Latin-1.
                (n > 0).then(|| buf[..n as usize].iter().map(|&b| b as char).collect::<String>())
            }
        };
        // Keycode 0 is a made-up event from the input method: text only.
        if k.detail != 0 {
            let code = (k.detail & 0xff) as usize;
            let repeat = std::mem::replace(&mut self.down[code], true);
            // SAFETY: `k` is a valid key event.
            let base = unsafe { (self.x.XLookupKeysym)(k, 0) };
            let key = key_from_keysyms(sym as u32, base as u32, |_| None);
            self.events.push(Event::Key { window, key, pressed: true, repeat, mods });
        }
        // Ctrl/Alt/Logo combinations are shortcuts, not text.
        if let Some(text) = text
            && is_text(&text)
            && !(mods.ctrl || mods.alt || mods.logo)
        {
            // Through the pre-edit, so a shown pre-edit is cleared before
            // the commit and shown again after it if the IM still has one.
            let w = &mut self.windows[i];
            let (preedit, cursor) = w.xim.borrow().current();
            w.preedit.update(window, Some(text), preedit, cursor, &mut self.events);
        }
    }

    /// Makes a new input context for window `i` (after `ime_allowed`
    /// changed) and keeps its focus.
    fn recreate_ic(&mut self, i: usize) {
        let w = &self.windows[i];
        let (ic, style) = self.create_ic(w.window, w.ime_allowed, &w.xim, w.spot);
        let w = &mut self.windows[i];
        // SAFETY: the old IC belongs to this window and is not used again.
        // The new one is live (or null).
        unsafe {
            if !w.ic.is_null() {
                (self.x.XDestroyIC)(w.ic);
            }
            if !ic.is_null() && w.focused {
                (self.x.XSetICFocus)(ic);
            }
        }
        (w.ic, w.ic_style) = (ic, style);
        w.xim.borrow_mut().reset();
        self.sync_preedits();
    }

    /// The app kept the pre-edit as typed text: the input method forgets
    /// it (`XmbResetIC`; the text it gives back is the app's already).
    fn reset_ime(&mut self, id: WindowId) {
        let Some(i) = self.win_index(id) else { return };
        let w = &mut self.windows[i];
        w.preedit.reset();
        if w.ic.is_null() {
            return;
        }
        // SAFETY: a live IC of this window; the string it returns is ours to free.
        unsafe {
            let rest = (self.x.XmbResetIC)(w.ic);
            if !rest.is_null() {
                (self.x.XFree)(rest.cast());
            }
        }
        w.xim.borrow_mut().reset();
        // (the pre-edit is gone already: nothing is sent)
        self.sync_preedits();
        self.flush();
    }

    fn set_ime_allowed(&mut self, id: WindowId, allowed: bool) {
        let Some(i) = self.win_index(id) else { return };
        if self.windows[i].ime_allowed != allowed {
            self.windows[i].ime_allowed = allowed;
            self.recreate_ic(i);
            self.flush();
        }
    }

    fn set_ime_cursor_area(&mut self, id: WindowId, x: f32, y: f32, height: f32) {
        let Some(i) = self.win_index(id) else { return };
        // The spot is where the text baseline starts: below the caret.
        let px = |v: f32| (v * self.scale).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        let spot = (px(x), px(y + height));
        if self.windows[i].spot != spot {
            self.windows[i].spot = spot;
            self.set_spot(self.windows[i].ic, self.windows[i].ic_style, spot);
            self.flush();
        }
    }

    /// Queues due `RedrawRequested` events. Returns how long to wait for
    /// the next one that is not due yet.
    fn collect_redraws(&mut self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        for w in &mut self.windows {
            if !w.redraw {
                continue;
            }
            let due = w.presented.map_or(now, |t| t + FRAME_INTERVAL);
            if due <= now {
                w.redraw = false;
                self.events.push(Event::RedrawRequested { window: w.id });
            } else {
                let wait = due - now;
                next = Some(next.map_or(wait, |n| n.min(wait)));
            }
        }
        next
    }

    /// The frame interval of the screen, from RandR (60 Hz without it):
    /// the first interval of a window's frame clock, and the timer's when
    /// the server does not tell the screen's frames.
    fn refresh_interval(&self) -> Duration {
        let Some(r) = &self.xrandr else { return DEFAULT_FRAME_INTERVAL };
        // SAFETY: open display and its root window; the configuration is
        // freed here.
        unsafe {
            let config = (r.XRRGetScreenInfo)(self.display, self.root);
            if config.is_null() {
                return DEFAULT_FRAME_INTERVAL;
            }
            let hz = (r.XRRConfigCurrentRate)(config);
            (r.XRRFreeScreenConfigInfo)(config);
            frame_interval(hz.max(0) as u32)
        }
    }

    /// Window `i` showed a frame: its clock waits for the screen's next
    /// frame. The server is asked for it now, so the clock is free again
    /// one frame later even if the app asks for nothing until then (the
    /// first frame after a pause must not wait).
    fn frame_shown(&mut self, i: usize) {
        let w = &mut self.windows[i];
        w.clock.presented(Instant::now());
        if let (Some(present), Some(frames)) = (&self.present, &mut w.frames) {
            present.ask(frames);
        }
    }

    /// Queues the frame events that are due: the screen's frames that the
    /// server told, and the ones a timer owes.
    fn collect_frames(&mut self, now: Instant) {
        for w in &mut self.windows {
            let mut time = None;
            if let (Some(present), Some(frames)) = (&self.present, &mut w.frames)
                && let Some(f) = present.poll(frames)
            {
                w.clock.feedback(f.time.unwrap_or(now), Some(f.interval.unwrap_or(w.clock.interval())), Some(f.msc));
                time = w.clock.display_frame(now);
            }
            if let Some(time) = time.or_else(|| w.clock.poll(now)) {
                self.events.push(Event::Frame { window: w.id, time });
            }
        }
    }

    /// Where a popup goes (root coordinates, device pixels).
    fn popup_position(&self, popup: &crate::Popup, px: (u32, u32)) -> Result<(i32, i32), Error> {
        let parent = self.win_index(popup.parent).ok_or_else(|| Error(format!("popup: the parent window {} is closed", popup.parent.0)))?;
        let (mut ox, mut oy, mut child) = (0 as c_int, 0 as c_int, 0 as XID);
        // SAFETY: open display, live windows, valid out pointers.
        unsafe { (self.x.XTranslateCoordinates)(self.display, self.windows[parent].window, self.root, 0, 0, &mut ox, &mut oy, &mut child) };
        let s = self.scale;
        let (x, y, w, h) = popup.anchor;
        let px_of = |v: f32| (v * s).round() as i32;
        let anchor = (ox + px_of(x as f32), oy + px_of(y as f32), px_of(w as f32), px_of(h as f32));
        let monitors = self.monitors();
        let area = popup::monitor_for(&monitors, anchor).unwrap_or(monitors[0]);
        Ok(popup::place_popup(anchor, (px.0 as i32, px.1 as i32), area))
    }

    /// Can a window let what is behind it through now? It needs the 32 bit
    /// visual (its pixels carry alpha) and a compositing manager that
    /// reads it: the owner of the `_NET_WM_CM_S<screen>` selection.
    fn transparent_now(&self) -> bool {
        if self.depth != 32 {
            return false;
        }
        let name = format!("_NET_WM_CM_S{}", self.screen);
        // SAFETY: open display, an atom of this display.
        let owner = unsafe { (self.x.XGetSelectionOwner)(self.display, self.atom(&name)) };
        trace!("x11: compositing manager: {}", if owner != 0 { "yes" } else { "no (windows cannot be transparent)" });
        owner != 0
    }

    /// Grabs the pointer and keyboard for a popup. The window must be
    /// mapped; the server may need a moment for that, so try a few times.
    fn grab_popup(&self, window: XID) {
        let mask = (BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK | ENTER_WINDOW_MASK | LEAVE_WINDOW_MASK) as c_uint;
        for _ in 0..20 {
            // SAFETY: open display, our window.
            let g = unsafe {
                (self.x.XSync)(self.display, 0);
                (self.x.XGrabPointer)(self.display, window, 1, mask, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, 0, 0, CURRENT_TIME)
            };
            if g == GRAB_SUCCESS {
                // SAFETY: as above.
                unsafe { (self.x.XGrabKeyboard)(self.display, window, 1, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, CURRENT_TIME) };
                self.flush();
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        trace!("x11: popup grab failed");
    }

    /// A press at root (x, y), reported to window `i`: the popups it is not
    /// in get `CloseRequested` (see `popup::popups_to_close`).
    fn close_popups_outside(&mut self, i: usize, rx: i32, ry: i32) {
        let popups: Vec<(WindowId, WindowId)> = self.windows.iter().filter_map(|w| Some((w.id, w.popup_parent?))).collect();
        if popups.is_empty() {
            return;
        }
        let holds = |w: &XWin| {
            let (mut x, mut y, mut child) = (0 as c_int, 0 as c_int, 0 as XID);
            // SAFETY: open display, live windows, valid out pointers.
            unsafe { (self.x.XTranslateCoordinates)(self.display, self.root, w.window, rx, ry, &mut x, &mut y, &mut child) };
            x >= 0 && y >= 0 && (x as u32) < w.px.0 && (y as u32) < w.px.1
        };
        // The newest popup that holds the point (popups lie over their
        // parents), else the window that got the press if it holds it (a
        // grab sends presses anywhere on the screen to the popup).
        let pressed = self.windows.iter().rev().find(|w| w.popup_parent.is_some() && holds(w)).map(|w| w.id);
        let pressed = pressed.or_else(|| holds(&self.windows[i]).then_some(self.windows[i].id));
        for window in popup::popups_to_close(&popups, pressed) {
            self.events.push(Event::CloseRequested { window });
        }
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<(), Error> {
        let px = crate::physical_size(desc.width.max(1), desc.height.max(1), self.scale);
        let at = match &desc.popup {
            Some(p) => Some(self.popup_position(p, px)?),
            None => None,
        };
        let parent = desc.popup.and_then(|p| self.win_index(p.parent)).map(|i| self.windows[i].window);
        let window_type = at.map(|_| (self.atom("_NET_WM_WINDOW_TYPE"), self.atom("_NET_WM_WINDOW_TYPE_POPUP_MENU")));
        let title = cstring(&desc.title);
        let app_id = cstring(&desc.app_id);
        // SAFETY: the display is open. All pointers passed below point at
        // locals that live across the call; Xlib copies what it keeps.
        unsafe {
            let mut attrs: XSetWindowAttributes = std::mem::zeroed();
            attrs.border_pixel = 0;
            attrs.bit_gravity = NORTH_WEST_GRAVITY;
            attrs.colormap = self.colormap;
            attrs.event_mask = KEY_PRESS_MASK
                | KEY_RELEASE_MASK
                | BUTTON_PRESS_MASK
                | BUTTON_RELEASE_MASK
                | ENTER_WINDOW_MASK
                | LEAVE_WINDOW_MASK
                | POINTER_MOTION_MASK
                | EXPOSURE_MASK
                | VISIBILITY_CHANGE_MASK
                | STRUCTURE_NOTIFY_MASK
                | FOCUS_CHANGE_MASK;
            let mut mask = CW_BORDER_PIXEL | CW_BIT_GRAVITY | CW_EVENT_MASK;
            if self.colormap != 0 {
                mask |= CW_COLORMAP;
            }
            if at.is_some() {
                attrs.override_redirect = 1;
                mask |= CW_OVERRIDE_REDIRECT;
            }
            // a place asked for (a window opened again where it was)
            let placed = desc.position.filter(|_| at.is_none());
            let (x, y) = at.or(placed).unwrap_or((0, 0));
            let window = (self.x.XCreateWindow)(
                self.display,
                self.root,
                x,
                y,
                px.0,
                px.1,
                0,
                self.depth,
                INPUT_OUTPUT,
                self.visual,
                mask,
                &mut attrs,
            );
            if window == 0 {
                return Err(Error("XCreateWindow failed".into()));
            }
            self.set_title(window, &title);
            let mut class = XClassHint { res_name: app_id.as_ptr() as *mut c_char, res_class: app_id.as_ptr() as *mut c_char };
            (self.x.XSetClassHint)(self.display, window, &mut class);
            let mut delete = self.wm_delete_window;
            (self.x.XSetWMProtocols)(self.display, window, &mut delete, 1);
            if !desc.resizable || placed.is_some() || desc.min_size.is_some() {
                let mut hints = XSizeHints::default();
                if !desc.resizable {
                    let (w, h) = (px.0 as c_int, px.1 as c_int);
                    hints.flags |= P_MIN_SIZE | P_MAX_SIZE;
                    (hints.min_width, hints.min_height, hints.max_width, hints.max_height) = (w, h, w, h);
                } else if let Some((w, h)) = desc.min_size {
                    let (w, h) = crate::physical_size(w, h, self.scale);
                    hints.flags |= P_MIN_SIZE;
                    (hints.min_width, hints.min_height) = (w as c_int, h as c_int);
                }
                if let Some((x, y)) = placed {
                    // the user's place, for the window itself (not its frame):
                    // what `position` reads back
                    hints.flags |= US_POSITION | P_WIN_GRAVITY;
                    (hints.x, hints.y, hints.win_gravity) = (x, y, STATIC_GRAVITY);
                }
                (self.x.XSetWMNormalHints)(self.display, window, &mut hints);
            }
            if let (Some(parent), Some((kind, popup_menu))) = (parent, window_type) {
                let menu = popup_menu as c_long;
                (self.x.XChangeProperty)(self.display, window, kind, XA_ATOM, 32, PROP_MODE_REPLACE, (&menu as *const c_long).cast(), 1);
                let p = parent as c_long;
                let transient = self.atom("WM_TRANSIENT_FOR");
                (self.x.XChangeProperty)(self.display, window, transient, XA_WINDOW, 32, PROP_MODE_REPLACE, (&p as *const c_long).cast(), 1);
            } else {
                self.set_dnd_aware(window);
            }
            if !desc.decorations && at.is_none() {
                // _MOTIF_WM_HINTS: flags = decorations, decorations = none
                let hints: [c_long; 5] = [2, 0, 0, 0, 0];
                let motif = self.atom("_MOTIF_WM_HINTS");
                (self.x.XChangeProperty)(self.display, window, motif, motif, 32, PROP_MODE_REPLACE, hints.as_ptr().cast(), 5);
            }
            let gc = (self.x.XCreateGC)(self.display, window, 0, ptr::null_mut());
            let xim = SharedPreedit::default();
            let (ic, ic_style) = self.create_ic(window, false, &xim, (0, 0));
            (self.x.XMapWindow)(self.display, window);
            self.select_touch(window);
            (self.x.XFlush)(self.display);
            trace!("x11: window {} created, {}x{} px, scale {}, input style: {ic_style:#x}", id.0, px.0, px.1, self.scale);
            let frames = self.present.as_ref().and_then(|p| p.watch(window));
            self.windows.push(XWin {
                id,
                window,
                gc,
                ic,
                ic_style,
                xim,
                preedit: Preedit::default(),
                ime_allowed: false,
                spot: (0, 0),
                focused: false,
                px,
                redraw: true,
                presented: None,
                shown: None,
                clock: DisplayClock::new(self.refresh_interval(), if frames.is_some() { FrameSource::Display } else { FrameSource::Timer }),
                frames,
                popup_parent: desc.popup.map(|p| p.parent),
                grab: desc.popup.is_some_and(|p| p.grab),
                accept: None,
                resizable: desc.resizable,
                visible: true,
                fullscreen: false,
                maximized: false,
                mapped: false,
                obscured: false,
                told_shown: true,
                transparent: desc.transparent && self.transparent_now(),
            });
            if desc.popup.is_some_and(|p| p.grab) {
                self.grab_popup(window);
            }
        }
        let (width, height) = (logical_size(px.0, self.scale), logical_size(px.1, self.scale));
        self.events.push(Event::Resized { window: id, width, height, scale: self.scale });
        Ok(())
    }

    /// An EWMH request to the window manager about `window`
    /// (`_NET_WM_STATE`, `_NET_ACTIVE_WINDOW`).
    fn wm_request(&self, window: XID, message: &str, data: [c_long; 5]) {
        let mut ev = XEvent { pad: [0; 24] };
        ev.client = XClientMessageEvent {
            any: XAnyEvent { type_: CLIENT_MESSAGE, serial: 0, send_event: 1, display: self.display, window },
            message_type: self.atom(message),
            format: 32,
            data,
        };
        // SAFETY: open display, a complete event, the root window.
        unsafe { (self.x.XSendEvent)(self.display, self.root, 0, SUBSTRUCTURE_NOTIFY_MASK | SUBSTRUCTURE_REDIRECT_MASK, &mut ev) };
        self.flush();
    }

    fn set_title(&self, window: XID, title: &CStr) {
        // SAFETY: open display, live window, valid C string. The property
        // data is `len` bytes of format 8.
        unsafe {
            (self.x.XStoreName)(self.display, window, title.as_ptr());
            let bytes = title.to_bytes();
            (self.x.XChangeProperty)(
                self.display,
                window,
                self.net_wm_name,
                self.utf8_string,
                8,
                PROP_MODE_REPLACE,
                bytes.as_ptr(),
                bytes.len() as c_int,
            );
        }
    }

    fn destroy_window(&mut self, id: WindowId) {
        let Some(i) = self.win_index(id) else { return };
        if self.pointer_locked(id) {
            // nobody is left to tell
            self.end_lock(false);
        }
        let mut w = self.windows.remove(i);
        self.touches.forget_window(id);
        if let (Some(present), Some(frames)) = (&self.present, w.frames.take()) {
            present.unwatch(frames);
        }
        self.forget_dnd(id);
        if w.grab {
            // SAFETY: open display.
            unsafe {
                (self.x.XUngrabPointer)(self.display, CURRENT_TIME);
                (self.x.XUngrabKeyboard)(self.display, CURRENT_TIME);
            }
            // a parent menu that grabbed before takes the grab back
            if let Some(p) = self.windows.iter().rev().find(|w| w.grab) {
                self.grab_popup(p.window);
            }
        }
        // SAFETY: these objects belong to the window and are not used again.
        unsafe {
            if !w.ic.is_null() {
                (self.x.XDestroyIC)(w.ic);
            }
            (self.x.XFreeGC)(self.display, w.gc);
            (self.x.XDestroyWindow)(self.display, w.window);
            (self.x.XFlush)(self.display);
        }
        trace!("x11: window {} destroyed", id.0);
    }

    /// `damage`: the boxes that differ from the last frame of this window;
    /// `None`: everything.
    fn present(&mut self, id: WindowId, pixels: &[u32], width: u32, height: u32, stride: u32, damage: Option<&[DamageRect]>) -> Result<(), Error> {
        let i = self.win_index(id).ok_or_else(|| Error("present: the window is closed".into()))?;
        let (window, gc) = (self.windows[i].window, self.windows[i].gc);
        // The server keeps the window's pixels until it is resized or
        // uncovered (an Expose event): `presented` is `None` then, and the
        // whole frame goes. Else only the boxes that changed.
        let whole = [DamageRect { x: 0, y: 0, width, height }];
        let kept = self.windows[i].presented.is_some() && self.windows[i].shown == Some((width, height));
        let boxes = damage.filter(|_| kept).unwrap_or(&whole);
        self.put_boxes(window, gc, pixels, width, height, stride, boxes).map_err(|e| Error(format!("present: {e}")))?;
        self.windows[i].shown = Some((width, height));
        self.windows[i].presented = Some(Instant::now());
        self.frame_shown(i);
        trace!("x11: present {}x{} on window {}", width, height, id.0);
        Ok(())
    }

    fn cursor(&mut self, icon: CursorIcon) -> XID {
        if let Some(&(_, c)) = self.cursors.iter().find(|(i, _)| *i == icon) {
            return c;
        }
        // SAFETY: open display; any glyph number is accepted.
        let c = unsafe { (self.x.XCreateFontCursor)(self.display, cursor_glyph(icon)) };
        self.cursors.push((icon, c));
        c
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        // Windows hold an `Rc` to us, so none is left by now. Be safe anyway.
        while let Some(w) = self.windows.last() {
            let id = w.id;
            self.destroy_window(id);
        }
        // SAFETY: each object is freed once, the display is closed last.
        // The library is a field and is unloaded after this function.
        unsafe {
            for &(_, c) in &self.cursors {
                (self.x.XFreeCursor)(self.display, c);
            }
            if self.blank_cursor != 0 {
                (self.x.XFreeCursor)(self.display, self.blank_cursor);
            }
            if !self.im.is_null() {
                (self.x.XCloseIM)(self.im);
            }
            (self.x.XDestroyWindow)(self.display, self.helper);
            if self.colormap != 0 {
                (self.x.XFreeColormap)(self.display, self.colormap);
            }
            (self.x.XCloseDisplay)(self.display);
        }
    }
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// libXrandr, when the server has RandR 1.5 (`XRRGetMonitors`). A call
/// for an extension the server lacks would be an X error, which ends the
/// process, so the version is checked first.
fn load_xrandr(display: *mut Display) -> Option<Xrandr> {
    let r = Xrandr::load(&["libXrandr.so.2", "libXrandr.so"]).ok()?;
    let (mut a, mut b) = (0 as c_int, 0 as c_int);
    // SAFETY: open display, valid out pointers.
    let ok = unsafe { (r.XRRQueryExtension)(display, &mut a, &mut b) != 0 && (r.XRRQueryVersion)(display, &mut a, &mut b) != 0 };
    (ok && (a, b) >= (1, 5)).then_some(r)
}

/// An XInput2 touch event (`evtype`, the touch id, the position in
/// logical pixels) as a pointer event of a finger.
fn touch_event(touches: &mut Touches, window: WindowId, evtype: c_int, id: u32, x: f32, y: f32, mods: Modifiers) -> Option<Event> {
    match evtype {
        XI_TOUCH_BEGIN => Some(touches.down(window, id, PointerKind::Touch, MouseButton::Left, x, y, mods)),
        XI_TOUCH_UPDATE => touches.moved(id, x, y, mods),
        XI_TOUCH_END => touches.up(id, Some((x, y)), false, mods),
        _ => None,
    }
}

/// libXi, when the server has XInput 2. Version 2.2 is asked for: from
/// 2.1 on raw events come while a pointer grab is active, whoever holds
/// it, and 2.2 has touch events. The server answers with the version it
/// will speak (2.1 still gives raw motion, but no touches).
fn load_xi2(x: &Xlib, display: *mut Display) -> Option<Xi2> {
    let (mut opcode, mut event, mut error) = (0 as c_int, 0 as c_int, 0 as c_int);
    // SAFETY: open display, valid C string and out pointers.
    if unsafe { (x.XQueryExtension)(display, c"XInputExtension".as_ptr(), &mut opcode, &mut event, &mut error) } == 0 {
        return None;
    }
    let lib = Xi::load(&["libXi.so.6", "libXi.so"]).ok()?;
    let (mut major, mut minor) = (2 as c_int, 2 as c_int);
    // SAFETY: open display, valid in-out pointers. 0 is `Success`.
    let ok = unsafe { (lib.XIQueryVersion)(display, &mut major, &mut minor) } == 0;
    let touch = (major, minor) >= (2, 2);
    trace!("x11: XInput {major}.{minor} (usable: {}, touch: {touch})", ok && major >= 2);
    (ok && major >= 2).then_some(Xi2 { lib, opcode, touch })
}

/// libXext, when the server has SHAPE 1.1 (input shapes).
fn load_xext(display: *mut Display) -> Option<Xext> {
    let e = Xext::load(&["libXext.so.6", "libXext.so"]).ok()?;
    let (mut a, mut b) = (0 as c_int, 0 as c_int);
    // SAFETY: open display, valid out pointers.
    let ok = unsafe { (e.XShapeQueryExtension)(display, &mut a, &mut b) != 0 && (e.XShapeQueryVersion)(display, &mut a, &mut b) != 0 };
    (ok && (a, b) >= (1, 1)).then_some(e)
}

// ---------------------------------------------------------------------------
// Backend and window objects
// ---------------------------------------------------------------------------

pub struct X11Backend {
    conn: Rc<RefCell<Conn>>,
    wake: Arc<WakeFd>,
    /// The desktop's dark mode and accent color (asked for on demand).
    appearance: Watcher,
}

impl X11Backend {
    pub fn connect() -> Result<X11Backend, Error> {
        let x = Xlib::load(&["libX11.so.6", "libX11.so"])?;
        let wake = WakeFd::new()?;
        // SAFETY: plain Xlib setup calls on a display we just opened. Every
        // result that can be null/0 is checked or allowed to be so.
        unsafe {
            // Text input needs the user's locale. Rust itself does not care.
            setlocale(LC_CTYPE, c"".as_ptr());
            (x.XSetLocaleModifiers)(c"".as_ptr());
            let display = (x.XOpenDisplay)(ptr::null());
            if display.is_null() {
                let name = std::env::var("DISPLAY").unwrap_or_default();
                return Err(Error(format!("cannot open the X display {name:?}")));
            }
            // Xlib's default handler ends the process on any protocol
            // error. Ours logs the error and goes on (see `on_x_error`).
            (x.XSetErrorHandler)(Some(on_x_error));
            let screen = (x.XDefaultScreen)(display);
            let root = (x.XRootWindow)(display, screen);
            // Prefer a 32-bit visual: it keeps the alpha channel.
            let mut info: XVisualInfo = std::mem::zeroed();
            let (visual, depth, colormap) = if (x.XMatchVisualInfo)(display, screen, 32, TRUE_COLOR, &mut info) != 0 {
                (info.visual, 32, (x.XCreateColormap)(display, root, info.visual, ALLOC_NONE))
            } else {
                ((x.XDefaultVisual)(display, screen), (x.XDefaultDepth)(display, screen), 0)
            };
            if depth != 24 && depth != 32 {
                (x.XCloseDisplay)(display);
                return Err(Error(format!("the X display has depth {depth}; only 24 and 32 are supported")));
            }
            let atom = |name: &CStr| (x.XInternAtom)(display, name.as_ptr(), 0);
            let resources = (x.XResourceManagerString)(display);
            let resources = (!resources.is_null()).then(|| CStr::from_ptr(resources).to_string_lossy().into_owned());
            let scale = pick_scale(rf_util::env::text("RF_SCALE").as_deref(), resources.as_deref());
            let subpixel = resources.as_deref().map(parse_xft_rgba).unwrap_or_default();
            // With this, a held key sends presses only (no fake releases).
            let mut supported: c_int = 0;
            (x.XkbSetDetectableAutoRepeat)(display, 1, &mut supported);
            let im = (x.XOpenIM)(display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            let im_styles = query_styles(&x, im);
            trace!("x11: connected (depth {depth}, scale {scale}, input method: {}, styles {im_styles:x?})", !im.is_null());
            // An invisible window for the clipboard. It only needs
            // PropertyNotify (for INCR); selection events always arrive.
            let mut attrs: XSetWindowAttributes = std::mem::zeroed();
            attrs.event_mask = PROPERTY_CHANGE_MASK;
            let helper =
                (x.XCreateWindow)(display, root, 0, 0, 1, 1, 0, 0, INPUT_ONLY, ptr::null_mut(), CW_EVENT_MASK, &mut attrs);
            let atoms = Atoms {
                clipboard: atom(c"CLIPBOARD"),
                primary: atom(c"PRIMARY"),
                targets: atom(c"TARGETS"),
                incr: atom(c"INCR"),
                property: atom(c"RF_PLATFORM_CLIPBOARD"),
                utf8_string: atom(c"UTF8_STRING"),
            };
            let dnd = DndAtoms::from_list(DndAtoms::NAMES.map(|n| {
                let name = CString::new(n).unwrap_or_default();
                atom(&name)
            }));
            // In 4-byte units. Leave room for the request header.
            let max_request = match (x.XExtendedMaxRequestSize)(display) {
                0 => (x.XMaxRequestSize)(display),
                n => n,
            };
            let max_property_bytes = (max_request.max(0) as usize * 4).saturating_sub(64);
            let (xrandr, xext) = (load_xrandr(display), load_xext(display));
            let present = if super::timer_clock_forced() { Err("RF_FRAME_CLOCK=timer".to_string()) } else { present::Present::open(display) };
            if let Err(e) = &present {
                trace!("x11: frames are paced by a timer ({e})");
            }
            let present = present.ok();
            trace!("x11: RandR monitors: {}, SHAPE input: {}", xrandr.is_some(), xext.is_some());
            let conn = Conn {
                display,
                root,
                visual,
                depth,
                colormap,
                wm_protocols: atom(c"WM_PROTOCOLS"),
                wm_delete_window: atom(c"WM_DELETE_WINDOW"),
                net_wm_name: atom(c"_NET_WM_NAME"),
                utf8_string: atom(c"UTF8_STRING"),
                im,
                im_styles,
                helper,
                atoms,
                owned: owned_none(),
                transfers: Transfers::default(),
                atom_ids: RefCell::default(),
                atom_names: RefCell::default(),
                dnd,
                drop_in: None,
                drag_out: None,
                buttons: 0,
                screen,
                incr_chunk: max_property_bytes.min(INCR_CHUNK),
                last_time: 0,
                last_root: (0, 0),
                last_mods: Modifiers::default(),
                xrandr,
                present,
                xext,
                scale,
                subpixel,
                windows: Vec::new(),
                events: Vec::new(),
                cursors: Vec::new(),
                blank_cursor: 0,
                xi2: None,
                touches: Touches::default(),
                touch_devices: HashMap::new(),
                lock: None,
                down: [false; 256],
                wake: wake.clone(),
                life: super::linux_life::SystemWatch::new(),
                x,
            };
            let appearance = Watcher::new(wake.clone());
            Ok(X11Backend { conn: Rc::new(RefCell::new(conn)), wake, appearance })
        }
    }
}

impl BackendImpl for X11Backend {
    fn kind(&self) -> Backend {
        Backend::X11
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        self.conn.borrow_mut().create_window(id, desc)?;
        Ok(Box::new(X11Window { conn: self.conn.clone(), id }))
    }

    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        let deadline = timeout.map(|t| Instant::now() + t);
        let mut conn = self.conn.borrow_mut();
        let mut woken = false;
        loop {
            if self.appearance.take_changed() {
                // dark mode or the accent color changed: draw again
                for w in &mut conn.windows {
                    w.redraw = true;
                    w.presented = None;
                }
            }
            conn.pump();
            let now = Instant::now();
            conn.expire_transfer(now);
            conn.expire_drag(now);
            let next_redraw = conn.collect_redraws(now);
            conn.collect_frames(now);
            if !conn.events.is_empty() || woken {
                break;
            }
            let mut wait = deadline.map(|d| d.saturating_duration_since(now));
            // `pump` already looked at the socket, so a zero timeout ends here.
            if wait.is_some_and(|w| w.is_zero()) {
                break;
            }
            let paste = conn.transfer_deadline().map(|d| d.saturating_duration_since(now));
            let drag = conn.drag_deadline().map(|d| d.saturating_duration_since(now));
            let frame = conn.windows.iter().filter_map(|w| w.clock.deadline()).min().map(|d| d.saturating_duration_since(now));
            for r in [next_redraw, paste, drag, frame].into_iter().flatten() {
                wait = Some(wait.map_or(r, |w| w.min(r)));
            }
            conn.flush();
            // SAFETY: the display is open.
            let fd = unsafe { (conn.x.XConnectionNumber)(conn.display) };
            let mut fds = vec![PollFd { fd, events: POLLIN, revents: 0 }, PollFd { fd: conn.wake.raw(), events: POLLIN, revents: 0 }];
            conn.life.add_fds(&mut fds);
            poll_fds(&mut fds, wait);
            if fds[1].revents & POLLIN != 0 {
                conn.wake.drain();
                woken = true;
            }
            let conn = &mut *conn;
            conn.life.take(&fds, &mut conn.events);
        }
        std::mem::take(&mut conn.events)
    }

    fn inject(&mut self, event: Event) {
        self.conn.borrow_mut().events.push(event);
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        self.wake.clone()
    }

    fn monitors(&self) -> Vec<Monitor> {
        self.conn.borrow().monitor_list()
    }

    fn online(&self) -> bool {
        self.conn.borrow().life.online()
    }

    fn appearance(&self) -> crate::Appearance {
        self.appearance.get()
    }
}

struct X11Window {
    conn: Rc<RefCell<Conn>>,
    id: WindowId,
}

impl WindowImpl for X11Window {
    fn id(&self) -> WindowId {
        self.id
    }

    fn subpixel(&self) -> Subpixel {
        self.conn.borrow().subpixel
    }

    fn transparent(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].transparent)
    }

    fn size(&self) -> (u32, u32, f32) {
        let conn = self.conn.borrow();
        match conn.win_index(self.id) {
            Some(i) => {
                let (w, h) = conn.logical(&conn.windows[i]);
                (w, h, conn.scale)
            }
            None => (1, 1, conn.scale),
        }
    }

    fn set_title(&mut self, title: &str) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id) {
            conn.set_title(conn.windows[i].window, &cstring(title));
            conn.flush();
        }
    }

    fn set_size(&mut self, width: u32, height: u32) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id) {
            let px = crate::physical_size(width, height, conn.scale);
            // SAFETY: open display, live window. The size comes back as ConfigureNotify.
            unsafe { (conn.x.XResizeWindow)(conn.display, conn.windows[i].window, px.0, px.1) };
            conn.flush();
        }
    }

    fn set_min_size(&mut self, size: Option<(u32, u32)>) {
        let conn = self.conn.borrow();
        let Some(i) = conn.win_index(self.id).filter(|i| conn.windows[*i].resizable) else { return };
        let mut hints = XSizeHints::default();
        if let Some((w, h)) = size {
            let (w, h) = crate::physical_size(w, h, conn.scale);
            hints.flags = P_MIN_SIZE;
            (hints.min_width, hints.min_height) = (w as c_int, h as c_int);
        }
        // SAFETY: open display, live window, the hints live across the call.
        unsafe { (conn.x.XSetWMNormalHints)(conn.display, conn.windows[i].window, &mut hints) };
        conn.flush();
    }

    fn set_position(&mut self, x: i32, y: i32) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id) {
            // SAFETY: open display, live window.
            unsafe { (conn.x.XMoveWindow)(conn.display, conn.windows[i].window, x, y) };
            conn.flush();
        }
    }

    fn set_visible(&mut self, visible: bool) {
        let mut conn = self.conn.borrow_mut();
        let Some(i) = conn.win_index(self.id) else { return };
        if conn.windows[i].visible == visible {
            return;
        }
        conn.windows[i].visible = visible;
        let window = conn.windows[i].window;
        // SAFETY: open display, live window.
        unsafe {
            if visible {
                (conn.x.XMapWindow)(conn.display, window);
            } else {
                (conn.x.XUnmapWindow)(conn.display, window);
            }
        }
        conn.flush();
    }

    fn is_visible(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].visible)
    }

    fn focus(&mut self) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id) {
            let window = conn.windows[i].window;
            // SAFETY: open display, live window.
            unsafe { (conn.x.XRaiseWindow)(conn.display, window) };
            // source 1: a normal app; the last input time
            conn.wm_request(window, "_NET_ACTIVE_WINDOW", [1, conn.last_time as c_long, 0, 0, 0]);
        }
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        let mut conn = self.conn.borrow_mut();
        let Some(i) = conn.win_index(self.id) else { return };
        conn.windows[i].fullscreen = fullscreen;
        let state = conn.atom("_NET_WM_STATE_FULLSCREEN") as c_long;
        // action 1 adds the state, 0 removes it; source 1: a normal app
        conn.wm_request(conn.windows[i].window, "_NET_WM_STATE", [fullscreen as c_long, state, 0, 1, 0]);
    }

    fn is_fullscreen(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].fullscreen)
    }

    fn set_maximized(&mut self, maximized: bool) {
        let mut conn = self.conn.borrow_mut();
        let Some(i) = conn.win_index(self.id) else { return };
        conn.windows[i].maximized = maximized;
        let (v, h) = (conn.atom("_NET_WM_STATE_MAXIMIZED_VERT") as c_long, conn.atom("_NET_WM_STATE_MAXIMIZED_HORZ") as c_long);
        // action 1 adds the states, 0 removes them; source 1: a normal app
        conn.wm_request(conn.windows[i].window, "_NET_WM_STATE", [maximized as c_long, v, h, 1, 0]);
    }

    fn is_maximized(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].maximized)
    }

    fn screen_position(&self) -> Option<(i32, i32)> {
        let conn = self.conn.borrow();
        let i = conn.win_index(self.id)?;
        let (mut x, mut y, mut child) = (0 as c_int, 0 as c_int, 0 as XID);
        // SAFETY: open display, live window, valid out pointers.
        let ok = unsafe { (conn.x.XTranslateCoordinates)(conn.display, conn.windows[i].window, conn.root, 0, 0, &mut x, &mut y, &mut child) };
        (ok != 0).then_some((x, y))
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id) {
            let c = conn.cursor(cursor);
            // SAFETY: open display, live window, cursor from XCreateFontCursor.
            unsafe { (conn.x.XDefineCursor)(conn.display, conn.windows[i].window, c) };
            conn.flush();
        }
    }

    fn set_pointer_lock(&mut self, lock: bool) -> bool {
        let mut conn = self.conn.borrow_mut();
        if lock {
            return conn.lock_pointer(self.id);
        }
        if conn.pointer_locked(self.id) {
            conn.end_lock(false);
        }
        false
    }

    fn pointer_locked(&self) -> bool {
        self.conn.borrow().pointer_locked(self.id)
    }

    fn request_redraw(&mut self) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id) {
            conn.windows[i].redraw = true;
        }
    }

    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        self.conn.borrow_mut().present(self.id, pixels, width, height, stride, None)
    }

    fn request_frame(&mut self) -> Option<FrameTime> {
        let mut conn = self.conn.borrow_mut();
        let conn = &mut *conn;
        let i = conn.windows.iter().position(|w| w.id == self.id)?;
        let w = &mut conn.windows[i];
        let time = w.clock.request(Instant::now());
        if time.is_none()
            && let (Some(present), Some(frames)) = (&conn.present, &mut w.frames)
        {
            present.ask(frames);
        }
        time
    }

    fn will_present(&mut self, _width: u32, _height: u32) {
        self.presented(Instant::now());
    }

    fn presented(&mut self, _at: Instant) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id) {
            conn.frame_shown(i);
        }
    }

    fn frame_interval(&self) -> Duration {
        let conn = self.conn.borrow();
        conn.win_index(self.id).map_or(DEFAULT_FRAME_INTERVAL, |i| conn.windows[i].clock.interval())
    }

    fn present_damaged(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32, damage: &[DamageRect]) -> Result<(), Error> {
        self.conn.borrow_mut().present(self.id, pixels, width, height, stride, Some(damage))
    }

    fn set_selection(&mut self, selection: Selection, data: MimeData) {
        self.conn.borrow_mut().set_selection(selection, data);
    }

    fn request_selection(&mut self, selection: Selection, want: Want) {
        self.conn.borrow_mut().request_selection(self.id, selection, want);
    }

    fn accept_drop(&mut self, mime: Option<&str>, action: DragAction) {
        let mut conn = self.conn.borrow_mut();
        let Some(i) = conn.win_index(self.id) else { return };
        let accept = mime.map(|m| (m.to_string(), action));
        if conn.windows[i].accept != accept {
            conn.windows[i].accept = accept;
            conn.send_status();
        }
    }

    fn start_drag(&mut self, data: MimeData, actions: &[DragAction], icon: Option<&DragIcon>) {
        self.conn.borrow_mut().start_drag(self.id, data, actions, icon);
    }

    fn set_ime_allowed(&mut self, allowed: bool) {
        self.conn.borrow_mut().set_ime_allowed(self.id, allowed);
    }

    fn reset_ime(&mut self) {
        self.conn.borrow_mut().reset_ime(self.id);
    }

    fn set_ime_cursor_area(&mut self, x: f32, y: f32, _width: f32, height: f32) {
        self.conn.borrow_mut().set_ime_cursor_area(self.id, x, y, height);
    }

    fn export_handle(&self) -> Option<String> {
        let conn = self.conn.borrow();
        conn.win_index(self.id).map(|i| format!("x11:{:x}", conn.windows[i].window))
    }

    fn raw_handle(&self) -> RawHandle {
        let conn = self.conn.borrow();
        let window = conn.win_index(self.id).map_or(0, |i| conn.windows[i].window);
        // `XID` is 32 bits wide on 32-bit targets.
        #[allow(clippy::unnecessary_cast)]
        let window = window as u64;
        RawHandle::Xlib { display: conn.display, window }
    }
}

impl Drop for X11Window {
    fn drop(&mut self) {
        self.conn.borrow_mut().destroy_window(self.id);
    }
}

// Keep the C integer types we rely on honest on this target.
const _: () = assert!(size_of::<c_long>() == size_of::<c_ulong>() && size_of::<XEvent>() == 24 * size_of::<c_long>());

#[cfg(test)]
mod tests {
    use super::*;

    /// XInput2 touch events of two fingers: each keeps its touch id, and
    /// the window code passes logical positions (device pixels / scale).
    #[test]
    fn touch_events_become_fingers_with_their_ids() {
        use crate::PointerPhase as P;
        let (w, m, scale) = (WindowId(2), Modifiers::default(), 2.0f32);
        let mut t = Touches::default();
        let mut ev = |evtype, id, x: f64, y: f64| {
            touch_event(&mut t, w, evtype, id, x as f32 / scale, y as f32 / scale, m).map(|e| match e {
                Event::Pointer { window, x, y, phase, kind: PointerKind::Touch, id, button: MouseButton::Left, .. } if window == w => (phase, id, x, y),
                e => panic!("not a finger: {e:?}"),
            })
        };
        assert_eq!(ev(XI_TOUCH_BEGIN, 40, 100.0, 50.0), Some((P::Down, 40, 50.0, 25.0)));
        assert_eq!(ev(XI_TOUCH_BEGIN, 41, 300.0, 50.0), Some((P::Down, 41, 150.0, 25.0)));
        assert_eq!(ev(XI_TOUCH_UPDATE, 40, 110.0, 51.0), Some((P::Moved, 40, 55.0, 25.5)));
        assert_eq!(ev(XI_TOUCH_END, 41, 300.0, 60.0), Some((P::Up, 41, 150.0, 30.0)));
        assert_eq!(ev(XI_TOUCH_UPDATE, 41, 1.0, 1.0), None, "a finger that is up does not move");
        assert_eq!(ev(XI_TOUCH_END, 40, 110.0, 51.0), Some((P::Up, 40, 55.0, 25.5)));
        assert_eq!(ev(XI_RAW_MOTION, 40, 0.0, 0.0), None);
    }

    #[test]
    fn xft_rgba_is_found() {
        assert_eq!(parse_xft_rgba("Xft.dpi:\t144\nXft.rgba:\trgb\nXft.antialias:\t1\n"), Subpixel::Rgb);
        assert_eq!(parse_xft_rgba("Xft.rgba: vbgr"), Subpixel::VerticalBgr);
        assert_eq!(parse_xft_rgba("Xft.rgba: none"), Subpixel::None);
        assert_eq!(parse_xft_rgba("Xft.rgba: stripes"), Subpixel::Unknown);
        assert_eq!(parse_xft_rgba("Xft.dpi: 96"), Subpixel::Unknown);
    }

    #[test]
    fn xft_dpi_is_found() {
        let db = "Xcursor.size:\t24\nXft.dpi:\t144\nXft.antialias:\t1\n";
        assert_eq!(parse_xft_dpi(db), Some(144.0));
        assert_eq!(parse_xft_dpi("Xft.dpi: 96.5"), Some(96.5));
        assert_eq!(parse_xft_dpi("Xft.rgba: rgb\n"), None);
        assert_eq!(parse_xft_dpi("Xft.dpi: abc"), None);
        assert_eq!(parse_xft_dpi("Xft.dpi: 0"), None);
    }

    #[test]
    fn scale_sources_in_order() {
        assert_eq!(pick_scale(None, None), 1.0);
        assert_eq!(pick_scale(None, Some("Xft.dpi: 192")), 2.0);
        assert_eq!(pick_scale(Some("1.5"), Some("Xft.dpi: 192")), 1.5);
        // Bad values fall through to the next source.
        assert_eq!(pick_scale(Some("zero"), Some("Xft.dpi: 120")), 1.25);
        assert_eq!(pick_scale(Some("100"), None), 1.0);
    }

    #[test]
    fn logical_sizes() {
        assert_eq!(logical_size(1600, 2.0), 800);
        assert_eq!(logical_size(1001, 1.25), 801);
        assert_eq!(logical_size(0, 1.0), 1);
    }

    #[test]
    fn buttons_and_wheel() {
        assert_eq!(x_button(1), Some(MouseButton::Left));
        assert_eq!(x_button(2), Some(MouseButton::Middle));
        assert_eq!(x_button(3), Some(MouseButton::Right));
        assert_eq!(x_button(4), None);
        assert_eq!(x_button(8), Some(MouseButton::Other(8)));
        assert_eq!(x_wheel(4), Some((0.0, -WHEEL_NOTCH_PX)));
        assert_eq!(x_wheel(5), Some((0.0, WHEEL_NOTCH_PX)));
        assert_eq!(x_wheel(7), Some((WHEEL_NOTCH_PX, 0.0)));
        assert_eq!(x_wheel(1), None);
    }

    #[test]
    fn modifier_bits() {
        assert_eq!(x_mods(0), Modifiers::default());
        assert_eq!(x_mods(1 | 4), Modifiers { shift: true, ctrl: true, alt: false, logo: false });
        assert_eq!(x_mods(8 | 64), Modifiers { shift: false, ctrl: false, alt: true, logo: true });
        // Lock (2) and NumLock (16) are not modifiers for us.
        assert_eq!(x_mods(2 | 16), Modifiers::default());
    }
}
