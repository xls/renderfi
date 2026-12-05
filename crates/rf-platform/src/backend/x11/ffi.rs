//! C types and the function tables for libX11, libXrandr, libXext and
//! libXi (all loaded at run time; the last three are optional). Struct
//! layouts follow `X11/Xlib.h`, `X11/Xutil.h`, `X11/extensions/Xrandr.h`
//! and `X11/extensions/XInput2.h`.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_ushort, c_void};

use crate::backend::linux_sys::dylib;

pub type Display = c_void;
pub type Visual = c_void;
pub type XID = c_ulong;
pub type Atom = c_ulong;
pub type KeySym = c_ulong;
pub type GC = *mut c_void;
pub type XIM = *mut c_void;
pub type XIC = *mut c_void;
/// `int (*)(Display *, XErrorEvent *)`.
pub type XErrorHandler = Option<unsafe extern "C" fn(*mut Display, *mut c_void) -> c_int>;

/// What an error handler gets (Xlib.h).
#[repr(C)]
pub struct XErrorEvent {
    pub type_: c_int,
    pub display: *mut Display,
    pub resourceid: XID,
    pub serial: c_ulong,
    pub error_code: c_uchar,
    pub request_code: c_uchar,
    pub minor_code: c_uchar,
}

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
pub const VISIBILITY_NOTIFY: c_int = 15;
pub const UNMAP_NOTIFY: c_int = 18;
pub const MAP_NOTIFY: c_int = 19;
pub const CONFIGURE_NOTIFY: c_int = 22;
pub const PROPERTY_NOTIFY: c_int = 28;
pub const SELECTION_CLEAR: c_int = 29;
pub const SELECTION_REQUEST: c_int = 30;
pub const SELECTION_NOTIFY: c_int = 31;
pub const CLIENT_MESSAGE: c_int = 33;
pub const MAPPING_NOTIFY: c_int = 34;
/// An event of an extension; its data is fetched with `XGetEventData`.
pub const GENERIC_EVENT: c_int = 35;

// Event masks.
pub const KEY_PRESS_MASK: c_long = 1 << 0;
pub const KEY_RELEASE_MASK: c_long = 1 << 1;
pub const BUTTON_PRESS_MASK: c_long = 1 << 2;
pub const BUTTON_RELEASE_MASK: c_long = 1 << 3;
pub const ENTER_WINDOW_MASK: c_long = 1 << 4;
pub const LEAVE_WINDOW_MASK: c_long = 1 << 5;
pub const POINTER_MOTION_MASK: c_long = 1 << 6;
pub const EXPOSURE_MASK: c_long = 1 << 15;
pub const VISIBILITY_CHANGE_MASK: c_long = 1 << 16;
/// `VisibilityFullyObscured` of a `VisibilityNotify`.
pub const VISIBILITY_FULLY_OBSCURED: c_int = 2;
pub const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
pub const FOCUS_CHANGE_MASK: c_long = 1 << 21;
pub const PROPERTY_CHANGE_MASK: c_long = 1 << 22;

// Window attribute flags.
pub const CW_BACK_PIXMAP: c_ulong = 1 << 0;
pub const CW_BORDER_PIXEL: c_ulong = 1 << 3;
pub const CW_BIT_GRAVITY: c_ulong = 1 << 4;
pub const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 9;
pub const CW_EVENT_MASK: c_ulong = 1 << 11;
pub const CW_COLORMAP: c_ulong = 1 << 13;

