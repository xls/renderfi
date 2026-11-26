//! C types and the function table for libX11 (loaded at run time).
//! Struct layouts follow `X11/Xlib.h` and `X11/Xutil.h`.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};

use crate::backend::linux_sys::dylib;

pub type Display = c_void;
pub type Visual = c_void;
pub type XID = c_ulong;
pub type Atom = c_ulong;
pub type KeySym = c_ulong;
pub type GC = *mut c_void;
pub type XIM = *mut c_void;
pub type XIC = *mut c_void;

// Event types.
pub const KEY_PRESS: c_int = 2;
pub const KEY_RELEASE: c_int = 3;
pub const BUTTON_PRESS: c_int = 4;
pub const BUTTON_RELEASE: c_int = 5;
pub const MOTION_NOTIFY: c_int = 6;
pub const ENTER_NOTIFY: c_int = 7;
pub const LEAVE_NOTIFY: c_int = 8;
pub const FOCUS_IN: c_int = 9;
pub const FOCUS_OUT: c_int = 10;
pub const EXPOSE: c_int = 12;
pub const CONFIGURE_NOTIFY: c_int = 22;
pub const CLIENT_MESSAGE: c_int = 33;
pub const MAPPING_NOTIFY: c_int = 34;

// Event masks.
pub const KEY_PRESS_MASK: c_long = 1 << 0;
pub const KEY_RELEASE_MASK: c_long = 1 << 1;
pub const BUTTON_PRESS_MASK: c_long = 1 << 2;
pub const BUTTON_RELEASE_MASK: c_long = 1 << 3;
pub const ENTER_WINDOW_MASK: c_long = 1 << 4;
pub const LEAVE_WINDOW_MASK: c_long = 1 << 5;
pub const POINTER_MOTION_MASK: c_long = 1 << 6;
pub const EXPOSURE_MASK: c_long = 1 << 15;
pub const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
pub const FOCUS_CHANGE_MASK: c_long = 1 << 21;

// Window attribute flags.
pub const CW_BORDER_PIXEL: c_ulong = 1 << 3;
pub const CW_BIT_GRAVITY: c_ulong = 1 << 4;
pub const CW_EVENT_MASK: c_ulong = 1 << 11;
pub const CW_COLORMAP: c_ulong = 1 << 13;

