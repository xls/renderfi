//! X11 backend (fallback). Simpler than the Wayland one.
//!
//! libX11 is loaded at run time. Frames are sent with `XPutImage` (no
//! shared memory, no vsync). Text input uses XIM with `Xutf8LookupString`.
//!
//! # Limits
//!
//! - One scale for all windows: `RF_SCALE`, else `Xft.dpi / 96`, else 1.
//!   It does not change while the app runs.
//! - `request_redraw` is paced by a 60 Hz timer, not by the display.
//! - Xlib ends the process when the X server goes away. We do not
//!   replace its error handlers (they are global to the process).
//! - No XShm, no clipboard, no drag and drop.

mod ffi;

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use self::ffi::*;
use super::linux_sys::{LC_CTYPE, POLLIN, PollFd, WakeFd, poll_fds, setlocale};
use super::{BackendImpl, WakeImpl, WindowImpl, trace};
use crate::keysym::{is_text, key_from_keysyms};
use crate::{Backend, CursorIcon, Error, Event, Modifiers, MouseButton, RawHandle, WindowDesc, WindowId};

/// Logical pixels scrolled by one wheel notch (same as on Wayland).
const WHEEL_NOTCH_PX: f32 = 48.0;
/// Shortest time between two frames asked for with `request_redraw`.
const FRAME_INTERVAL: Duration = Duration::from_micros(16_600);

// ---------------------------------------------------------------------------
// Pure helpers (unit tested)
// ---------------------------------------------------------------------------