pub const NORTH_WEST_GRAVITY: c_int = 1;
pub const INPUT_OUTPUT: c_uint = 1;
pub const INPUT_ONLY: c_uint = 2;
pub const TRUE_COLOR: c_int = 4;
pub const ALLOC_NONE: c_int = 0;
pub const Z_PIXMAP: c_int = 2;
pub const PROP_MODE_REPLACE: c_int = 0;
/// `PropertyNotify` state: the property has a new value.
pub const PROPERTY_NEW_VALUE: c_int = 0;
/// `PropertyNotify` state: the property was deleted.
pub const PROPERTY_DELETE: c_int = 1;
/// Predefined atoms.
pub const XA_ATOM: Atom = 4;
pub const XA_WINDOW: Atom = 33;
pub const GRAB_MODE_ASYNC: c_int = 1;
pub const GRAB_SUCCESS: c_int = 0;
pub const CURRENT_TIME: c_ulong = 0;
pub const XK_ESCAPE: KeySym = 0xff1b;
pub const XK_SHIFT_L: KeySym = 0xffe1;
pub const XK_SHIFT_R: KeySym = 0xffe2;
pub const XK_CONTROL_L: KeySym = 0xffe3;
pub const XK_CONTROL_R: KeySym = 0xffe4;
/// XInput2: the event of raw (not accelerated) pointer motion.
pub const XI_RAW_MOTION: c_int = 17;
/// XInput2: every master pointer and keyboard (what the user sees as
/// "the" pointer), each move once.
pub const XI_ALL_MASTER_DEVICES: c_int = 1;
/// XInput 2.2: the events of a finger on a touch screen.
pub const XI_TOUCH_BEGIN: c_int = 18;
pub const XI_TOUCH_UPDATE: c_int = 19;
pub const XI_TOUCH_END: c_int = 20;
/// `XITouchClass`: a device that has touches, and its `XIDirectTouch`
/// mode (a touch screen; a touchpad is `XIDependentTouch`).
pub const XI_TOUCH_CLASS: c_int = 8;
pub const XI_DIRECT_TOUCH: c_int = 1;
/// SHAPE extension: the input shape (where the window takes the pointer).
pub const SHAPE_INPUT: c_int = 2;
pub const SHAPE_SET: c_int = 0;
pub const SHAPE_UNSORTED: c_int = 0;
pub const ANY_PROPERTY_TYPE: Atom = 0;
/// Size hint flags: program-set minimum and maximum size.
pub const US_POSITION: c_long = 1;
pub const P_MIN_SIZE: c_long = 1 << 4;
pub const P_MAX_SIZE: c_long = 1 << 5;
pub const SUBSTRUCTURE_NOTIFY_MASK: c_long = 1 << 19;
pub const SUBSTRUCTURE_REDIRECT_MASK: c_long = 1 << 20;
pub const P_WIN_GRAVITY: c_long = 1 << 9;
/// The position is of the window itself, not of the frame around it.
pub const STATIC_GRAVITY: c_int = 10;
// Input styles (`XIMStyle` bits).
pub const XIM_PREEDIT_CALLBACKS: c_ulong = 0x2;
pub const XIM_PREEDIT_POSITION: c_ulong = 0x4;
pub const XIM_PREEDIT_NOTHING: c_ulong = 0x8;
pub const XIM_PREEDIT_NONE: c_ulong = 0x10;
pub const XIM_STATUS_NOTHING: c_ulong = 0x400;
pub const XIM_STATUS_NONE: c_ulong = 0x800;
// `XIMCaretDirection` values we handle.
pub const XIM_FORWARD_CHAR: c_int = 0;
pub const XIM_BACKWARD_CHAR: c_int = 1;
pub const XIM_LINE_START: c_int = 8;
pub const XIM_LINE_END: c_int = 9;
pub const XIM_ABSOLUTE_POSITION: c_int = 10;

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

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XPropertyEvent {
    pub any: XAnyEvent,
    pub atom: Atom,
    pub time: c_ulong,
    pub state: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XSelectionClearEvent {
    pub any: XAnyEvent,
    pub selection: Atom,
    pub time: c_ulong,
}

/// `any.window` is the owner.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct XSelectionRequestEvent {
    pub any: XAnyEvent,
    pub requestor: XID,
    pub selection: Atom,
    pub target: Atom,
    pub property: Atom,
    pub time: c_ulong,
}

/// `any.window` is the requestor.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct XSelectionEvent {
    pub any: XAnyEvent,
    pub selection: Atom,
    pub target: Atom,
    pub property: Atom,
    pub time: c_ulong,
}