pub const NORTH_WEST_GRAVITY: c_int = 1;
pub const INPUT_OUTPUT: c_uint = 1;
pub const TRUE_COLOR: c_int = 4;
pub const ALLOC_NONE: c_int = 0;
pub const Z_PIXMAP: c_int = 2;
pub const PROP_MODE_REPLACE: c_int = 0;
/// Size hint flags: program-set minimum and maximum size.
pub const P_MIN_SIZE: c_long = 1 << 4;
pub const P_MAX_SIZE: c_long = 1 << 5;
pub const XIM_PREEDIT_NOTHING: c_long = 0x8;
pub const XIM_STATUS_NOTHING: c_long = 0x400;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XKeyEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub window: XID,
    pub root: XID,
    pub subwindow: XID,
    pub time: c_ulong,
    pub x: c_int,
    pub y: c_int,
    pub x_root: c_int,
    pub y_root: c_int,
    pub state: c_uint,
    /// Keycode for key events, button number for button events.
    pub detail: c_uint,
    pub same_screen: c_int,
}
// `XButtonEvent` and (up to `state`) `XMotionEvent` have the same layout
// as `XKeyEvent`, so we read them through `XEvent::key`.

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XCrossingEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub window: XID,
    pub root: XID,
    pub subwindow: XID,
    pub time: c_ulong,
    pub x: c_int,
    pub y: c_int,
    pub x_root: c_int,
    pub y_root: c_int,
    pub mode: c_int,
    pub detail: c_int,
    pub same_screen: c_int,
    pub focus: c_int,
    pub state: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XAnyEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub window: XID,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XExposeEvent {
    pub any: XAnyEvent,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub count: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XConfigureEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub event: XID,
    pub window: XID,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub border_width: c_int,
    pub above: XID,
    pub override_redirect: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XClientMessageEvent {
    pub any: XAnyEvent,
    pub message_type: Atom,
    pub format: c_int,
    pub data: [c_long; 5],
}

/// `XEvent`: a union of all event structs, padded to 24 longs.
#[repr(C)]
pub union XEvent {
    pub type_: c_int,
    pub any: XAnyEvent,
    pub key: XKeyEvent,
    pub crossing: XCrossingEvent,
    pub expose: XExposeEvent,
    pub configure: XConfigureEvent,
    pub client: XClientMessageEvent,
    pub pad: [c_long; 24],
}

#[repr(C)]
pub struct XVisualInfo {
    pub visual: *mut Visual,
    pub visualid: c_ulong,
    pub screen: c_int,
    pub depth: c_int,
    pub class: c_int,
    pub red_mask: c_ulong,
    pub green_mask: c_ulong,
    pub blue_mask: c_ulong,
    pub colormap_size: c_int,
    pub bits_per_rgb: c_int,
}

#[repr(C)]
pub struct XSetWindowAttributes {
    pub background_pixmap: XID,
    pub background_pixel: c_ulong,
    pub border_pixmap: XID,
    pub border_pixel: c_ulong,
    pub bit_gravity: c_int,
    pub win_gravity: c_int,
    pub backing_store: c_int,
    pub backing_planes: c_ulong,
    pub backing_pixel: c_ulong,
    pub save_under: c_int,
    pub event_mask: c_long,
    pub do_not_propagate_mask: c_long,
    pub override_redirect: c_int,
    pub colormap: XID,
    pub cursor: XID,
}

#[repr(C)]
pub struct XImage {
    pub width: c_int,
    pub height: c_int,
    pub xoffset: c_int,
    pub format: c_int,
    pub data: *mut c_char,
    pub byte_order: c_int,
    pub bitmap_unit: c_int,
    pub bitmap_bit_order: c_int,
    pub bitmap_pad: c_int,
    pub depth: c_int,
    pub bytes_per_line: c_int,
    pub bits_per_pixel: c_int,
    pub red_mask: c_ulong,
    pub green_mask: c_ulong,
    pub blue_mask: c_ulong,
    pub obdata: *mut c_char,
    /// Six function pointers that `XInitImage` fills in.
    pub funcs: [*mut c_void; 6],
}

#[repr(C)]
pub struct XClassHint {
    pub res_name: *mut c_char,
    pub res_class: *mut c_char,
}

#[repr(C)]
#[derive(Default)]
pub struct XSizeHints {
    pub flags: c_long,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub min_width: c_int,
    pub min_height: c_int,
    pub max_width: c_int,
    pub max_height: c_int,
    pub width_inc: c_int,
    pub height_inc: c_int,
    pub min_aspect: [c_int; 2],
    pub max_aspect: [c_int; 2],
    pub base_width: c_int,
    pub base_height: c_int,
    pub win_gravity: c_int,
}

dylib! {
    pub struct Xlib {
        fn XOpenDisplay(*const c_char) -> *mut Display;
        fn XCloseDisplay(*mut Display) -> c_int;
        fn XDefaultScreen(*mut Display) -> c_int;
        fn XRootWindow(*mut Display, c_int) -> XID;
        fn XDefaultVisual(*mut Display, c_int) -> *mut Visual;
        fn XDefaultDepth(*mut Display, c_int) -> c_int;
        fn XMatchVisualInfo(*mut Display, c_int, c_int, c_int, *mut XVisualInfo) -> c_int;
        fn XCreateColormap(*mut Display, XID, *mut Visual, c_int) -> XID;
        fn XFreeColormap(*mut Display, XID) -> c_int;
        fn XCreateWindow(*mut Display, XID, c_int, c_int, c_uint, c_uint, c_uint, c_int, c_uint, *mut Visual,
            c_ulong, *mut XSetWindowAttributes) -> XID;
        fn XDestroyWindow(*mut Display, XID) -> c_int;
        fn XMapWindow(*mut Display, XID) -> c_int;
        fn XStoreName(*mut Display, XID, *const c_char) -> c_int;
        fn XChangeProperty(*mut Display, XID, Atom, Atom, c_int, c_int, *const c_uchar, c_int) -> c_int;
        fn XInternAtom(*mut Display, *const c_char, c_int) -> Atom;
        fn XSetWMProtocols(*mut Display, XID, *mut Atom, c_int) -> c_int;
        fn XSetClassHint(*mut Display, XID, *mut XClassHint) -> c_int;
        fn XSetWMNormalHints(*mut Display, XID, *mut XSizeHints);
        fn XPending(*mut Display) -> c_int;
        fn XNextEvent(*mut Display, *mut XEvent) -> c_int;
        fn XFilterEvent(*mut XEvent, XID) -> c_int;
        fn XConnectionNumber(*mut Display) -> c_int;
        fn XFlush(*mut Display) -> c_int;
        fn XCreateGC(*mut Display, XID, c_ulong, *mut c_void) -> GC;
        fn XFreeGC(*mut Display, GC) -> c_int;
        fn XInitImage(*mut XImage) -> c_int;
        fn XPutImage(*mut Display, XID, GC, *mut XImage, c_int, c_int, c_int, c_int, c_uint, c_uint) -> c_int;
        fn XCreateFontCursor(*mut Display, c_uint) -> XID;
        fn XFreeCursor(*mut Display, XID) -> c_int;
        fn XDefineCursor(*mut Display, XID, XID) -> c_int;
        fn XLookupKeysym(*mut XKeyEvent, c_int) -> KeySym;
        fn XLookupString(*mut XKeyEvent, *mut c_char, c_int, *mut KeySym, *mut c_void) -> c_int;
        fn Xutf8LookupString(XIC, *mut XKeyEvent, *mut c_char, c_int, *mut KeySym, *mut c_int) -> c_int;
        fn XRefreshKeyboardMapping(*mut XEvent) -> c_int;
        fn XSetLocaleModifiers(*const c_char) -> *mut c_char;
        fn XOpenIM(*mut Display, *mut c_void, *mut c_char, *mut c_char) -> XIM;
        fn XCloseIM(XIM) -> c_int;
        fn XCreateIC(XIM, ...) -> XIC;
        fn XDestroyIC(XIC);
        fn XSetICFocus(XIC);
        fn XUnsetICFocus(XIC);
        fn XResourceManagerString(*mut Display) -> *mut c_char;
        fn XkbSetDetectableAutoRepeat(*mut Display, c_int, *mut c_int) -> c_int;
    }
}