/// Finds `Xft.dpi` in the X resource database text.
fn parse_xft_dpi(resources: &str) -> Option<f32> {
    resources
        .lines()
        .find_map(|line| line.trim().strip_prefix("Xft.dpi:"))
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|dpi| dpi.is_finite() && *dpi > 0.0)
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
    /// Size in device pixels.
    px: (u32, u32),
    /// A `RedrawRequested` is owed.
    redraw: bool,
    /// Time of the last present, to pace redraws.
    presented: Option<Instant>,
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
    scale: f32,
    windows: Vec<XWin>,
    events: Vec<Event>,
    /// Font cursors made so far.
    cursors: Vec<(CursorIcon, XID)>,
    /// Keys that are down, by keycode. Used to mark repeats.
    down: [bool; 256],
    wake: Arc<WakeFd>,
    /// The library. Last field: dropped after `Conn::drop` closed the display.
    x: Xlib,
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

    /// Reads and handles all X events that are ready.
    fn pump(&mut self) {
        // SAFETY: the display is open. `ev` is a full-size XEvent that
        // XNextEvent fills before we read it.
        unsafe {
            while (self.x.XPending)(self.display) > 0 {
                let mut ev: XEvent = std::mem::zeroed();
                (self.x.XNextEvent)(self.display, &mut ev);
                // The input method may use the event (compose, IME).
                if (self.x.XFilterEvent)(&mut ev, 0) != 0 {
                    continue;
                }
                self.handle(&mut ev);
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
            // ConfigureNotify has the window in another field.
            let xid = if kind == CONFIGURE_NOTIFY { ev.configure.window } else { ev.any.window };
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
                    let mods = x_mods(b.state);
                    if let Some(button) = x_button(b.detail) {
                        let (x, y) = (b.x as f32 / s, b.y as f32 / s);
                        self.events.push(Event::PointerButton { window, x, y, button, pressed, mods });
                    } else if let (true, Some((dx, dy))) = (pressed, x_wheel(b.detail)) {
                        self.events.push(Event::Wheel { window, dx, dy, mods });
                    }
                }
                MOTION_NOTIFY => {
                    let m = ev.key;
                    self.events.push(Event::PointerMoved { window, x: m.x as f32 / s, y: m.y as f32 / s });
                }
                ENTER_NOTIFY => {
                    let c = ev.crossing;
                    self.events.push(Event::PointerMoved { window, x: c.x as f32 / s, y: c.y as f32 / s });
                }
                LEAVE_NOTIFY => self.events.push(Event::PointerLeft { window }),
                FOCUS_IN | FOCUS_OUT => {
                    let focused = kind == FOCUS_IN;
                    let ic = self.windows[i].ic;
                    if !ic.is_null() {
                        if focused { (self.x.XSetICFocus)(ic) } else { (self.x.XUnsetICFocus)(ic) }
                    }
                    if !focused {
                        self.down = [false; 256];
                    }
                    self.events.push(Event::Focused { window, focused });
                }
                EXPOSE => {
                    // `count` is the number of expose events still to come.
                    if ev.expose.count == 0 {
                        let w = &mut self.windows[i];
                        w.redraw = true;
                        w.presented = None;
                    }
                }
                CONFIGURE_NOTIFY => {
                    let c = ev.configure;
                    let px = (c.width.max(1) as u32, c.height.max(1) as u32);
                    if px != self.windows[i].px {
                        let w = &mut self.windows[i];
                        w.px = px;
                        w.redraw = true;
                        w.presented = None;
                        let (width, height) = self.logical(&self.windows[i]);
                        trace!("x11: window {} resized to {}x{} px", window.0, px.0, px.1);
                        self.events.push(Event::Resized { window, width, height, scale: s });
                    }
                }
                CLIENT_MESSAGE => {
                    let c = ev.client;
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
            self.events.push(Event::Text { window, text });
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

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<(), Error> {
        let px = crate::physical_size(desc.width.max(1), desc.height.max(1), self.scale);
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
                | STRUCTURE_NOTIFY_MASK
                | FOCUS_CHANGE_MASK;
            let mut mask = CW_BORDER_PIXEL | CW_BIT_GRAVITY | CW_EVENT_MASK;
            if self.colormap != 0 {
                mask |= CW_COLORMAP;
            }
            let window = (self.x.XCreateWindow)(
                self.display,
                self.root,
                0,
                0,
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
            if !desc.resizable {
                let (w, h) = (px.0 as c_int, px.1 as c_int);
                let mut hints = XSizeHints {
                    flags: P_MIN_SIZE | P_MAX_SIZE,
                    min_width: w,
                    min_height: h,
                    max_width: w,
                    max_height: h,
                    ..XSizeHints::default()
                };
                (self.x.XSetWMNormalHints)(self.display, window, &mut hints);
            }
            let gc = (self.x.XCreateGC)(self.display, window, 0, ptr::null_mut());
            let ic = if self.im.is_null() {
                ptr::null_mut()
            } else {
                // A null pointer ends the name/value list.
                (self.x.XCreateIC)(
                    self.im,
                    c"inputStyle".as_ptr(),
                    XIM_PREEDIT_NOTHING | XIM_STATUS_NOTHING,
                    c"clientWindow".as_ptr(),
                    window,
                    c"focusWindow".as_ptr(),
                    window,
                    ptr::null_mut::<c_void>(),
                )
            };
            (self.x.XMapWindow)(self.display, window);
            (self.x.XFlush)(self.display);
            trace!("x11: window {} created, {}x{} px, scale {}, text input: {}", id.0, px.0, px.1, self.scale, !ic.is_null());
            self.windows.push(XWin { id, window, gc, ic, px, redraw: true, presented: None });
        }
        let (width, height) = (logical_size(px.0, self.scale), logical_size(px.1, self.scale));
        self.events.push(Event::Resized { window: id, width, height, scale: self.scale });
        Ok(())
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
        let w = self.windows.remove(i);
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

    fn present(&mut self, id: WindowId, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        let i = self.win_index(id).ok_or_else(|| Error("present: the window is closed".into()))?;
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
        let w = &mut self.windows[i];
        // SAFETY: `image` describes `pixels` exactly: `height` rows of
        // `stride` pixels, and `Window::present` checked the slice length.
        // XPutImage copies the pixels into the request before it returns.
        unsafe {
            if (self.x.XInitImage)(&mut image) == 0 {
                return Err(Error("present: XInitImage failed".into()));
            }
            (self.x.XPutImage)(self.display, w.window, w.gc, &mut image, 0, 0, 0, 0, width, height);
            (self.x.XFlush)(self.display);
        }
        w.presented = Some(Instant::now());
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
            if !self.im.is_null() {
                (self.x.XCloseIM)(self.im);
            }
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

// ---------------------------------------------------------------------------
// Backend and window objects
// ---------------------------------------------------------------------------

pub struct X11Backend {
    conn: Rc<RefCell<Conn>>,
    wake: Arc<WakeFd>,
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
            let scale = pick_scale(std::env::var("RF_SCALE").ok().as_deref(), resources.as_deref());
            // With this, a held key sends presses only (no fake releases).
            let mut supported: c_int = 0;
            (x.XkbSetDetectableAutoRepeat)(display, 1, &mut supported);
            let im = (x.XOpenIM)(display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            trace!("x11: connected (depth {depth}, scale {scale}, input method: {})", !im.is_null());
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
                scale,
                windows: Vec::new(),
                events: Vec::new(),
                cursors: Vec::new(),
                down: [false; 256],
                wake: wake.clone(),
                x,
            };
            Ok(X11Backend { conn: Rc::new(RefCell::new(conn)), wake })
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
            conn.pump();
            let now = Instant::now();
            let next_redraw = conn.collect_redraws(now);
            if !conn.events.is_empty() || woken {
                break;
            }
            let mut wait = deadline.map(|d| d.saturating_duration_since(now));
            // `pump` already looked at the socket, so a zero timeout ends here.
            if wait.is_some_and(|w| w.is_zero()) {
                break;
            }
            if let Some(r) = next_redraw {
                wait = Some(wait.map_or(r, |w| w.min(r)));
            }
            conn.flush();
            // SAFETY: the display is open.
            let fd = unsafe { (conn.x.XConnectionNumber)(conn.display) };
            let mut fds =
                [PollFd { fd, events: POLLIN, revents: 0 }, PollFd { fd: conn.wake.raw(), events: POLLIN, revents: 0 }];
            poll_fds(&mut fds, wait);
            if fds[1].revents & POLLIN != 0 {
                conn.wake.drain();
                woken = true;
            }
        }
        std::mem::take(&mut conn.events)
    }

    fn inject(&mut self, event: Event) {
        self.conn.borrow_mut().events.push(event);
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        self.wake.clone()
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

    fn set_cursor(&mut self, cursor: CursorIcon) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id) {
            let c = conn.cursor(cursor);
            // SAFETY: open display, live window, cursor from XCreateFontCursor.
            unsafe { (conn.x.XDefineCursor)(conn.display, conn.windows[i].window, c) };
            conn.flush();
        }
    }

    fn request_redraw(&mut self) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id) {
            conn.windows[i].redraw = true;
        }
    }

    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        self.conn.borrow_mut().present(self.id, pixels, width, height, stride)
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