/// `XGenericEventCookie`: an extension event. `data` is null until
/// `XGetEventData` fills it; `XFreeEventData` frees it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct XGenericEventCookie {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    /// The major opcode of the extension.
    pub extension: c_int,
    pub evtype: c_int,
    pub cookie: c_uint,
    pub data: *mut c_void,
}

/// `XIEventMask`: which XInput2 events a window wants from a device.
#[repr(C)]
pub struct XIEventMask {
    pub deviceid: c_int,
    /// Bytes in `mask`.
    pub mask_len: c_int,
    /// One bit per event type.
    pub mask: *mut c_uchar,
}

/// `XIValuatorState`: the axes of an event. `mask` has one bit per axis;
/// `values` holds one number per set bit.
#[repr(C)]
pub struct XIValuatorState {
    pub mask_len: c_int,
    pub mask: *mut c_uchar,
    pub values: *mut f64,
}

/// `XIButtonState`: the buttons that are down, one bit each.
#[repr(C)]
pub struct XIButtonState {
    pub mask_len: c_int,
    pub mask: *mut c_uchar,
}

/// `XIModifierState` (and `XIGroupState`, which has the same fields).
#[repr(C)]
pub struct XIModifierState {
    pub base: c_int,
    pub latched: c_int,
    pub locked: c_int,
    /// The modifiers in effect: the `state` bits of core events.
    pub effective: c_int,
}

/// `XIDeviceEvent`: the data of the touch events (and of XInput2 key,
/// button and motion events, which we do not select).
#[repr(C)]
pub struct XIDeviceEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub extension: c_int,
    pub evtype: c_int,
    pub time: c_ulong,
    pub deviceid: c_int,
    /// The physical device (the touch screen).
    pub sourceid: c_int,
    /// For touch events: the touch id.
    pub detail: c_int,
    pub root: XID,
    /// The window the event is for (ours).
    pub event: XID,
    pub child: XID,
    pub root_x: f64,
    pub root_y: f64,
    /// The position in the window, device pixels.
    pub event_x: f64,
    pub event_y: f64,
    pub flags: c_int,
    pub buttons: XIButtonState,
    pub valuators: XIValuatorState,
    pub mods: XIModifierState,
    pub group: XIModifierState,
}

/// `XIAnyClassInfo`: the head of every class of a device.
#[repr(C)]
pub struct XIAnyClassInfo {
    pub type_: c_int,
    pub sourceid: c_int,
}

/// `XITouchClassInfo`: the class of a device with touches.
#[repr(C)]
pub struct XITouchClassInfo {
    pub type_: c_int,
    pub sourceid: c_int,
    /// `XI_DIRECT_TOUCH` or `XIDependentTouch`.
    pub mode: c_int,
    pub num_touches: c_int,
}

/// `XIDeviceInfo`: one device of `XIQueryDevice`.
#[repr(C)]
pub struct XIDeviceInfo {
    pub deviceid: c_int,
    pub name: *mut c_char,
    pub use_: c_int,
    pub attachment: c_int,
    pub enabled: c_int,
    pub num_classes: c_int,
    pub classes: *mut *mut XIAnyClassInfo,
}

/// `XIRawEvent`: the data of `XI_RAW_MOTION`.
#[repr(C)]
pub struct XIRawEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub extension: c_int,
    pub evtype: c_int,
    pub time: c_ulong,
    pub deviceid: c_int,
    pub sourceid: c_int,
    pub detail: c_int,
    pub flags: c_int,
    pub valuators: XIValuatorState,
    /// The values as the device sent them (no acceleration), laid out
    /// like `valuators.values`.
    pub raw_values: *mut f64,
}

/// `XColor`.
#[repr(C)]
#[derive(Default)]
pub struct XColor {
    pub pixel: c_ulong,
    pub red: c_ushort,
    pub green: c_ushort,
    pub blue: c_ushort,
    pub flags: c_char,
    pub pad: c_char,
}

/// `XEvent`: a union of all event structs, padded to 24 longs.
#[repr(C)]
pub union XEvent {
    pub type_: c_int,
    pub any: XAnyEvent,
    pub cookie: XGenericEventCookie,
    pub key: XKeyEvent,
    pub crossing: XCrossingEvent,
    pub expose: XExposeEvent,
    pub configure: XConfigureEvent,
    pub client: XClientMessageEvent,
    pub property: XPropertyEvent,
    pub selection_clear: XSelectionClearEvent,
    pub selection_request: XSelectionRequestEvent,
    pub selection: XSelectionEvent,
    pub visibility: XVisibilityEvent,
    pub pad: [c_long; 24],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XVisibilityEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub window: XID,
    pub state: c_int,
}

#[repr(C)]
pub struct XPoint {
    pub x: i16,
    pub y: i16,
}

#[repr(C)]
pub struct XIMStyles {
    pub count_styles: c_ushort,
    pub supported_styles: *mut c_ulong,
}

#[repr(C)]
pub struct XIMCallback {
    pub client_data: *mut c_void,
    pub callback: *const c_void,
}

#[repr(C)]
pub struct XIMText {
    /// In characters.
    pub length: c_ushort,
    pub feedback: *mut c_ulong,
    pub encoding_is_wchar: c_int,
    /// `char *` (locale encoding) or `wchar_t *`, see `encoding_is_wchar`.
    pub string: *const c_void,
}

#[repr(C)]
pub struct XIMPreeditDrawCallbackStruct {
    pub caret: c_int,
    pub chg_first: c_int,
    pub chg_length: c_int,
    /// Null: delete `chg_length` characters.
    pub text: *const XIMText,
}

#[repr(C)]
pub struct XIMPreeditCaretCallbackStruct {
    pub position: c_int,
    pub direction: c_int,
    pub style: c_int,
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

#[repr(C)]
pub struct XRectangle {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}

/// One monitor of `XRRGetMonitors` (RandR 1.5).
#[repr(C)]
pub struct XRRMonitorInfo {
    pub name: Atom,
    pub primary: c_int,
    pub automatic: c_int,
    pub noutput: c_int,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub mwidth: c_int,
    pub mheight: c_int,
    pub outputs: *mut c_ulong,
}

dylib! {
    /// libXrandr: the monitors, for placing popups.
    pub struct Xrandr {
        fn XRRQueryExtension(*mut Display, *mut c_int, *mut c_int) -> c_int;
        fn XRRQueryVersion(*mut Display, *mut c_int, *mut c_int) -> c_int;
        fn XRRGetMonitors(*mut Display, XID, c_int, *mut c_int) -> *mut XRRMonitorInfo;
        fn XRRFreeMonitors(*mut XRRMonitorInfo);
        // the screen configuration (freed with XRRFreeScreenConfigInfo), and its rate in Hz
        fn XRRGetScreenInfo(*mut Display, XID) -> *mut std::ffi::c_void;
        fn XRRConfigCurrentRate(*mut std::ffi::c_void) -> std::ffi::c_short;
        fn XRRFreeScreenConfigInfo(*mut std::ffi::c_void);
    }
}

dylib! {
    /// libXext: the SHAPE extension, so the drag icon never takes the pointer.
    pub struct Xext {
        fn XShapeQueryExtension(*mut Display, *mut c_int, *mut c_int) -> c_int;
        fn XShapeQueryVersion(*mut Display, *mut c_int, *mut c_int) -> c_int;
        fn XShapeCombineRectangles(*mut Display, XID, c_int, c_int, c_int, *mut XRectangle, c_int, c_int, c_int);
    }
}

dylib! {
    /// libXi: XInput2, for raw pointer motion while the pointer is locked
    /// and for touch screens.
    pub struct Xi {
        fn XIQueryVersion(*mut Display, *mut c_int, *mut c_int) -> c_int;
        fn XISelectEvents(*mut Display, XID, *mut XIEventMask, c_int) -> c_int;
        fn XIQueryDevice(*mut Display, c_int, *mut c_int) -> *mut XIDeviceInfo;
        fn XIFreeDeviceInfo(*mut XIDeviceInfo);
    }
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
        fn XMoveWindow(*mut Display, XID, c_int, c_int) -> c_int;
        fn XResizeWindow(*mut Display, XID, c_uint, c_uint) -> c_int;
        fn XUnmapWindow(*mut Display, XID) -> c_int;
        fn XRaiseWindow(*mut Display, XID) -> c_int;
        fn XCreatePixmap(*mut Display, XID, c_uint, c_uint, c_uint) -> XID;
        fn XFreePixmap(*mut Display, XID) -> c_int;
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
        fn XmbResetIC(XIC) -> *mut c_char;
        fn XResourceManagerString(*mut Display) -> *mut c_char;
        fn XkbSetDetectableAutoRepeat(*mut Display, c_int, *mut c_int) -> c_int;
        fn XGetIMValues(XIM, ...) -> *mut c_char;
        fn XSetICValues(XIC, ...) -> *mut c_char;
        fn XVaCreateNestedList(c_int, ...) -> *mut c_void;
        fn XFree(*mut c_void) -> c_int;
        fn XSelectInput(*mut Display, XID, c_long) -> c_int;
        fn XSetSelectionOwner(*mut Display, Atom, XID, c_ulong) -> c_int;
        fn XGetSelectionOwner(*mut Display, Atom) -> XID;
        fn XConvertSelection(*mut Display, Atom, Atom, Atom, XID, c_ulong) -> c_int;
        fn XSendEvent(*mut Display, XID, c_int, c_long, *mut XEvent) -> c_int;
        fn XGetWindowProperty(*mut Display, XID, Atom, c_long, c_long, c_int, Atom, *mut Atom, *mut c_int,
            *mut c_ulong, *mut c_ulong, *mut *mut c_uchar) -> c_int;
        fn XMaxRequestSize(*mut Display) -> c_long;
        fn XExtendedMaxRequestSize(*mut Display) -> c_long;
        fn XGetAtomName(*mut Display, Atom) -> *mut c_char;
        fn XTranslateCoordinates(*mut Display, XID, XID, c_int, c_int, *mut c_int, *mut c_int, *mut XID) -> c_int;
        fn XGrabPointer(*mut Display, XID, c_int, c_uint, c_int, c_int, XID, XID, c_ulong) -> c_int;
        fn XUngrabPointer(*mut Display, c_ulong) -> c_int;
        fn XGrabKeyboard(*mut Display, XID, c_int, c_int, c_int, c_ulong) -> c_int;
        fn XUngrabKeyboard(*mut Display, c_ulong) -> c_int;
        fn XSync(*mut Display, c_int) -> c_int;
        fn XSetErrorHandler(XErrorHandler) -> XErrorHandler;
        fn XDisplayWidth(*mut Display, c_int) -> c_int;
        fn XDisplayHeight(*mut Display, c_int) -> c_int;
        fn XQueryExtension(*mut Display, *const c_char, *mut c_int, *mut c_int, *mut c_int) -> c_int;
        fn XGetEventData(*mut Display, *mut XGenericEventCookie) -> c_int;
        fn XFreeEventData(*mut Display, *mut XGenericEventCookie);
        fn XQueryPointer(*mut Display, XID, *mut XID, *mut XID, *mut c_int, *mut c_int, *mut c_int, *mut c_int,
            *mut c_uint) -> c_int;
        fn XWarpPointer(*mut Display, XID, XID, c_int, c_int, c_uint, c_uint, c_int, c_int) -> c_int;
        fn XCreateBitmapFromData(*mut Display, XID, *const c_char, c_uint, c_uint) -> XID;
        fn XCreatePixmapCursor(*mut Display, XID, XID, *mut XColor, *mut XColor, c_uint, c_uint) -> XID;
    }
}
