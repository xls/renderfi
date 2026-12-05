//! Wayland backend.
//!
//! libwayland-client and libxkbcommon are loaded at run time. Frames go
//! through `wl_shm` buffers (ARGB8888, premultiplied: the same as our pixel
//! format).
//!
//! # How events flow
//!
//! libwayland calls [`dispatch`] for every event. That callback does not
//! touch backend state. It only copies the event into a queue ([`Raw`]).
//! After libwayland returns, [`Conn::drain`] handles the queued events with
//! normal `&mut` access. So C never calls into code that holds Rust borrows.
//!
//! # Scale
//!
//! With `wp_viewporter` the buffer scale stays 1 and the viewport maps any
//! buffer to the logical size. The scale comes from `wp_fractional_scale_v1`
//! or, without it, from the integer scale. Without a viewporter we use
//! `wl_surface.set_buffer_scale` with the integer scale. The same is done
//! for a GPU swapchain's frames, in `will_present`.
//!
//! # Configures
//!
//! A configure that changes the size is acked with the commit of the
//! first frame at that size, not when it comes (see `acks.rs`).
//!
//! # Clipboard, primary selection, drag and drop
//!
//! `wl_data_device` and `zwp_primary_selection_device_v1` of the first
//! seat (see `data_device.rs`). Copy: a source that offers every format of
//! the data (text under all text names); when another app pastes, we write
//! the data into its pipe ([`Transfer`]). Paste: the current selection
//! offer gets a pipe, and `wait_events` reads it as data arrives. A paste
//! while we own the clipboard is answered from memory. Drops and drags
//! out use the same pipes. Writing relies on SIGPIPE being ignored, as Rust
//! programs do by default (a C host must do the same).
//!
//! The drag icon is drawn at the window's scale; a viewport shows it at
//! its logical size (any scale), else the buffer scale does (integer
//! scales). See `data_device::icon_layout`. The compositor picks the drag
//! action from the modifier keys itself.
//!
//! # Popups
//!
//! `xdg_popup` with an `xdg_positioner`: below the anchor rectangle, and
//! the compositor flips or slides it to keep it on the screen (in the
//! output under the anchor). What the compositor asks of us, and how we
//! follow it:
//!
//! - The parent must be mapped (have shown a buffer) before the popup.
//!   A popup of a parent that has not drawn yet is queued: its surface
//!   exists, but `xdg_popup` is made and committed only when the parent
//!   shows a frame (`present`, `Window::frame_presented` after a GPU frame,
//!   or the parent's `wl_surface.enter`). Until its configure,
//!   `Window::is_ready` is false and `present` drops frames, because a
//!   buffer before the first configure kills the connection.
//! - A grab needs the serial of a recent press (we keep the serial of the
//!   input that came before `create_window`). Without one we do not ask,
//!   because the compositor would close the popup at once.
//! - The parent of a grabbing popup must be a toplevel or a grabbing popup.
//!   So a sub-menu of a grabbing menu grabs too, and a popup on a popup
//!   without a grab never grabs (`popup_grab`).
//! - With a grab the compositor closes popups on presses anywhere
//!   (`popup_done`), often all nested grabbing popups at once. Without
//!   one we close them on presses in our other windows (by the pointer
//!   focus); presses in other apps are not sent to us, so they cannot.
//! - Popups must be destroyed newest first; the app drops them in that
//!   order (a protocol error otherwise).
//! - The compositor may also close a popup for its own reasons (a
//!   workspace switch, the screen locks): `popup_done` too.
//!
//! # Input method
//!
//! `zwp_text_input_v3`. It is enabled while the focused window allows IME.
//! `preedit_string` and `commit_string` are kept until `done`, then
//! [`Preedit::update`] turns them into events. We never send surrounding
//! text, so `delete_surrounding_text` is ignored. The serial of `done` is
//! not checked: the protocol says to apply the text anyway.
//!
//! # Pointer lock
//!
//! `zwp_pointer_constraints_v1.lock_pointer` holds the pointer, and a
//! `zwp_relative_pointer_v1` (made for the time of the lock only, so its
//! events wake nobody otherwise) sends the motion; we pass on the values
//! without pointer acceleration. The lock is `oneshot`: when the
//! compositor ends it (the window lost the focus), it stays ended, and
//! the app gets `PointerLockChanged`. A `persistent` lock would come back
//! by itself when the pointer returns, in the middle of whatever the user
//! does then. The compositor does not hide the cursor of a locked
//! pointer, so we set an empty cursor while the lock is active (only with
//! `wp_cursor_shape_v1`: without it we could not bring the cursor back).
//! At unlock the pointer goes where it was (`set_cursor_position_hint`).
//!
//! # Touch
//!
//! `wl_touch` of the seat, when its capabilities have touch: each finger
//! comes as `Event::Pointer` with `PointerKind::Touch` and its own id (the
//! protocol's id plus 1, so it is never 0, the mouse's id). The position
//! is in surface coordinates, which are our logical pixels at any scale.
//! `up` has no position: the finger ends where it last moved
//! (`touch::Touches`). `cancel` (the compositor took the touches for a
//! gesture of its own) ends every finger with `PointerPhase::Cancelled`.
//! The moves of one finger merge while the app does not read them.
//!
//! # Not done yet
//!
//! - No client-side decorations. We ask for server-side ones
//!   (xdg-decoration). A compositor without that protocol shows no title bar.
//! - Without `wp_cursor_shape_v1` the cursor is left as it is.
//! - No pens: they come only through the tablet protocol
//!   (`zwp_tablet_v2`), which we do not speak yet.

mod acks;
mod data_device;
#[cfg(test)]
mod fake_compositor;
mod ffi;
mod io_log;
mod keyboard;
mod protocol;
mod transfer;

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_int, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use rf_util::time::Instant;
use std::time::Duration;

use self::acks::Acks;
use self::data_device::{DragOut, DropIn, Offer, Proto, Source};
use self::ffi::*;
use self::io_log::IoLog;
use self::keyboard::Keyboard;
use self::protocol as p;
use self::transfer::{Step, Transfer};
use super::clipboard::Want;
use super::ime::Preedit;
use super::linux_appearance::Watcher;
use super::touch::{Touches, push_move};
use super::frame_clock::{DisplayClock, FrameRecord, frame_interval};
use super::linux_sys::{CLOCK_MONOTONIC, POLLERR, POLLHUP, POLLIN, POLLOUT, PollFd, ShmMap, WakeFd, instant_of, poll_fds, read_mapped};
use super::{BackendImpl, WHEEL_NOTCH_PX, WakeImpl, WindowImpl, trace};
use crate::DamageRect;
use crate::{
    Backend, CursorIcon, DragAction, DragIcon, Error, Event, FrameSource, FrameTime, GesturePhase, Lifecycle, Material, MimeData, Modifiers,
    MouseButton, PointerKind, RawHandle, Selection, Subpixel, WheelSource, WindowDesc, WindowId,
};

/// `wl_shm` format code of ARGB8888.
const SHM_FORMAT_ARGB8888: u32 = 0;
/// A window never keeps more buffers than this.
const MAX_BUFFERS: usize = 8;

// ---------------------------------------------------------------------------
// Event capture (the only code that C calls)
// ---------------------------------------------------------------------------

/// Which object type an event came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Kind {
    Registry,
    WmBase,
    Seat,
    Pointer,
    Keyboard,
    Touch,
    Output,
    Surface,
    XdgSurface,
    Toplevel,
    Buffer,
    FrameCallback,
    FractionalScale,
    DataDevice,
    DataOffer,
    DataSource,
    TextInput,
    PrimaryDevice,
    PrimaryOffer,
    PrimarySource,
    Popup,
    Exported,
    LockedPointer,
    RelativePointer,
    Presentation,
    Feedback,
    BackgroundEffect,
}
const KINDS: [Kind; 27] = [
    Kind::Registry,
    Kind::WmBase,
    Kind::Seat,
    Kind::Pointer,
    Kind::Keyboard,
    Kind::Touch,
    Kind::Output,
    Kind::Surface,
    Kind::XdgSurface,
    Kind::Toplevel,
    Kind::Buffer,
    Kind::FrameCallback,
    Kind::FractionalScale,
    Kind::DataDevice,
    Kind::DataOffer,
    Kind::DataSource,
    Kind::TextInput,
    Kind::PrimaryDevice,
    Kind::PrimaryOffer,
    Kind::PrimarySource,
    Kind::Popup,
    Kind::Exported,
    Kind::LockedPointer,
    Kind::RelativePointer,
    Kind::Presentation,
    Kind::Feedback,
    Kind::BackgroundEffect,
];

impl Kind {
    /// The kind of the objects that events of this kind create (`new_id`
    /// arguments), if any.
    fn child(self) -> Option<Kind> {
        match self {
            Kind::DataDevice => Some(Kind::DataOffer),
            Kind::PrimaryDevice => Some(Kind::PrimaryOffer),
            _ => None,
        }
    }
}

/// How a compositor blurs what is behind a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlurWay {
    /// `ext-background-effect-v1`.
    BackgroundEffect,
    /// KDE's `org_kde_kwin_blur`.
    Kde,
}

/// One decoded event argument. Owns its data.
enum Arg {
    Int(i32),
    Uint(u32),
    /// A `wl_fixed_t`, already converted.
    Fixed(f32),
    Str(String),
    /// May be null.
    Obj(*mut wl_proxy),
    Array(Vec<u8>),
    /// Closed on drop, so an unhandled fd does not leak.
    Fd(OwnedFd),
}

/// One event, copied out of libwayland.
struct Raw {
    kind: Kind,
    proxy: *mut wl_proxy,
    opcode: u32,
    args: Vec<Arg>,
}

type RawQueue = RefCell<Vec<Raw>>;

/// `wl_proxy_add_dispatcher`.
type AddDispatcher = unsafe extern "C" fn(*mut wl_proxy, Dispatcher, *const c_void, *mut c_void) -> c_int;

/// What a proxy's dispatcher gets as its `implementation` pointer.
struct Tag {
    kind: Kind,
    queue: *const RawQueue,
    /// Tag for objects that this kind's events create, or null. They need a
    /// dispatcher at once: their first events follow in the same batch, and
    /// libwayland drops events of objects without one.
    child: *const Tag,
    add_dispatcher: AddDispatcher,
}

/// The queue and one tag per kind. Both are boxed, so their addresses stay
/// fixed while proxies point at them.
struct Capture {
    queue: Box<RawQueue>,
    tags: Box<[Tag]>,
}

impl Capture {
    fn new(add_dispatcher: AddDispatcher) -> Capture {
        let queue: Box<RawQueue> = Box::default();
        let mut tags: Box<[Tag]> =
            KINDS.iter().map(|&kind| Tag { kind, queue: &*queue, child: ptr::null(), add_dispatcher }).collect();
        let base = tags.as_mut_ptr();
        for (i, kind) in KINDS.iter().enumerate() {
            if let Some(child) = kind.child() {
                // SAFETY: both indexes are inside `tags` (KINDS has one entry
                // per kind, in order).
                unsafe { (*base.add(i)).child = base.add(child as usize) };
            }
        }
        Capture { queue, tags }
    }
}

/// Called by libwayland for every event of a proxy we listen to. Copies the
/// event into the queue of its connection. Never unwinds into C.
///
/// SAFETY (caller is libwayland): `implementation` is the `Tag` we passed to
/// `wl_proxy_add_dispatcher`. The tag and its queue live until after
/// `wl_display_disconnect` (see `Conn::drop`). `message` and `args` describe
/// one event and are valid for this call. Events only arrive inside
/// `wl_display_dispatch_pending` / `wl_display_roundtrip`, on our thread.
unsafe extern "C" fn dispatch(
    implementation: *const c_void,
    target: *mut c_void,
    opcode: u32,
    message: *const wl_message,
    args: *mut wl_argument,
) -> c_int {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: see the function comment. Each union field is read as the
        // type that the signature names for it.
        unsafe {
            let tag = &*(implementation as *const Tag);
            let signature = CStr::from_ptr((*message).signature).to_bytes();
            let mut out = Vec::with_capacity(signature.len());
            let mut i = 0;
            for &c in signature {
                let a = match c {
                    b'i' => Arg::Int((*args.add(i)).i),
                    b'u' => Arg::Uint((*args.add(i)).u),
                    b'f' => Arg::Fixed((*args.add(i)).f as f32 / 256.0),
                    b's' => {
                        let s = (*args.add(i)).s;
                        Arg::Str(if s.is_null() { String::new() } else { CStr::from_ptr(s).to_string_lossy().into_owned() })
                    }
                    b'o' => Arg::Obj((*args.add(i)).o),
                    b'n' => {
                        let o = (*args.add(i)).o;
                        if !o.is_null() && !tag.child.is_null() {
                            (tag.add_dispatcher)(o, dispatch, tag.child.cast(), ptr::null_mut());
                        }
                        Arg::Obj(o)
                    }
                    b'a' => {
                        let arr = (*args.add(i)).a;
                        Arg::Array(if arr.is_null() || (*arr).data.is_null() {
                            Vec::new()
                        } else {
                            std::slice::from_raw_parts((*arr).data as *const u8, (*arr).size).to_vec()
                        })
                    }
                    // The fd is ours from now on.
                    b'h' => Arg::Fd(OwnedFd::from_raw_fd((*args.add(i)).h)),
                    // Digits (since-version) and '?' (nullable) are not arguments.
                    _ => continue,
                };
                out.push(a);
                i += 1;
            }
            // The queue is only borrowed for a moment in `drain`, never
            // during dispatch. If it ever is, drop the event.
            if let Ok(mut q) = (*tag.queue).try_borrow_mut() {
                q.push(Raw { kind: tag.kind, proxy: target as *mut wl_proxy, opcode, args: out });
            }
        }
    }));
    0
}

// ---------------------------------------------------------------------------
// Argument helpers
// ---------------------------------------------------------------------------

fn int(i: i32) -> wl_argument {
    wl_argument { i }
}
fn uint(u: u32) -> wl_argument {
    wl_argument { u }
}
fn fixed(v: f64) -> wl_argument {
    wl_argument { f: (v * 256.0).round() as i32 }
}
fn obj(o: *mut wl_proxy) -> wl_argument {
    wl_argument { o }
}
/// Placeholder for the new object of a request.
fn new_id() -> wl_argument {
    wl_argument { o: ptr::null_mut() }
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Pure helpers (unit tested)
// ---------------------------------------------------------------------------

/// `wp_cursor_shape_device_v1.shape` value for a cursor.
fn cursor_shape(cursor: CursorIcon) -> u32 {
    match cursor {
        CursorIcon::Default => 1,
        CursorIcon::Pointer => 4,
        CursorIcon::Text => 9,
        CursorIcon::Move => 13,
        CursorIcon::ResizeHorizontal => 26,
        CursorIcon::ResizeVertical => 27,
        CursorIcon::ResizeNwse => 29,
        CursorIcon::ResizeNesw => 28,
        CursorIcon::Grab => 16,
        CursorIcon::Grabbing => 17,
        CursorIcon::NotAllowed => 15,
        CursorIcon::Crosshair => 8,
    }
}

/// Linux evdev button code to our button.
fn mouse_button(code: u32) -> MouseButton {
    match code {
        0x110 => MouseButton::Left,
        0x111 => MouseButton::Right,
        0x112 => MouseButton::Middle,
        other => MouseButton::Other(other as u16),
    }
}

/// Size in buffer pixels that the compositor expects for a logical length
/// at a scale given in 1/120 steps: rounded half up, as the
/// fractional-scale protocol says.
/// Whether a popup takes an `xdg_popup` grab. `wanted`: the app asked for
/// it; `parent_grab`: `None` for a normal parent window, else whether the
/// parent popup grabs; `can`: there is a seat and an input serial.
///
/// The protocol's rules: the parent of a grabbing popup must be a normal
/// window or a grabbing popup (else the connection dies), and a grab
/// without a recent input serial is refused (the popup closes at once).
/// Sub-menus of a grabbing menu always grab, so the input moves into them.
fn popup_grab(wanted: bool, parent_grab: Option<bool>, can: bool) -> bool {
    let grab = match parent_grab {
        None => wanted,
        Some(parent) => parent,
    };
    grab && can
}

/// The xdg-desktop-portal's name for an exported surface handle.
fn portal_handle(handle: &str) -> String {
    format!("wayland:{handle}")
}

fn round_scale120(logical: u32, scale120: u32) -> u32 {
    ((logical as u64 * scale120 as u64 + 60) / 120).max(1) as u32
}

/// How the compositor shows a frame's buffer: what `before_frame` tells
/// the viewport, and whether the frame answers the configure that waits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FrameMap {
    /// `wp_viewport.set_source`: the part of the buffer to show, in
    /// buffer pixels. `None`: all of it (-1 to the compositor).
    source: Option<[u32; 4]>,
    /// `wp_viewport.set_destination`: the size of the surface in logical
    /// pixels.
    destination: (u32, u32),
    /// The frame is at the window's size: its commit answers the last
    /// configure (the ack goes with it).
    fits: bool,
}

/// How a `buffer` (device pixels) is shown on a window of `logical` size
/// at `scale120` (1/120 steps).
///
/// The rule: **a buffer is never shown at a size it was not drawn for.**
/// The viewport scales the buffer to the destination, so a destination
/// that does not belong to the buffer stretches it: a frame drawn for the
/// old, smaller size would show larger than it should, until the next
/// frame (a "ghost"). So:
///
/// - A frame at the window's size (`ceil(logical * scale)`, what
///   `Window::physical_size` gives) is shown at the logical size. When the
///   compositor expects the rounded size, it is cropped to that, so one
///   buffer pixel is one screen pixel.
/// - A frame of any other size (drawn before the window changed: it was
///   on its way while a configure came) is shown at its own size, its
///   pixels divided by the scale. It does not answer the configure.
fn frame_map(buffer: (u32, u32), logical: (u32, u32), scale120: u32) -> FrameMap {
    let scale120 = scale120.max(1);
    let expected = crate::physical_size(logical.0, logical.1, scale120 as f32 / 120.0);
    if buffer == expected {
        let crop = (round_scale120(logical.0, scale120), round_scale120(logical.1, scale120));
        let source = (crop.0 <= buffer.0 && crop.1 <= buffer.1 && crop != buffer).then_some([0, 0, crop.0, crop.1]);
        return FrameMap { source, destination: logical, fits: true };
    }
    // its own size in logical pixels (rounded, at least 1)
    let own = |px: u32| ((px as u64 * 120 + scale120 as u64 / 2) / scale120 as u64).max(1) as u32;
    FrameMap { source: None, destination: (own(buffer.0), own(buffer.1)), fits: false }
}

/// Scroll events of one pointer frame, per axis (0 = vertical, 1 = horizontal).
#[derive(Default, Clone, Copy)]
struct AxisFrame {
    /// Sum of `axis` values (already logical pixels).
    px: [f32; 2],
    /// Sum of `axis_value120` (120 = one notch).
    v120: [i32; 2],
    /// Sum of `axis_discrete` (1 = one notch). Older seats only.
    discrete: [i32; 2],
    /// `axis_source` of the frame: 0 wheel, 1 finger, 2 continuous, 3 wheel tilt.
    source: Option<u32>,
    /// An `axis_stop` came: the fingers left the touchpad.
    stop: bool,
}

/// `wl_pointer.axis_source` of a touchpad.
const AXIS_SOURCE_FINGER: u32 = 1;

impl AxisFrame {
    /// `(dx, dy)` in logical pixels. Wheels use a fixed step per notch,
    /// touchpads use the pixel values.
    fn deltas(&self) -> (f32, f32) {
        let axis = |i: usize| {
            if self.v120[i] != 0 {
                self.v120[i] as f32 / 120.0 * WHEEL_NOTCH_PX
            } else if self.discrete[i] != 0 {
                self.discrete[i] as f32 * WHEEL_NOTCH_PX
            } else {
                self.px[i]
            }
        };
        (axis(1), axis(0))
    }

    /// What sent the frame: notches are a wheel, `finger` and `continuous`
    /// (a pointing stick) follow exactly.
    fn source(&self) -> WheelSource {
        match self.source {
            _ if self.v120 != [0, 0] || self.discrete != [0, 0] => WheelSource::Wheel,
            Some(0 | 3) => WheelSource::Wheel,
            Some(_) => WheelSource::Touchpad,
            None => WheelSource::Unknown,
        }
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// Interface tables that libwayland-client exports as data symbols.
struct CoreInterfaces {
    registry: *const wl_interface,
    compositor: *const wl_interface,
    surface: *const wl_interface,
    shm: *const wl_interface,
    shm_pool: *const wl_interface,
    buffer: *const wl_interface,
    seat: *const wl_interface,
    pointer: *const wl_interface,
    keyboard: *const wl_interface,
    touch: *const wl_interface,
    output: *const wl_interface,
    callback: *const wl_interface,
    data_device_manager: *const wl_interface,
    data_device: *const wl_interface,
    data_source: *const wl_interface,
    region: *const wl_interface,
}

struct Output {
    proxy: *mut wl_proxy,
    /// Name in the registry, for `global_remove`.
    global: u32,
    scale: i32,
    subpixel: Subpixel,
    /// The refresh rate of the current mode in 1/1000 Hz, 0 when unknown.
    refresh_mhz: i32,
}

/// The stripe layout from a `wl_output` geometry event. The event tells the
/// layout of the panel itself: on a rotated or flipped output the stripes
/// run another way, so nothing is claimed there.
fn output_subpixel(subpixel: i32, transform: i32) -> Subpixel {
    use p::wl_output as o;
    match subpixel {
        _ if transform != o::TRANSFORM_NORMAL => Subpixel::Unknown,
        o::SUBPIXEL_NONE => Subpixel::None,
        o::SUBPIXEL_HORIZONTAL_RGB => Subpixel::Rgb,
        o::SUBPIXEL_HORIZONTAL_BGR => Subpixel::Bgr,
        o::SUBPIXEL_VERTICAL_RGB => Subpixel::VerticalRgb,
        o::SUBPIXEL_VERTICAL_BGR => Subpixel::VerticalBgr,
        _ => Subpixel::Unknown,
    }
}

struct ShmBuffer {
    proxy: *mut wl_proxy,
    map: ShmMap,
    width: u32,
    height: u32,
    /// The compositor is still reading it.
    busy: bool,
    /// Wrong size now. Destroy when the compositor releases it.
    stale: bool,
    /// The boxes where this buffer differs from the newest frame. `None`:
    /// anywhere (a new buffer). The window has two or three buffers in
    /// turns, so a buffer is one or two frames behind when it is used again.
    behind: Option<Vec<DamageRect>>,
}

/// A buffer that is more boxes behind than this is copied whole.
const MAX_BEHIND: usize = 64;

struct Win {
    id: WindowId,
    surface: *mut wl_proxy,
    xdg_surface: *mut wl_proxy,
    /// Null for popups.
    toplevel: *mut wl_proxy,
    /// `xdg_popup` of a popup, else null (also while it is queued).
    popup: *mut wl_proxy,
    /// A popup: its parent, and whether it holds an `xdg_popup` grab.
    popup_of: Option<(WindowId, bool)>,
    /// A popup that waits for its parent's first frame, with the input
    /// serial for its grab (see `open_queued_popups`).
    queued: Option<(crate::Popup, u32)>,
    /// A buffer was committed (by `present`, a GPU swapchain, or the
    /// compositor shows the surface on an output).
    mapped: bool,
    /// `CloseRequested` was sent (a popup is closed only once).
    close_sent: bool,
    /// `zxdg_exported_v2` of a toplevel, once `export_handle` asked.
    exported: *mut wl_proxy,
    /// Its handle for other processes, as `wayland:<handle>`.
    export_handle: Option<String>,
    /// Null when the compositor has no viewporter.
    viewport: *mut wl_proxy,
    fractional: *mut wl_proxy,
    decoration: *mut wl_proxy,
    /// `WindowDesc::transparent`.
    transparent: bool,
    /// The material asked for (`Window::set_material`).
    material: Material,
    /// The blur behind the surface: `ext_background_effect_surface_v1`,
    /// or `org_kde_kwin_blur`. Null without one.
    effect: *mut wl_proxy,
    kde_blur: *mut wl_proxy,
    /// Logical size.
    width: u32,
    height: u32,
    /// Size from the last `xdg_toplevel.configure`, used at `xdg_surface.configure`.
    pending_size: Option<(u32, u32)>,
    configured: bool,
    /// The configure that waits for its ack: it goes with the commit of
    /// the first frame at its size (see `acks.rs`).
    acks: Acks,
    /// What `before_frame` told the viewport (or the buffer scale) last:
    /// buffer size, logical size, scale. The state stays until changed.
    mapping: Option<[u32; 5]>,
    /// Scale from `wp_fractional_scale_v1`, in 1/120 steps.
    scale120: Option<u32>,
    /// Scale from `wl_surface.preferred_buffer_scale`.
    preferred_scale: Option<i32>,
    /// Outputs the surface is on (for the scale on old compositors).
    outputs: Vec<*mut wl_proxy>,
    /// The last `Resized` we sent: width, height, scale in 1/120 steps.
    announced: Option<(u32, u32, u32)>,
    buffers: Vec<ShmBuffer>,
    /// The size (device pixels) of the frame the compositor has.
    shown: Option<(u32, u32)>,
    /// Pending `wl_surface.frame` callback, or null.
    frame_callback: *mut wl_proxy,
    /// The frame clock: frame callbacks drive it (`Window::request_frame`).
    clock: DisplayClock,
    /// `wp_presentation_feedback` of frames on their way to the screen,
    /// each with the clock's record of its frame and its number.
    feedbacks: Vec<(*mut wl_proxy, FrameRecord, u64)>,
    /// Counts the frames that `watch_frame` was called for.
    frame_count: u64,
    /// `watch_frame` was called and the frame's commit has not been
    /// seen yet: a second call for the same frame does nothing.
    watching: bool,
    /// A `RedrawRequested` is owed.
    redraw: bool,
    cursor: CursorIcon,
    ime_allowed: bool,
    /// Caret area for the input method (logical px): x, y, width, height.
    ime_area: Option<[i32; 4]>,
    /// The compositor says the window fills the screen (configure states).
    fullscreen: bool,
    /// Minimized by `set_visible(false)`, until the next activation.
    hidden: bool,
    /// The compositor says the window is maximized (configure states).
    maximized: bool,
    /// The compositor says nobody can see the window (the `suspended`
    /// state of xdg-shell 6: minimized, on another workspace, covered).
    suspended: bool,
    /// What the app was told last: `Lifecycle::Shown` (true) or `Hidden`.
    told_shown: bool,
}


/// State of `zwp_text_input_v3`.
#[derive(Default)]
struct TextInput {
    /// Window that has text input focus (`enter` .. `leave`).
    focus: Option<WindowId>,
    /// We sent `enable` since the last `enter`.
    enabled: bool,
    /// The caret area we sent since `enable`.
    sent_area: Option<[i32; 4]>,
    /// Pre-edit and commit received since the last `done`.
    pending_preedit: Option<(String, i32, i32)>,
    pending_commit: Option<String>,
    preedit: Preedit,
}

/// A pointer lock (`Window::set_pointer_lock`). One at a time: a seat has
/// one pointer.
struct PointerLock {
    window: WindowId,
    /// `zwp_locked_pointer_v1`.
    locked: *mut wl_proxy,
    /// `zwp_relative_pointer_v1`: the motion while locked.
    relative: *mut wl_proxy,
    /// The compositor holds the pointer now (`locked` came, `unlocked`
    /// did not).
    active: bool,
    /// Where the pointer was in the window when the lock became active.
    at: Option<(f32, f32)>,
}

struct Repeat {
    window: WindowId,
    keycode: u32,
    next: Instant,
}

/// One Wayland connection with all its objects. Shared (same thread) by the
/// backend and its windows.
struct Conn {
    display: *mut wl_display,
    core: CoreInterfaces,
    registry: *mut wl_proxy,
    compositor: *mut wl_proxy,
    shm: *mut wl_proxy,
    wm_base: *mut wl_proxy,
    seat: *mut wl_proxy,
    viewporter: *mut wl_proxy,
    /// `wp_presentation` (when frames were on the screen), or null.
    presentation: *mut wl_proxy,
    /// The system clock of the presentation times (a `clockid_t`).
    presentation_clock: c_int,
    fractional_manager: *mut wl_proxy,
    decoration_manager: *mut wl_proxy,
    cursor_manager: *mut wl_proxy,
    /// `ext_background_effect_manager_v1`, or null, and what it can do
    /// (its `capabilities` event).
    effect_manager: *mut wl_proxy,
    effect_capabilities: u32,
    /// The seat's devices (`wl_seat.capabilities`: 1 pointer, 4 touch),
    /// `None` before the seat said: CSS `@media (pointer)` and the like.
    seat_caps: Option<u32>,
    /// `org_kde_kwin_blur_manager`, or null.
    kde_blur_manager: *mut wl_proxy,
    /// `zxdg_exporter_v2` (xdg-foreign), or null.
    exporter: *mut wl_proxy,
    /// `zwp_pointer_constraints_v1` and `zwp_relative_pointer_manager_v1`
    /// (the pointer lock needs both), or null.
    pointer_constraints: *mut wl_proxy,
    relative_manager: *mut wl_proxy,
    lock: Option<PointerLock>,
    pointer: *mut wl_proxy,
    keyboard: *mut wl_proxy,
    /// `wl_touch` of the seat, or null.
    touch: *mut wl_proxy,
    /// The fingers that are down.
    touches: Touches,
    cursor_device: *mut wl_proxy,
    data_manager: *mut wl_proxy,
    data_device: *mut wl_proxy,
    primary_manager: *mut wl_proxy,
    primary_device: *mut wl_proxy,
    text_input_manager: *mut wl_proxy,
    text_input: *mut wl_proxy,
    outputs: Vec<Output>,
    windows: Vec<Win>,
    /// Events ready for `wait_events`.
    events: Vec<Event>,
    pointer_focus: Option<WindowId>,
    pointer_pos: (f32, f32),
    /// Serial of the last `wl_pointer.enter`; cursor changes need it.
    enter_serial: u32,
    axis: AxisFrame,
    /// Fingers are scrolling on the touchpad: `ScrollPhase` began and has not ended.
    finger_scroll: bool,
    keyboard_focus: Option<WindowId>,
    mods: Modifiers,
    repeat: Option<Repeat>,
    /// Keys per second; 0 turns repeat off.
    repeat_rate: i32,
    /// Milliseconds before the first repeat.
    repeat_delay: i32,
    /// Serial of the last key press, click or keyboard enter. Setting the
    /// clipboard needs it.
    input_serial: u32,
    /// Serial of the last button press, and how many buttons are down
    /// (`start_drag` needs a held button).
    button_serial: u32,
    buttons_down: u32,
    /// Offers announced by the devices that are not used yet.
    offers: Vec<Offer>,
    /// What the clipboard and the primary selection hold now (another
    /// app's or our own offer), by `data_device::index`.
    selections: [Option<Offer>; 2],
    /// Our data while we own the clipboard or the primary selection.
    sources: [Option<Source>; 2],
    /// A drag over one of our windows.
    drop_in: Option<DropIn>,
    /// A drop whose data is being read.
    dropping: Option<DropIn>,
    /// A drag out of one of our windows.
    drag_out: Option<DragOut>,
    transfers: Vec<Transfer>,
    /// Reused for every `poll`.
    poll_set: Vec<PollFd>,
    /// Wake from sleep, low memory and the network (`linux_life`).
    life: super::linux_life::SystemWatch,
    /// `RF_PLATFORM_LOG`: how the socket is read (see `io_log.rs`).
    io: IoLog,
    ime: TextInput,
    /// The connection broke. Nothing works any more, but nothing crashes.
    dead: bool,
    wake: Arc<WakeFd>,
    // Drop order matters from here on: `Conn::drop` disconnects first, then
    // these fields go. xkb state, then the capture queue, then the library.
    xkb: Keyboard,
    capture: Capture,
    wl: WaylandLib,
}

impl Conn {
    // -- requests -----------------------------------------------------------

    /// Sends a request that creates nothing. Does nothing for a null proxy.
    fn send(&self, proxy: *mut wl_proxy, opcode: u32, args: &mut [wl_argument]) {
        if proxy.is_null() {
            return;
        }
        // SAFETY: `proxy` is a live proxy of this connection. `opcode` and
        // `args` match a request of its interface (opcodes come from
        // `protocol.rs`, argument lists are written next to each call).
        unsafe {
            let v = (self.wl.wl_proxy_get_version)(proxy);
            (self.wl.wl_proxy_marshal_array_flags)(proxy, opcode, ptr::null(), v, 0, args.as_mut_ptr());
        }
    }

    /// Sends a request that creates an object of `interface`. `args` holds
    /// `new_id()` at the place of the new object. Returns null on failure.
    fn send_new(
        &self,
        proxy: *mut wl_proxy,
        opcode: u32,
        interface: *const wl_interface,
        version: Option<u32>,
        args: &mut [wl_argument],
    ) -> *mut wl_proxy {
        if proxy.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: as in `send`. `interface` is a valid static table.
        unsafe {
            let v = version.unwrap_or_else(|| (self.wl.wl_proxy_get_version)(proxy));
            (self.wl.wl_proxy_marshal_array_flags)(proxy, opcode, interface, v, 0, args.as_mut_ptr())
        }
    }

    /// Sends a destructor request without arguments and frees the proxy.
    fn send_destroy(&self, proxy: *mut wl_proxy, opcode: u32) {
        if proxy.is_null() {
            return;
        }
        // SAFETY: as in `send`. The proxy is not used after this call:
        // callers null their copy.
        unsafe {
            let v = (self.wl.wl_proxy_get_version)(proxy);
            (self.wl.wl_proxy_marshal_array_flags)(proxy, opcode, ptr::null(), v, WL_MARSHAL_FLAG_DESTROY, ptr::null_mut());
        }
    }

    /// Frees a proxy that has no destructor request (or whose server side
    /// we do not care about).
    fn free_proxy(&self, proxy: *mut wl_proxy) {
        if !proxy.is_null() {
            // SAFETY: live proxy, not used afterwards.
            unsafe { (self.wl.wl_proxy_destroy)(proxy) };
        }
    }

    /// Routes the events of `proxy` to the capture queue.
    fn listen(&self, proxy: *mut wl_proxy, kind: Kind) {
        if proxy.is_null() {
            return;
        }
        let tag: *const Tag = &self.capture.tags[kind as usize];
        // SAFETY: live proxy without a listener yet. The tag outlives the
        // proxy (see `Capture` and `Conn::drop`).
        unsafe { (self.wl.wl_proxy_add_dispatcher)(proxy, dispatch, tag.cast(), ptr::null_mut()) };
    }

    fn version(&self, proxy: *mut wl_proxy) -> u32 {
        if proxy.is_null() {
            return 0;
        }
        // SAFETY: live proxy.
        unsafe { (self.wl.wl_proxy_get_version)(proxy) }
    }

    fn flush(&self) {
        // SAFETY: the display is valid until `Conn::drop`.
        unsafe { (self.wl.wl_display_flush)(self.display) };
    }

    // -- event pump ---------------------------------------------------------

    /// Handles everything the capture queue holds.
    fn drain(&mut self) {
        loop {
            let batch = std::mem::take(&mut *self.capture.queue.borrow_mut());
            if batch.is_empty() {
                return;
            }
            for raw in batch {
                self.handle(raw);
            }
        }
    }

    /// Runs the callbacks of events that libwayland already read.
    fn dispatch_pending(&mut self) {
        if self.dead {
            return;
        }
        // the event handlers run here: not waiting any more
        rf_trace::zone!("loop.dispatch");
        // SAFETY: valid display. No Rust borrow of the capture queue is
        // alive, so `dispatch` may push into it.
        let n = unsafe { (self.wl.wl_display_dispatch_pending)(self.display) };
        self.drain();
        if n < 0 {
            self.connection_lost();
        }
    }

    /// Sends pending requests and waits until the server has answered them.
    fn roundtrip(&mut self) -> Result<(), Error> {
        // SAFETY: as in `dispatch_pending`.
        let n = unsafe { (self.wl.wl_display_roundtrip)(self.display) };
        self.drain();
        if n < 0 {
            self.connection_lost();
            return Err(self.lost_error());
        }
        Ok(())
    }

    fn lost_error(&self) -> Error {
        // SAFETY: valid display.
        let code = unsafe { (self.wl.wl_display_get_error)(self.display) };
        Error(format!("Wayland connection lost: {}", std::io::Error::from_raw_os_error(code)))
    }

    fn connection_lost(&mut self) {
        if self.dead {
            return;
        }
        self.dead = true;
        self.repeat = None;
        trace!("wayland: connection lost");
        for w in &self.windows {
            self.events.push(Event::CloseRequested { window: w.id });
        }
    }

    /// Waits for the display socket, the waker or a clipboard pipe, at most
    /// `wait`, and reads what arrived. Returns true when the waker fired.
    fn poll(&mut self, wait: Option<Duration>) -> bool {
        // [display, waker, transfers...]. The display fd stays -1 (ignored
        // by poll) when the connection is dead.
        let mut display = PollFd { fd: -1, events: POLLIN, revents: 0 };
        let mut reading = false;
        if !self.dead {
            // SAFETY: valid display. prepare_read fails while events wait in
            // the queue; dispatch them and try again, as the libwayland
            // docs say.
            unsafe {
                while (self.wl.wl_display_prepare_read)(self.display) != 0 {
                    if (self.wl.wl_display_dispatch_pending)(self.display) < 0 {
                        self.drain();
                        self.connection_lost();
                        return false;
                    }
                }
            }
            // From here we must call read_events or cancel_read exactly once.
            if !self.capture.queue.borrow().is_empty() {
                // SAFETY: matches the prepare_read above.
                unsafe { (self.wl.wl_display_cancel_read)(self.display) };
                self.drain();
                return false;
            }
            // SAFETY: valid display.
            let flushed = unsafe { (self.wl.wl_display_flush)(self.display) };
            if flushed < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock {
                    // The socket is full: the compositor has not read our
                    // requests yet. Wait until it can take more, and read
                    // meanwhile (POLLIN stays on): a compositor that waits
                    // for us to read its events before it reads ours must
                    // not wait for ever. libwayland keeps the requests that
                    // did not fit and sends them with the next flush.
                    display.events |= POLLOUT;
                    self.io.full();
                } else {
                    // SAFETY: matches the prepare_read above.
                    unsafe { (self.wl.wl_display_cancel_read)(self.display) };
                    self.connection_lost();
                    return false;
                }
            }
            // SAFETY: valid display.
            display.fd = unsafe { (self.wl.wl_display_get_fd)(self.display) };
            reading = true;
        }
        let mut fds = std::mem::take(&mut self.poll_set);
        fds.clear();
        fds.push(display);
        fds.push(PollFd { fd: self.wake.raw(), events: POLLIN, revents: 0 });
        fds.extend(self.transfers.iter().map(Transfer::poll_fd));
        self.life.add_fds(&mut fds);
        poll_fds(&mut fds, wait);
        let (display, woken) = (fds[0].revents, fds[1].revents & POLLIN != 0);
        self.life.take(&fds, &mut self.events);
        self.poll_set = fds;
        if reading {
            // SAFETY: each branch ends the prepare_read above exactly once.
            unsafe {
                if display & POLLIN != 0 {
                    if (self.wl.wl_display_read_events)(self.display) < 0 {
                        self.connection_lost();
                    }
                    self.io.read(Instant::now());
                } else {
                    (self.wl.wl_display_cancel_read)(self.display);
                    if display & (POLLERR | POLLHUP) != 0 {
                        self.connection_lost();
                    }
                }
            }
        }
        if woken {
            self.wake.drain();
        }
        self.step_transfers(Instant::now());
        woken
    }

    /// Moves clipboard data that is ready and ends finished or timed out
    /// transfers. Never waits.
    fn step_transfers(&mut self, now: Instant) {
        let events = &mut self.events;
        let mut dropped = false;
        self.transfers.retain_mut(|t| match t.step(now) {
            Step::Busy => true,
            Step::Done(ev) => {
                dropped |= matches!(ev, Some(Event::Drop { .. }));
                events.extend(ev);
                false
            }
        });
        if dropped {
            self.finish_drop();
        }
    }

    /// When the next transfer gives up, if any.
    fn transfer_deadline(&self) -> Option<Instant> {
        self.transfers.iter().map(Transfer::deadline).min()
    }

    /// Queues `RedrawRequested` for windows that asked and are not waiting
    /// for a frame callback.
    fn collect_redraws(&mut self) {
        for w in &mut self.windows {
            if w.redraw && w.configured && w.frame_callback.is_null() {
                w.redraw = false;
                self.events.push(Event::RedrawRequested { window: w.id });
            }
        }
    }

    /// Emits a repeated key when its timer is due.
    fn fire_repeat(&mut self, now: Instant) {
        let Some(r) = &mut self.repeat else { return };
        if now < r.next || self.repeat_rate <= 0 {
            return;
        }
        let step = Duration::from_secs_f64(1.0 / self.repeat_rate as f64);
        r.next += step;
        if r.next < now {
            // We fell behind (the app was busy). Do not send a burst.
            r.next = now + step;
        }
        let (window, keycode) = (r.window, r.keycode);
        self.key_pressed(window, keycode, true);
    }

    fn key_pressed(&mut self, window: WindowId, keycode: u32, repeat: bool) {
        let (key, sym) = self.xkb.key(keycode);
        let mods = self.mods;
        self.events.push(Event::Key { window, key, pressed: true, repeat, mods });
        // Ctrl/Alt/Logo combinations are shortcuts, not text.
        let text = self.xkb.text(keycode, sym, !repeat);
        if let Some(text) = text
            && !(mods.ctrl || mods.alt || mods.logo)
        {
            self.events.push(Event::Text { window, text });
        }
    }

    // -- lookups ------------------------------------------------------------

    fn win_index(&self, id: WindowId) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    fn win_by(&self, pick: impl Fn(&Win) -> *mut wl_proxy, proxy: *mut wl_proxy) -> Option<usize> {
        if proxy.is_null() {
            return None;
        }
        self.windows.iter().position(|w| pick(w) == proxy)
    }

    // -- scale and size -----------------------------------------------------

    /// The scale of a window in 1/120 steps.
    fn scale120(&self, w: &Win) -> u32 {
        if !w.viewport.is_null()
            && let Some(s) = w.scale120
        {
            return s.max(1);
        }
        120 * self.integer_scale(w)
    }

    /// The integer scale: what the compositor prefers, or the largest scale
    /// of the outputs the window is on.
    /// The stripe layout of the outputs the window is on, when they agree.
    fn subpixel(&self, w: &Win) -> Subpixel {
        let mut on = self.outputs.iter().filter(|o| w.outputs.contains(&o.proxy)).map(|o| o.subpixel);
        match on.next() {
            Some(first) if on.all(|s| s == first) => first,
            _ => Subpixel::Unknown,
        }
    }

    fn integer_scale(&self, w: &Win) -> u32 {
        let s = w.preferred_scale.unwrap_or_else(|| {
            self.outputs.iter().filter(|o| w.outputs.contains(&o.proxy)).map(|o| o.scale).max().unwrap_or(1)
        });
        s.clamp(1, 16) as u32
    }

    /// Sends `Resized` (and asks for a redraw) when size or scale changed
    /// since the last time. True when it did.
    fn announce(&mut self, i: usize) -> bool {
        let w = &self.windows[i];
        if !w.configured {
            return false;
        }
        let now = (w.width, w.height, self.scale120(w));
        if w.announced == Some(now) {
            return false;
        }
        let (id, stale_callback) = (w.id, w.frame_callback);
        trace!("wayland: window {} is {}x{} at scale {}", id.0, now.0, now.1, now.2 as f32 / 120.0);
        // Do not wait for the old frame callback: the new size should show
        // as soon as possible.
        self.free_proxy(stale_callback);
        let w = &mut self.windows[i];
        w.frame_callback = ptr::null_mut();
        w.clock.reset();
        w.announced = Some(now);
        w.redraw = true;
        self.events.push(Event::Resized { window: id, width: now.0, height: now.1, scale: now.2 as f32 / 120.0 });
        true
    }

    fn announce_all(&mut self) {
        for i in 0..self.windows.len() {
            self.announce(i);
        }
    }

    // -- event handling -----------------------------------------------------

    fn handle(&mut self, raw: Raw) {
        match raw.kind {
            Kind::Registry => self.on_registry(raw),
            Kind::WmBase => {
                if let (p::xdg_wm_base::EV_PING, [Arg::Uint(serial)]) = (raw.opcode, raw.args.as_slice()) {
                    self.send(self.wm_base, p::xdg_wm_base::REQ_PONG, &mut [uint(*serial)]);
                }
            }
            Kind::Seat => self.on_seat(raw),
            Kind::Pointer => self.on_pointer(raw),
            Kind::Keyboard => self.on_keyboard(raw),
            Kind::Touch => self.on_touch(raw),
            Kind::Output => {
                let output = self.outputs.iter_mut().find(|o| o.proxy == raw.proxy);
                match (raw.opcode, raw.args.as_slice()) {
                    (p::wl_output::EV_SCALE, [Arg::Int(scale)]) => {
                        if let Some(o) = output {
                            o.scale = *scale;
                        }
                        self.announce_all();
                    }
                    // flags (1: the current mode), width, height, refresh in mHz
                    (p::wl_output::EV_MODE, [Arg::Uint(flags), _, _, Arg::Int(refresh)]) if flags & 1 != 0 => {
                        if let Some(o) = output {
                            o.refresh_mhz = *refresh;
                        }
                    }
                    // x, y, physical width and height, subpixel, make, model, transform
                    (p::wl_output::EV_GEOMETRY, [_, _, _, _, Arg::Int(subpixel), _, _, Arg::Int(transform)]) => {
                        if let Some(o) = output {
                            o.subpixel = output_subpixel(*subpixel, *transform);
                        }
                    }
                    _ => {}
                }
            }
            Kind::Surface => self.on_surface(raw),
            Kind::XdgSurface => self.on_xdg_surface(raw),
            Kind::Toplevel => self.on_toplevel(raw),
            Kind::Buffer => self.on_buffer_release(raw.proxy),
            Kind::FrameCallback => {
                if let Some(i) = self.win_by(|w| w.frame_callback, raw.proxy) {
                    trace!("wayland: frame callback for window {}", self.windows[i].id.0);
                    self.free_proxy(raw.proxy);
                    let w = &mut self.windows[i];
                    w.frame_callback = ptr::null_mut();
                    // the compositor starts a new frame: the app may draw
                    if w.clock.source() == FrameSource::Display
                        && let Some(time) = w.clock.display_frame(Instant::now())
                    {
                        self.events.push(Event::Frame { window: w.id, time });
                    }
                }
            }
            Kind::FractionalScale => {
                if let [Arg::Uint(scale)] = raw.args.as_slice()
                    && let Some(i) = self.win_by(|w| w.fractional, raw.proxy)
                {
                    self.windows[i].scale120 = Some(*scale);
                    self.announce(i);
                }
            }
            Kind::BackgroundEffect => {
                if let (p::ext_background_effect_manager_v1::EV_CAPABILITIES, [Arg::Uint(flags)]) = (raw.opcode, raw.args.as_slice()) {
                    // the compositor can blur now, or no more: every window follows
                    self.effect_capabilities = *flags;
                    for i in 0..self.windows.len() {
                        self.apply_material(i);
                    }
                }
            }
            Kind::DataDevice => self.on_device(Proto::Data, raw),
            Kind::DataOffer => self.on_offer(Proto::Data, raw),
            Kind::DataSource => self.on_source(Proto::Data, raw),
            Kind::PrimaryDevice => self.on_device(Proto::Primary, raw),
            Kind::PrimaryOffer => self.on_offer(Proto::Primary, raw),
            Kind::PrimarySource => self.on_source(Proto::Primary, raw),
            Kind::TextInput => self.on_text_input(raw),
            Kind::Popup => self.on_popup(raw),
            Kind::Presentation => {
                if let (p::wp_presentation::EV_CLOCK_ID, [Arg::Uint(clock)]) = (raw.opcode, raw.args.as_slice()) {
                    self.presentation_clock = *clock as c_int;
                }
            }
            Kind::Feedback => self.on_feedback(raw),
            Kind::Exported => {
                if let (p::zxdg_exported_v2::EV_HANDLE, [Arg::Str(handle)]) = (raw.opcode, raw.args.as_slice())
                    && let Some(i) = self.win_by(|w| w.exported, raw.proxy)
                {
                    self.windows[i].export_handle = Some(portal_handle(handle));
                }
            }
            Kind::LockedPointer => self.on_locked_pointer(raw),
            Kind::RelativePointer => {
                // utime_hi, utime_lo, dx, dy, dx_unaccel, dy_unaccel
                if let (p::zwp_relative_pointer_v1::EV_RELATIVE_MOTION, [_, _, _, _, Arg::Fixed(dx), Arg::Fixed(dy)]) = (raw.opcode, raw.args.as_slice())
                    && let Some(lock) = self.lock.as_ref().filter(|l| l.active && l.relative == raw.proxy)
                {
                    super::push_event(&mut self.events, Event::PointerDelta { window: lock.window, dx: *dx, dy: *dy });
                }
            }
        }
    }

    // -- pointer lock -------------------------------------------------------

    fn pointer_locked(&self, id: WindowId) -> bool {
        self.lock.as_ref().is_some_and(|l| l.window == id)
    }

    /// See `Window::set_pointer_lock`. True when the lock is asked for (the
    /// compositor confirms with `locked`) or held already.
    fn lock_pointer(&mut self, id: WindowId) -> bool {
        if self.pointer_locked(id) {
            return true;
        }
        let Some(i) = self.win_index(id) else { return false };
        if self.dead || self.pointer.is_null() || self.pointer_constraints.is_null() || self.relative_manager.is_null() {
            return false;
        }
        // the lock of another window ends: there is one pointer
        self.end_lock(true);
        // zwp_pointer_constraints_v1.lock_pointer(id: new_id, surface: object,
        //     pointer: object, region: ?object, lifetime: uint)
        // No region: the whole surface.
        let lifetime = uint(p::zwp_pointer_constraints_v1::LIFETIME_ONESHOT);
        let args = &mut [new_id(), obj(self.windows[i].surface), obj(self.pointer), obj(ptr::null_mut()), lifetime];
        let locked =
            self.send_new(self.pointer_constraints, p::zwp_pointer_constraints_v1::REQ_LOCK_POINTER, &p::zwp_locked_pointer_v1::INTERFACE.0, None, args);
        if locked.is_null() {
            return false;
        }
        self.listen(locked, Kind::LockedPointer);
        // zwp_relative_pointer_manager_v1.get_relative_pointer(id: new_id, pointer: object)
        let relative = self.send_new(
            self.relative_manager,
            p::zwp_relative_pointer_manager_v1::REQ_GET_RELATIVE_POINTER,
            &p::zwp_relative_pointer_v1::INTERFACE.0,
            None,
            &mut [new_id(), obj(self.pointer)],
        );
        self.listen(relative, Kind::RelativePointer);
        self.lock = Some(PointerLock { window: id, locked, relative, active: false, at: None });
        self.flush();
        trace!("wayland: pointer lock asked for window {}", id.0);
        true
    }

    /// Ends the pointer lock, if there is one: the pointer is free again
    /// and the cursor shows. `by_system`: the app did not ask for it, so
    /// it is told.
    fn end_lock(&mut self, by_system: bool) {
        let Some(lock) = self.lock.take() else { return };
        if lock.active
            && let Some((x, y)) = lock.at
            && let Some(i) = self.win_index(lock.window)
        {
            // Where the pointer goes when the lock ends: where it was.
            // The hint is surface state, so it needs a commit.
            // zwp_locked_pointer_v1.set_cursor_position_hint(surface_x: fixed, surface_y: fixed)
            self.send(lock.locked, p::zwp_locked_pointer_v1::REQ_SET_CURSOR_POSITION_HINT, &mut [fixed(x as f64), fixed(y as f64)]);
            self.send(self.windows[i].surface, p::wl_surface::REQ_COMMIT, &mut []);
        }
        self.send_destroy(lock.relative, p::zwp_relative_pointer_v1::REQ_DESTROY);
        self.send_destroy(lock.locked, p::zwp_locked_pointer_v1::REQ_DESTROY);
        // the window's cursor again (`self.lock` is empty now)
        self.apply_cursor(lock.window);
        if by_system {
            self.events.push(Event::PointerLockChanged { window: lock.window, locked: false });
        }
        self.flush();
        trace!("wayland: pointer lock of window {} ended (by the system: {by_system})", lock.window.0);
    }

    /// Ends the lock of window `id` because the window lost the focus.
    fn end_lock_of(&mut self, id: WindowId) {
        if self.pointer_locked(id) {
            self.end_lock(true);
        }
    }

    fn on_locked_pointer(&mut self, raw: Raw) {
        use p::zwp_locked_pointer_v1 as ev;
        let Some(lock) = self.lock.as_mut().filter(|l| l.locked == raw.proxy) else { return };
        let window = lock.window;
        match raw.opcode {
            ev::EV_LOCKED => {
                lock.active = true;
                lock.at = (self.pointer_focus == Some(window)).then_some(self.pointer_pos);
                // hides the cursor
                self.apply_cursor(window);
                self.flush();
                self.events.push(Event::PointerLockChanged { window, locked: true });
                trace!("wayland: pointer locked to window {}", window.0);
            }
            ev::EV_UNLOCKED => {
                // A oneshot lock is over for good now.
                lock.active = false;
                self.end_lock(true);
            }
            _ => {}
        }
    }

    /// The compositor says what became of a frame: shown (when, and the
    /// display's interval and frame count) or dropped.
    fn on_feedback(&mut self, raw: Raw) {
        use p::wp_presentation_feedback as ev;
        if raw.opcode == ev::EV_SYNC_OUTPUT {
            return; // more follows
        }
        let found = self.windows.iter().enumerate().find_map(|(i, w)| Some((i, w.feedbacks.iter().position(|f| f.0 == raw.proxy)?)));
        self.free_proxy(raw.proxy);
        let Some((i, at)) = found else { return };
        let clock = self.presentation_clock;
        let w = &mut self.windows[i];
        let (_, record, frame) = w.feedbacks.remove(at);
        // presented(tv_sec_hi, tv_sec_lo, tv_nsec, refresh, seq_hi, seq_lo, flags)
        if let (ev::EV_PRESENTED, [Arg::Uint(sec_hi), Arg::Uint(sec_lo), Arg::Uint(nsec), Arg::Uint(refresh), Arg::Uint(seq_hi), Arg::Uint(seq_lo), _]) =
            (raw.opcode, raw.args.as_slice())
            && let Some(time) = instant_of(clock, (*sec_hi as u64) << 32 | *sec_lo as u64, *nsec)
        {
            // a refresh of 0: the display has no fixed interval; a count of 0: it does not count
            let seq = (*seq_hi as u64) << 32 | *seq_lo as u64;
            w.clock.feedback(time, Some(Duration::from_nanos(*refresh as u64)), (seq != 0).then_some(seq));
            w.clock.shown(record, time);
            trace!("wayland: frame {frame} of window {} is shown {:?} after its hand-over, refresh {refresh} ns", w.id.0, time.saturating_duration_since(record.committed));
            self.events.push(Event::Presented { window: w.id, time, frame });
        }
        // (`discarded`: a newer frame took its place before the compositor
        // looked. That happens to frames that were in time too, so it says
        // nothing to the clock.)
    }

    /// Before a frame of window `i` is committed (by `present`, or by a
    /// GPU swapchain right after `Window::will_present`): ask the
    /// compositor to tell when it wants the next frame, and when this one
    /// was on the screen. Both requests go with the next commit of the
    /// surface. The frame callback also paces `request_redraw`.
    fn watch_frame(&mut self, i: usize) {
        if std::mem::replace(&mut self.windows[i].watching, true) {
            return; // (a render thread: told at the hand-over and at the present)
        }
        self.windows[i].frame_count += 1;
        let surface = self.windows[i].surface;
        if self.windows[i].frame_callback.is_null() {
            let cb = self.send_new(surface, p::wl_surface::REQ_FRAME, self.core.callback, None, &mut [new_id()]);
            self.listen(cb, Kind::FrameCallback);
            self.windows[i].frame_callback = cb;
        }
        // (a frame that is never shown still gets an answer: `discarded`;
        // a compositor that answers nothing must not make the list grow)
        if !self.presentation.is_null() && self.windows[i].feedbacks.len() < 8 {
            // wp_presentation.feedback(surface: object, callback: new_id)
            let args = &mut [obj(surface), new_id()];
            let fb = self.send_new(self.presentation, p::wp_presentation::REQ_FEEDBACK, &p::wp_presentation_feedback::INTERFACE.0, None, args);
            self.listen(fb, Kind::Feedback);
            if !fb.is_null() {
                // (the hand-over time is set again when the commit is seen)
                let w = &mut self.windows[i];
                w.feedbacks.push((fb, w.clock.commit(Instant::now()), w.frame_count));
            }
        }
    }

    /// The frame of window `i` that `watch_frame` was told about was
    /// committed at `at` (by `present`, or by a GPU swapchain): the clock
    /// waits for the display, and the frame's record gets the true time.
    fn frame_committed(&mut self, i: usize, at: Instant) {
        let w = &mut self.windows[i];
        w.clock.presented(at);
        if std::mem::replace(&mut w.watching, false)
            && let Some((_, record, _)) = w.feedbacks.last_mut().filter(|f| f.2 == w.frame_count)
        {
            record.committed = at;
        }
    }

    /// The frame interval of the outputs window `w` is on (the fastest
    /// one), or of any output before the window is on one; 60 Hz when no
    /// output told its mode.
    fn output_interval(&self, w: Option<&Win>) -> Duration {
        let on = |o: &&Output| w.is_none_or(|w| w.outputs.contains(&o.proxy));
        let fastest = |all: bool| self.outputs.iter().filter(|o| all || on(o)).map(|o| o.refresh_mhz).max().unwrap_or(0);
        let mhz = match fastest(false) {
            0 => fastest(true),
            mhz => mhz,
        };
        frame_interval((mhz.max(0) as u32 + 500) / 1000)
    }

    /// Frame events that a timer owes: the clocks that no frame callback
    /// drives (`RF_FRAME_CLOCK=timer`), and windows the compositor has
    /// stopped sending frame callbacks to (hidden ones).
    fn fire_frame_timers(&mut self, now: Instant) {
        for w in &mut self.windows {
            if let Some(time) = w.clock.poll(now) {
                self.events.push(Event::Frame { window: w.id, time });
            }
        }
    }

    fn on_popup(&mut self, raw: Raw) {
        use p::xdg_popup as ev;
        let Some(i) = self.win_by(|w| w.popup, raw.proxy) else { return };
        match (raw.opcode, raw.args.as_slice()) {
            (ev::EV_CONFIGURE, [_x, _y, Arg::Int(width), Arg::Int(height)]) if *width > 0 && *height > 0 => {
                self.windows[i].pending_size = Some((*width as u32, *height as u32));
            }
            // dismissed (a click outside): the app closes it
            (ev::EV_POPUP_DONE, _) => self.close_window(i),
            _ => {}
        }
    }

    fn on_registry(&mut self, raw: Raw) {
        match (raw.opcode, raw.args.as_slice()) {
            (p::wl_registry::EV_GLOBAL, [Arg::Uint(name), Arg::Str(interface), Arg::Uint(version)]) => {
                let (name, version) = (*name, *version);
                // Binds a global at the lowest of: the server's version, the
                // newest version this code handles, the table's version.
                let bind = |table: *const wl_interface, max: u32| {
                    // SAFETY: `table` is a valid static interface table.
                    let (table_version, table_name) = unsafe { ((*table).version as u32, (*table).name) };
                    let v = version.min(max).min(table_version);
                    // wl_registry.bind(name: uint, interface: string, version: uint, id: new_id)
                    let args = &mut [uint(name), wl_argument { s: table_name }, uint(v), new_id()];
                    self.send_new(self.registry, p::wl_registry::REQ_BIND, table, Some(v), args)
                };
                match interface.as_str() {
                    "wl_compositor" if self.compositor.is_null() => self.compositor = bind(self.core.compositor, 6),
                    "wl_shm" if self.shm.is_null() => self.shm = bind(self.core.shm, 1),
                    "xdg_wm_base" if self.wm_base.is_null() => {
                        self.wm_base = bind(&p::xdg_wm_base::INTERFACE.0, 6);
                        self.listen(self.wm_base, Kind::WmBase);
                    }
                    "wl_seat" if self.seat.is_null() => {
                        // Version 8 has high-resolution wheel events. Newer
                        // versions add events we do not need.
                        self.seat = bind(self.core.seat, 8);
                        self.listen(self.seat, Kind::Seat);
                        self.init_seat_objects();
                    }
                    "wl_output" => {
                        let proxy = bind(self.core.output, 4);
                        if !proxy.is_null() {
                            self.listen(proxy, Kind::Output);
                            self.outputs.push(Output { proxy, global: name, scale: 1, subpixel: Subpixel::Unknown, refresh_mhz: 0 });
                        }
                    }
                    "zxdg_exporter_v2" if self.exporter.is_null() => {
                        self.exporter = bind(&p::zxdg_exporter_v2::INTERFACE.0, 1);
                    }
                    "zwp_pointer_constraints_v1" if self.pointer_constraints.is_null() => {
                        self.pointer_constraints = bind(&p::zwp_pointer_constraints_v1::INTERFACE.0, 1);
                    }
                    "zwp_relative_pointer_manager_v1" if self.relative_manager.is_null() => {
                        self.relative_manager = bind(&p::zwp_relative_pointer_manager_v1::INTERFACE.0, 1);
                    }
                    "wp_presentation" if self.presentation.is_null() => {
                        self.presentation = bind(&p::wp_presentation::INTERFACE.0, 2);
                        self.listen(self.presentation, Kind::Presentation);
                    }
                    "wp_viewporter" if self.viewporter.is_null() => {
                        self.viewporter = bind(&p::wp_viewporter::INTERFACE.0, 1);
                    }
                    "wp_fractional_scale_manager_v1" if self.fractional_manager.is_null() => {
                        self.fractional_manager = bind(&p::wp_fractional_scale_manager_v1::INTERFACE.0, 1);
                    }
                    "zxdg_decoration_manager_v1" if self.decoration_manager.is_null() => {
                        self.decoration_manager = bind(&p::zxdg_decoration_manager_v1::INTERFACE.0, 1);
                    }
                    "ext_background_effect_manager_v1" if self.effect_manager.is_null() => {
                        self.effect_manager = bind(&p::ext_background_effect_manager_v1::INTERFACE.0, 1);
                        self.listen(self.effect_manager, Kind::BackgroundEffect);
                    }
                    "org_kde_kwin_blur_manager" if self.kde_blur_manager.is_null() => {
                        self.kde_blur_manager = bind(&p::org_kde_kwin_blur_manager::INTERFACE.0, 1);
                    }
                    "wp_cursor_shape_manager_v1" if self.cursor_manager.is_null() => {
                        self.cursor_manager = bind(&p::wp_cursor_shape_manager_v1::INTERFACE.0, 1);
                    }
                    "wl_data_device_manager" if self.data_manager.is_null() => {
                        self.data_manager = bind(self.core.data_device_manager, 3);
                        self.init_seat_objects();
                    }
                    "zwp_primary_selection_device_manager_v1" if self.primary_manager.is_null() => {
                        self.primary_manager = bind(&p::zwp_primary_selection_device_manager_v1::INTERFACE.0, 1);
                        self.init_seat_objects();
                    }
                    "zwp_text_input_manager_v3" if self.text_input_manager.is_null() => {
                        self.text_input_manager = bind(&p::zwp_text_input_manager_v3::INTERFACE.0, 1);
                        self.init_seat_objects();
                    }
                    _ => {}
                }
            }
            (p::wl_registry::EV_GLOBAL_REMOVE, [Arg::Uint(name)]) => {
                if let Some(i) = self.outputs.iter().position(|o| o.global == *name) {
                    let o = self.outputs.remove(i);
                    for w in &mut self.windows {
                        w.outputs.retain(|&x| x != o.proxy);
                    }
                    self.free_proxy(o.proxy);
                    self.announce_all();
                }
            }
            _ => {}
        }
    }

    /// Makes the per-seat clipboard and text input objects once the seat
    /// and their managers are bound (globals come in any order).
    fn init_seat_objects(&mut self) {
        if self.seat.is_null() {
            return;
        }
        if self.data_device.is_null() && !self.data_manager.is_null() {
            // wl_data_device_manager.get_data_device(id: new_id, seat: object)
            let args = &mut [new_id(), obj(self.seat)];
            self.data_device =
                self.send_new(self.data_manager, p::wl_data_device_manager::REQ_GET_DATA_DEVICE, self.core.data_device, None, args);
            self.listen(self.data_device, Kind::DataDevice);
        }
        if self.primary_device.is_null() && !self.primary_manager.is_null() {
            // zwp_primary_selection_device_manager_v1.get_device(id: new_id, seat: object)
            self.primary_device = self.send_new(
                self.primary_manager,
                p::zwp_primary_selection_device_manager_v1::REQ_GET_DEVICE,
                &p::zwp_primary_selection_device_v1::INTERFACE.0,
                None,
                &mut [new_id(), obj(self.seat)],
            );
            self.listen(self.primary_device, Kind::PrimaryDevice);
        }
        if self.text_input.is_null() && !self.text_input_manager.is_null() {
            // zwp_text_input_manager_v3.get_text_input(id: new_id, seat: object)
            self.text_input = self.send_new(
                self.text_input_manager,
                p::zwp_text_input_manager_v3::REQ_GET_TEXT_INPUT,
                &p::zwp_text_input_v3::INTERFACE.0,
                None,
                &mut [new_id(), obj(self.seat)],
            );
            self.listen(self.text_input, Kind::TextInput);
        }
    }

    fn on_seat(&mut self, raw: Raw) {
        let (p::wl_seat::EV_CAPABILITIES, [Arg::Uint(caps)]) = (raw.opcode, raw.args.as_slice()) else { return };
        let (has_pointer, has_keyboard, has_touch) = (caps & 1 != 0, caps & 2 != 0, caps & 4 != 0);
        self.seat_caps = Some(*caps);
        if has_pointer && self.pointer.is_null() {
            self.pointer = self.send_new(self.seat, p::wl_seat::REQ_GET_POINTER, self.core.pointer, None, &mut [new_id()]);
            self.listen(self.pointer, Kind::Pointer);
            if !self.cursor_manager.is_null() {
                // wp_cursor_shape_manager_v1.get_pointer(id: new_id, pointer: object)
                self.cursor_device = self.send_new(
                    self.cursor_manager,
                    p::wp_cursor_shape_manager_v1::REQ_GET_POINTER,
                    &p::wp_cursor_shape_device_v1::INTERFACE.0,
                    None,
                    &mut [new_id(), obj(self.pointer)],
                );
            }
        } else if !has_pointer && !self.pointer.is_null() {
            self.drop_pointer();
        }
        if has_keyboard && self.keyboard.is_null() {
            self.keyboard = self.send_new(self.seat, p::wl_seat::REQ_GET_KEYBOARD, self.core.keyboard, None, &mut [new_id()]);
            self.listen(self.keyboard, Kind::Keyboard);
        } else if !has_keyboard && !self.keyboard.is_null() {
            self.drop_keyboard();
        }
        if has_touch && self.touch.is_null() {
            self.touch = self.send_new(self.seat, p::wl_seat::REQ_GET_TOUCH, self.core.touch, None, &mut [new_id()]);
            self.listen(self.touch, Kind::Touch);
        } else if !has_touch && !self.touch.is_null() {
            self.drop_touch();
        }
    }

    fn drop_touch(&mut self) {
        if self.version(self.touch) >= 3 {
            self.send_destroy(self.touch, p::wl_touch::REQ_RELEASE);
        } else {
            self.free_proxy(self.touch);
        }
        self.touch = ptr::null_mut();
        self.touches.cancel_all(None, self.mods, &mut self.events);
    }

    /// `wl_touch` events: the fingers as `Event::Pointer`.
    fn on_touch(&mut self, raw: Raw) {
        use p::wl_touch as ev;
        // the protocol's ids start at 0, the mouse's id
        let id = |id: &i32| (*id as u32).wrapping_add(1);
        match (raw.opcode, raw.args.as_slice()) {
            (ev::EV_DOWN, [Arg::Uint(serial), Arg::Uint(_time), Arg::Obj(surface), Arg::Int(touch_id), Arg::Fixed(x), Arg::Fixed(y)]) => {
                // a touch counts as a press: popups grab with its serial
                self.input_serial = *serial;
                self.button_serial = *serial;
                let Some(window) = self.win_by(|w| w.surface, *surface).map(|i| self.windows[i].id) else { return };
                self.close_popups_on_press(Some(window));
                let event = self.touches.down(window, id(touch_id), PointerKind::Touch, MouseButton::Left, *x, *y, self.mods);
                self.events.push(event);
            }
            (ev::EV_UP, [Arg::Uint(serial), Arg::Uint(_time), Arg::Int(touch_id)]) => {
                self.input_serial = *serial;
                if let Some(event) = self.touches.up(id(touch_id), None, false, self.mods) {
                    self.events.push(event);
                }
            }
            (ev::EV_MOTION, [Arg::Uint(_time), Arg::Int(touch_id), Arg::Fixed(x), Arg::Fixed(y)]) => {
                if let Some(event) = self.touches.moved(id(touch_id), *x, *y, self.mods) {
                    push_move(&mut self.events, event);
                }
            }
            (ev::EV_CANCEL, _) => self.touches.cancel_all(None, self.mods, &mut self.events),
            // frame, shape and orientation: nothing to do (each event is
            // sent as it comes)
            _ => {}
        }
    }

    fn drop_pointer(&mut self) {
        // the lock is on this pointer
        self.end_lock(true);
        self.send_destroy(self.cursor_device, p::wp_cursor_shape_device_v1::REQ_DESTROY);
        self.cursor_device = ptr::null_mut();
        if self.version(self.pointer) >= 3 {
            self.send_destroy(self.pointer, p::wl_pointer::REQ_RELEASE);
        } else {
            self.free_proxy(self.pointer);
        }
        self.pointer = ptr::null_mut();
        if let Some(window) = self.pointer_focus.take() {
            self.events.push(Event::PointerLeft { window });
        }
    }

    fn drop_keyboard(&mut self) {
        if self.version(self.keyboard) >= 3 {
            self.send_destroy(self.keyboard, p::wl_keyboard::REQ_RELEASE);
        } else {
            self.free_proxy(self.keyboard);
        }
        self.keyboard = ptr::null_mut();
        self.repeat = None;
        if let Some(window) = self.keyboard_focus.take() {
            self.end_lock_of(window);
            self.events.push(Event::Focused { window, focused: false });
        }
    }

    fn on_pointer(&mut self, raw: Raw) {
        use p::wl_pointer as ev;
        match (raw.opcode, raw.args.as_slice()) {
            (ev::EV_ENTER, [Arg::Uint(serial), Arg::Obj(surface), Arg::Fixed(x), Arg::Fixed(y)]) => {
                self.enter_serial = *serial;
                self.pointer_pos = (*x, *y);
                self.pointer_focus = self.win_by(|w| w.surface, *surface).map(|i| self.windows[i].id);
                if let Some(window) = self.pointer_focus {
                    self.apply_cursor(window);
                    super::push_event(&mut self.events, Event::PointerMoved { window, x: *x, y: *y });
                }
            }
            (ev::EV_LEAVE, _) => {
                // (a drag out takes the pointer while a button is down)
                self.buttons_down = 0;
                if let Some(window) = self.pointer_focus.take() {
                    self.events.push(Event::PointerLeft { window });
                }
            }
            (ev::EV_MOTION, [Arg::Uint(_time), Arg::Fixed(x), Arg::Fixed(y)]) => {
                self.pointer_pos = (*x, *y);
                if let Some(window) = self.pointer_focus {
                    super::push_event(&mut self.events, Event::PointerMoved { window, x: *x, y: *y });
                }
            }
            (ev::EV_BUTTON, [Arg::Uint(serial), Arg::Uint(_time), Arg::Uint(button), Arg::Uint(state)]) => {
                self.input_serial = *serial;
                if *state == 1 {
                    self.button_serial = *serial;
                    self.buttons_down += 1;
                    self.close_popups_on_press(self.pointer_focus);
                } else {
                    self.buttons_down = self.buttons_down.saturating_sub(1);
                }
                if let Some(window) = self.pointer_focus {
                    let (x, y) = self.pointer_pos;
                    self.events.push(Event::PointerButton {
                        window,
                        x,
                        y,
                        button: mouse_button(*button),
                        pressed: *state == 1,
                        mods: self.mods,
                    });
                }
            }
            (ev::EV_AXIS, [Arg::Uint(_time), Arg::Uint(axis), Arg::Fixed(value)]) if *axis < 2 => {
                self.axis.px[*axis as usize] += *value;
                // Seats older than version 5 have no frame event.
                if self.version(self.pointer) < 5 {
                    self.flush_axis();
                }
            }
            (ev::EV_AXIS_DISCRETE, [Arg::Uint(axis), Arg::Int(steps)]) if *axis < 2 => {
                self.axis.discrete[*axis as usize] += *steps;
            }
            (ev::EV_AXIS_VALUE120, [Arg::Uint(axis), Arg::Int(value)]) if *axis < 2 => {
                self.axis.v120[*axis as usize] += *value;
            }
            (ev::EV_AXIS_SOURCE, [Arg::Uint(source)]) => self.axis.source = Some(*source),
            (ev::EV_AXIS_STOP, [Arg::Uint(_time), Arg::Uint(_axis)]) => self.axis.stop = true,
            (ev::EV_FRAME, _) => self.flush_axis(),
            _ => {}
        }
    }

    /// One pointer frame of scrolling: the wheel event, and for fingers
    /// on a touchpad the start (first move) and the end (`axis_stop`) of
    /// the scroll as `ScrollPhase`, so the UI can fling on after it.
    fn flush_axis(&mut self) {
        let frame = std::mem::take(&mut self.axis);
        let (dx, dy) = frame.deltas();
        let Some(window) = self.pointer_focus else {
            self.finger_scroll = false;
            return;
        };
        if dx != 0.0 || dy != 0.0 {
            if frame.source == Some(AXIS_SOURCE_FINGER) && !self.finger_scroll {
                self.finger_scroll = true;
                self.events.push(Event::ScrollPhase { window, phase: GesturePhase::Began, momentum: false });
            }
            self.events.push(Event::Wheel { window, dx, dy, mods: self.mods, source: frame.source() });
        }
        if frame.stop && self.finger_scroll {
            self.finger_scroll = false;
            self.events.push(Event::ScrollPhase { window, phase: GesturePhase::Ended, momentum: false });
        }
    }

    fn on_keyboard(&mut self, raw: Raw) {
        use p::wl_keyboard as ev;
        match (raw.opcode, raw.args.as_slice()) {
            (ev::EV_KEYMAP, [Arg::Uint(format), Arg::Fd(fd), Arg::Uint(size)]) => {
                // Format 1 is xkb text. Format 0 means "no keymap".
                if *format == 1
                    && let Ok(text) = read_mapped(fd, *size as usize)
                {
                    self.xkb.set_keymap(&text);
                    self.mods = self.xkb.modifiers();
                    trace!("wayland: keymap loaded ({} bytes)", text.len());
                }
            }
            (ev::EV_ENTER, [Arg::Uint(serial), Arg::Obj(surface), Arg::Array(_keys)]) => {
                self.input_serial = *serial;
                self.keyboard_focus = self.win_by(|w| w.surface, *surface).map(|i| self.windows[i].id);
                if let Some(window) = self.keyboard_focus {
                    self.events.push(Event::Focused { window, focused: true });
                }
            }
            (ev::EV_LEAVE, _) => {
                self.repeat = None;
                self.xkb.reset_compose();
                if let Some(window) = self.keyboard_focus.take() {
                    // most compositors end the lock themselves here; this
                    // makes it the rule
                    self.end_lock_of(window);
                    self.events.push(Event::Focused { window, focused: false });
                }
            }
            (ev::EV_KEY, [Arg::Uint(serial), Arg::Uint(_time), Arg::Uint(key), Arg::Uint(state)]) => {
                let Some(window) = self.keyboard_focus else { return };
                self.input_serial = *serial;
                // Wayland sends evdev codes. xkb keycodes are 8 higher.
                let keycode = *key + 8;
                if *state == 1 {
                    self.key_pressed(window, keycode, false);
                    if self.repeat_rate > 0 && self.xkb.repeats(keycode) {
                        let delay = Duration::from_millis(self.repeat_delay.max(0) as u64);
                        self.repeat = Some(Repeat { window, keycode, next: Instant::now() + delay });
                    }
                } else if *state == 0 {
                    let (key, _) = self.xkb.key(keycode);
                    self.events.push(Event::Key { window, key, pressed: false, repeat: false, mods: self.mods });
                    if self.repeat.as_ref().is_some_and(|r| r.keycode == keycode) {
                        self.repeat = None;
                    }
                }
            }
            (ev::EV_MODIFIERS, [Arg::Uint(_serial), Arg::Uint(depressed), Arg::Uint(latched), Arg::Uint(locked), Arg::Uint(group)]) => {
                self.xkb.update_mask(*depressed, *latched, *locked, *group);
                self.mods = self.xkb.modifiers();
            }
            (ev::EV_REPEAT_INFO, [Arg::Int(rate), Arg::Int(delay)]) => {
                self.repeat_rate = *rate;
                self.repeat_delay = *delay;
                if *rate <= 0 {
                    self.repeat = None;
                }
            }
            _ => {}
        }
    }

    fn on_surface(&mut self, raw: Raw) {
        use p::wl_surface as ev;
        let Some(i) = self.win_by(|w| w.surface, raw.proxy) else { return };
        match (raw.opcode, raw.args.as_slice()) {
            (ev::EV_ENTER, [Arg::Obj(output)]) => {
                if !self.windows[i].outputs.contains(output) {
                    self.windows[i].outputs.push(*output);
                }
                // on an output means mapped (also for frames we did not commit)
                self.set_mapped(i);
            }
            (ev::EV_LEAVE, [Arg::Obj(output)]) => self.windows[i].outputs.retain(|o| o != output),
            (ev::EV_PREFERRED_BUFFER_SCALE, [Arg::Int(scale)]) => self.windows[i].preferred_scale = Some(*scale),
            _ => return,
        }
        self.announce(i);
    }

    fn on_toplevel(&mut self, raw: Raw) {
        use p::xdg_toplevel as ev;
        let Some(i) = self.win_by(|w| w.toplevel, raw.proxy) else { return };
        match (raw.opcode, raw.args.as_slice()) {
            (ev::EV_CONFIGURE, [Arg::Int(width), Arg::Int(height), Arg::Array(states)]) => {
                // 0 means "you choose": keep the size we have.
                if *width > 0 && *height > 0 {
                    self.windows[i].pending_size = Some((*width as u32, *height as u32));
                }
                // the states are u32s: 2 = fullscreen, 4 = activated
                let has = |want: u32| states.as_chunks::<4>().0.iter().any(|c| u32::from_ne_bytes(*c) == want);
                let w = &mut self.windows[i];
                w.fullscreen = has(2);
                w.maximized = has(1);
                w.suspended = has(9);
                if has(4) {
                    w.hidden = false;
                }
                self.tell_shown(i);
            }
            (ev::EV_CLOSE, _) => self.events.push(Event::CloseRequested { window: self.windows[i].id }),
            _ => {}
        }
    }

    /// Tell the app when window `i` became visible or not.
    fn tell_shown(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let shown = !w.suspended && !w.hidden;
        if std::mem::replace(&mut w.told_shown, shown) != shown {
            let change = if shown { Lifecycle::Shown } else { Lifecycle::Hidden };
            self.events.push(Event::Lifecycle { window: w.id, change });
        }
    }

    fn on_xdg_surface(&mut self, raw: Raw) {
        let Some(i) = self.win_by(|w| w.xdg_surface, raw.proxy) else { return };
        let (p::xdg_surface::EV_CONFIGURE, [Arg::Uint(serial)]) = (raw.opcode, raw.args.as_slice()) else { return };
        let w = &mut self.windows[i];
        if let Some((width, height)) = w.pending_size.take() {
            (w.width, w.height) = (width, height);
        }
        w.configured = true;
        trace!("wayland: configure serial {} for window {} -> {}x{}", serial, w.id.0, w.width, w.height);
        // a new size waits for its frame; the ack goes with that frame
        let new_size = self.announce(i);
        if let Some(serial) = self.windows[i].acks.configure(*serial, new_size) {
            self.send(raw.proxy, p::xdg_surface::REQ_ACK_CONFIGURE, &mut [uint(serial)]);
        }
    }

    /// Before the commit of a frame whose buffer is `width x height`:
    /// tell the viewport (or the buffer scale) how the buffer maps to the
    /// window, and, when the frame is at the window's size, ack the
    /// configure that waits for it (see `acks.rs`). See `frame_map` for
    /// why a frame of another size is shown at its own size.
    fn before_frame(&mut self, i: usize, width: u32, height: u32) {
        let w = &self.windows[i];
        let (id, surface, viewport, logical) = (w.id, w.surface, w.viewport, (w.width, w.height));
        let (scale120, int_scale) = (self.scale120(w), self.integer_scale(w));
        let map = frame_map((width, height), logical, scale120);
        if !map.fits {
            // RF_PLATFORM_LOG: a frame that was drawn for another size
            trace!(
                "wayland: window {} shows a {width}x{height} frame drawn for another size (the window is {}x{} at scale {}): shown at {}x{}, no ack",
                id.0,
                logical.0,
                logical.1,
                scale120 as f32 / 120.0,
                map.destination.0,
                map.destination.1
            );
        } else if let Some(serial) = self.windows[i].acks.frame() {
            let xdg = self.windows[i].xdg_surface;
            trace!("wayland: window {} acks configure {} with its {}x{} frame", id.0, serial, width, height);
            self.send(xdg, p::xdg_surface::REQ_ACK_CONFIGURE, &mut [uint(serial)]);
        }
        let mapping = [width, height, map.destination.0, map.destination.1, scale120];
        if self.windows[i].mapping.replace(mapping) == Some(mapping) {
            return;
        }
        if !viewport.is_null() {
            // The state is double-buffered: it goes with the next commit,
            // which is this frame's (the caller commits right after).
            trace!("wayland: window {} commits {width}x{height} at viewport {}x{} (source {:?})", id.0, map.destination.0, map.destination.1, map.source);
            let source = map.source.map_or([-1.0; 4], |s| s.map(|v| v as f64));
            self.send(viewport, p::wp_viewport::REQ_SET_SOURCE, &mut source.map(fixed));
            self.send(viewport, p::wp_viewport::REQ_SET_DESTINATION, &mut [int(map.destination.0 as i32), int(map.destination.1 as i32)]);
        } else if self.version(surface) >= 3 {
            // without a viewport nothing is stretched: the surface is the
            // buffer's size divided by the buffer scale
            self.send(surface, p::wl_surface::REQ_SET_BUFFER_SCALE, &mut [int(int_scale as i32)]);
        }
    }

    fn on_buffer_release(&mut self, proxy: *mut wl_proxy) {
        for wi in 0..self.windows.len() {
            if let Some(bi) = self.windows[wi].buffers.iter().position(|b| b.proxy == proxy) {
                if self.windows[wi].buffers[bi].stale {
                    let b = self.windows[wi].buffers.remove(bi);
                    self.destroy_buffer(b);
                } else {
                    self.windows[wi].buffers[bi].busy = false;
                }
                return;
            }
        }
    }

    // -- input method -------------------------------------------------------

    fn on_text_input(&mut self, raw: Raw) {
        use p::zwp_text_input_v3 as ev;
        let ime = &mut self.ime;
        match (raw.opcode, raw.args) {
            (ev::EV_ENTER, args) => {
                let [Arg::Obj(surface)] = args.as_slice() else { return };
                ime.focus = self.windows.iter().find(|w| w.surface == *surface).map(|w| w.id);
                // The compositor reset the state with `enter`.
                (ime.enabled, ime.sent_area) = (false, None);
                self.update_text_input();
            }
            (ev::EV_LEAVE, _) => {
                if let Some(window) = ime.focus.take() {
                    ime.preedit.clear(window, &mut self.events);
                }
                (ime.enabled, ime.sent_area) = (false, None);
            }
            (ev::EV_PREEDIT_STRING, mut args) => {
                if let (Some(Arg::Int(end)), Some(Arg::Int(begin)), Some(Arg::Str(text))) = (args.pop(), args.pop(), args.pop()) {
                    ime.pending_preedit = Some((text, begin, end));
                }
            }
            (ev::EV_COMMIT_STRING, mut args) => {
                if let Some(Arg::Str(text)) = args.pop() {
                    ime.pending_commit = Some(text);
                }
            }
            (ev::EV_DONE, _) => {
                let (text, begin, end) = ime.pending_preedit.take().unwrap_or_default();
                let commit = ime.pending_commit.take();
                // -1 means "no cursor".
                let cursor = (begin >= 0 && end >= 0).then_some((begin as usize, end as usize));
                if let Some(window) = ime.focus {
                    ime.preedit.update(window, commit, text, cursor, &mut self.events);
                }
            }
            _ => {}
        }
    }

    /// Sends what changed in the wanted text input state: enabled while the
    /// focused window allows IME, and its caret area.
    fn update_text_input(&mut self) {
        let want = self.ime.focus.and_then(|id| self.windows.iter().find(|w| w.id == id && w.ime_allowed)).map(|w| w.ime_area);
        let ti = self.text_input;
        let mut changed = false;
        match want {
            Some(area) => {
                if !self.ime.enabled {
                    // `enable` resets all state, including the area.
                    self.send(ti, p::zwp_text_input_v3::REQ_ENABLE, &mut []);
                    (self.ime.enabled, self.ime.sent_area, changed) = (true, None, true);
                }
                if let Some([x, y, w, h]) = area
                    && area != self.ime.sent_area
                {
                    let args = &mut [int(x), int(y), int(w), int(h)];
                    self.send(ti, p::zwp_text_input_v3::REQ_SET_CURSOR_RECTANGLE, args);
                    (self.ime.sent_area, changed) = (area, true);
                }
            }
            None if self.ime.enabled && self.ime.focus.is_some() => {
                self.send(ti, p::zwp_text_input_v3::REQ_DISABLE, &mut []);
                (self.ime.enabled, changed) = (false, true);
            }
            None => {}
        }
        if changed {
            self.send(ti, p::zwp_text_input_v3::REQ_COMMIT, &mut []);
            self.flush();
        }
    }

    /// The app kept the pre-edit as typed text: the input method forgets
    /// it. `zwp_text_input_v3` has no reset; `disable` and a new `enable`
    /// start its state again.
    fn reset_ime(&mut self, id: WindowId) {
        if self.ime.focus != Some(id) {
            return;
        }
        self.ime.preedit.reset();
        (self.ime.pending_preedit, self.ime.pending_commit) = (None, None);
        if self.ime.enabled {
            let ti = self.text_input;
            self.send(ti, p::zwp_text_input_v3::REQ_DISABLE, &mut []);
            self.send(ti, p::zwp_text_input_v3::REQ_COMMIT, &mut []);
            (self.ime.enabled, self.ime.sent_area) = (false, None);
            // (enable, the caret area and a commit again)
            self.update_text_input();
        }
    }

    fn set_ime_allowed(&mut self, id: WindowId, allowed: bool) {
        let Some(i) = self.win_index(id) else { return };
        if self.windows[i].ime_allowed == allowed {
            return;
        }
        self.windows[i].ime_allowed = allowed;
        if !allowed && self.ime.focus == Some(id) {
            self.ime.preedit.clear(id, &mut self.events);
        }
        self.update_text_input();
    }

    fn set_ime_cursor_area(&mut self, id: WindowId, area: [i32; 4]) {
        let Some(i) = self.win_index(id) else { return };
        if self.windows[i].ime_area != Some(area) {
            self.windows[i].ime_area = Some(area);
            self.update_text_input();
        }
    }

    // -- cursors ------------------------------------------------------------

    /// Shows the cursor of `window` if the pointer is inside it.
    fn apply_cursor(&self, window: WindowId) {
        if self.pointer_focus != Some(window) || self.cursor_device.is_null() {
            return;
        }
        let Some(i) = self.win_index(window) else { return };
        if self.lock.as_ref().is_some_and(|l| l.active && l.window == window) {
            // A locked pointer shows no cursor: a cursor without a surface.
            // wl_pointer.set_cursor(serial: uint, surface: ?object, hotspot_x: int, hotspot_y: int)
            let args = &mut [uint(self.enter_serial), obj(ptr::null_mut()), int(0), int(0)];
            self.send(self.pointer, p::wl_pointer::REQ_SET_CURSOR, args);
            return;
        }
        // wp_cursor_shape_device_v1.set_shape(serial: uint, shape: uint)
        let args = &mut [uint(self.enter_serial), uint(cursor_shape(self.windows[i].cursor))];
        self.send(self.cursor_device, p::wp_cursor_shape_device_v1::REQ_SET_SHAPE, args);
    }

    // -- buffers ------------------------------------------------------------

    fn destroy_buffer(&self, b: ShmBuffer) {
        self.send_destroy(b.proxy, p::wl_buffer::REQ_DESTROY);
        // `b.map` unmaps the memory when it drops here.
    }

    /// Returns the index of a free buffer of the given size for window `i`.
    /// Makes one if needed. Buffers of other sizes are thrown away.
    fn acquire_buffer(&mut self, i: usize, width: u32, height: u32) -> Result<usize, Error> {
        let old = std::mem::take(&mut self.windows[i].buffers);
        let mut keep = Vec::with_capacity(old.len());
        for mut b in old {
            if b.width == width && b.height == height {
                keep.push(b);
            } else if b.busy {
                b.stale = true;
                keep.push(b);
            } else {
                self.destroy_buffer(b);
            }
        }
        self.windows[i].buffers = keep;
        if let Some(bi) = self.windows[i].buffers.iter().position(|b| !b.busy && !b.stale) {
            return Ok(bi);
        }
        if self.windows[i].buffers.len() >= MAX_BUFFERS {
            return Err(Error("present: the compositor has not released any buffer".into()));
        }
        let (proxy, map) = self.create_shm_buffer(width, height)?;
        self.listen(proxy, Kind::Buffer);
        trace!("wayland: new {}x{} shm buffer for window {}", width, height, self.windows[i].id.0);
        self.windows[i].buffers.push(ShmBuffer { proxy, map, width, height, busy: false, stale: false, behind: None });
        Ok(self.windows[i].buffers.len() - 1)
    }

    /// A new ARGB8888 `wl_buffer` in shared memory.
    fn create_shm_buffer(&self, width: u32, height: u32) -> Result<(*mut wl_proxy, ShmMap), Error> {
        let stride = width as usize * 4;
        let len = stride * height as usize;
        let (map, fd) = ShmMap::new(len)?;
        // wl_shm.create_pool(id: new_id, fd: fd, size: int)
        let pool = self.send_new(
            self.shm,
            p::wl_shm::REQ_CREATE_POOL,
            self.core.shm_pool,
            None,
            &mut [new_id(), wl_argument { h: fd.as_raw_fd() }, int(len as i32)],
        );
        // wl_shm_pool.create_buffer(id, offset: int, width: int, height: int, stride: int, format: uint)
        let proxy = self.send_new(
            pool,
            p::wl_shm_pool::REQ_CREATE_BUFFER,
            self.core.buffer,
            None,
            &mut [new_id(), int(0), int(width as i32), int(height as i32), int(stride as i32), uint(SHM_FORMAT_ARGB8888)],
        );
        // The buffer keeps the memory alive. The pool object and our fd are
        // not needed any more (libwayland made its own copy of the fd).
        self.send_destroy(pool, p::wl_shm_pool::REQ_DESTROY);
        drop(fd);
        if proxy.is_null() {
            return Err(Error("cannot create a wl_buffer".into()));
        }
        Ok((proxy, map))
    }

    // -- windows ------------------------------------------------------------

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<(), Error> {
        if self.dead {
            return Err(self.lost_error());
        }
        // A popup opens at once when its parent shows a frame; else it is
        // queued until then (the protocol wants the parent mapped first).
        let parent = match desc.popup {
            Some(pp) => match self.win_index(pp.parent) {
                Some(pi) => Some((pp, self.windows[pi].mapped)),
                None => return Err(Error(format!("popup: the parent window {} is closed", pp.parent.0))),
            },
            None => None,
        };
        let surface = self.send_new(self.compositor, p::wl_compositor::REQ_CREATE_SURFACE, self.core.surface, None, &mut [new_id()]);
        // xdg_wm_base.get_xdg_surface(id: new_id, surface: object)
        let xdg_surface = self.send_new(
            self.wm_base,
            p::xdg_wm_base::REQ_GET_XDG_SURFACE,
            &p::xdg_surface::INTERFACE.0,
            None,
            &mut [new_id(), obj(surface)],
        );
        let (width, height) = (desc.width.max(1), desc.height.max(1));
        let toplevel = match parent {
            None => self.send_new(xdg_surface, p::xdg_surface::REQ_GET_TOPLEVEL, &p::xdg_toplevel::INTERFACE.0, None, &mut [new_id()]),
            Some(_) => ptr::null_mut(),
        };
        let mut win = Win {
            id,
            surface,
            xdg_surface,
            toplevel,
            popup: ptr::null_mut(),
            popup_of: desc.popup.map(|pp| (pp.parent, false)),
            queued: desc.popup.map(|pp| (pp, self.input_serial)),
            mapped: false,
            close_sent: false,
            exported: ptr::null_mut(),
            export_handle: None,
            viewport: ptr::null_mut(),
            fractional: ptr::null_mut(),
            decoration: ptr::null_mut(),
            transparent: desc.transparent,
            material: desc.material,
            effect: ptr::null_mut(),
            kde_blur: ptr::null_mut(),
            width,
            height,
            pending_size: None,
            configured: false,
            acks: Acks::default(),
            mapping: None,
            scale120: None,
            preferred_scale: None,
            outputs: Vec::new(),
            announced: None,
            buffers: Vec::new(),
            shown: None,
            frame_callback: ptr::null_mut(),
            clock: DisplayClock::new(self.output_interval(None), clock_source()),
            feedbacks: Vec::new(),
            frame_count: 0,
            watching: false,
            redraw: false,
            cursor: CursorIcon::Default,
            ime_allowed: false,
            ime_area: None,
            fullscreen: false,
            hidden: false,
            maximized: false,
            suspended: false,
            told_shown: true,
        };
        if surface.is_null() || xdg_surface.is_null() || (toplevel.is_null() && parent.is_none()) {
            self.destroy_window_objects(&mut win);
            return Err(Error("cannot create Wayland surface objects".into()));
        }
        self.listen(surface, Kind::Surface);
        self.listen(xdg_surface, Kind::XdgSurface);
        self.listen(toplevel, Kind::Toplevel);

        let title = cstring(&desc.title);
        let app_id = cstring(&desc.app_id);
        self.send(toplevel, p::xdg_toplevel::REQ_SET_TITLE, &mut [wl_argument { s: title.as_ptr() }]);
        self.send(toplevel, p::xdg_toplevel::REQ_SET_APP_ID, &mut [wl_argument { s: app_id.as_ptr() }]);
        if !desc.resizable && !toplevel.is_null() {
            let (w, h) = (int(win.width as i32), int(win.height as i32));
            self.send(toplevel, p::xdg_toplevel::REQ_SET_MIN_SIZE, &mut [w, h]);
            self.send(toplevel, p::xdg_toplevel::REQ_SET_MAX_SIZE, &mut [w, h]);
        } else if let Some((w, h)) = desc.min_size.filter(|_| !toplevel.is_null()) {
            self.send(toplevel, p::xdg_toplevel::REQ_SET_MIN_SIZE, &mut [int(w as i32), int(h as i32)]);
        }
        if !self.decoration_manager.is_null() && !toplevel.is_null() {
            // zxdg_decoration_manager_v1.get_toplevel_decoration(id: new_id, toplevel: object)
            win.decoration = self.send_new(
                self.decoration_manager,
                p::zxdg_decoration_manager_v1::REQ_GET_TOPLEVEL_DECORATION,
                &p::zxdg_toplevel_decoration_v1::INTERFACE.0,
                None,
                &mut [new_id(), obj(toplevel)],
            );
            // Mode 2 = server side; 1 = client side, and we draw none:
            // a window without decorations.
            let mode = if desc.decorations { 2 } else { 1 };
            self.send(win.decoration, p::zxdg_toplevel_decoration_v1::REQ_SET_MODE, &mut [uint(mode)]);
        }
        if !self.viewporter.is_null() {
            // wp_viewporter.get_viewport(id: new_id, surface: object)
            win.viewport = self.send_new(
                self.viewporter,
                p::wp_viewporter::REQ_GET_VIEWPORT,
                &p::wp_viewport::INTERFACE.0,
                None,
                &mut [new_id(), obj(surface)],
            );
            if !win.viewport.is_null() && !self.fractional_manager.is_null() {
                // wp_fractional_scale_manager_v1.get_fractional_scale(id: new_id, surface: object)
                win.fractional = self.send_new(
                    self.fractional_manager,
                    p::wp_fractional_scale_manager_v1::REQ_GET_FRACTIONAL_SCALE,
                    &p::wp_fractional_scale_v1::INTERFACE.0,
                    None,
                    &mut [new_id(), obj(surface)],
                );
                self.listen(win.fractional, Kind::FractionalScale);
            }
        }
        self.windows.push(win);
        self.apply_material(self.windows.len() - 1);
        match parent {
            None => {
                // A commit without a buffer asks the compositor for the first configure.
                self.send(surface, p::wl_surface::REQ_COMMIT, &mut []);
            }
            Some((_, true)) => self.open_popup(self.windows.len() - 1),
            Some((pp, false)) => {
                // `Window::is_ready` is false until the parent shows a frame
                trace!("wayland: popup window {} waits for the first frame of window {}", id.0, pp.parent.0);
                self.flush();
                return Ok(());
            }
        }

        // Wait for that configure, so the caller sees the real size at once.
        for _ in 0..8 {
            if self.win_index(id).is_none_or(|i| self.windows[i].configured) {
                break;
            }
            if let Err(e) = self.roundtrip() {
                self.destroy_window(id);
                return Err(e);
            }
        }
        match self.win_index(id) {
            Some(i) if self.windows[i].configured => Ok(()),
            _ => {
                self.destroy_window(id);
                Err(Error("the compositor did not configure the window".into()))
            }
        }
    }

    /// The handle of window `id` for other processes (the portal's file
    /// dialogs), `wayland:<handle>`: its toplevel is exported with
    /// xdg-foreign once, then the handle is cached. A popup gives its
    /// toplevel's handle. `None` without `zxdg_exporter_v2`.
    fn export_handle(&mut self, id: WindowId) -> Option<String> {
        let mut i = self.win_index(id)?;
        // up to the toplevel (the parent chain is short)
        for _ in 0..self.windows.len() {
            let Some((parent, _)) = self.windows[i].popup_of else { break };
            i = self.win_index(parent)?;
        }
        if self.exporter.is_null() || self.windows[i].toplevel.is_null() || self.dead {
            return None;
        }
        if self.windows[i].exported.is_null() {
            // zxdg_exporter_v2.export_toplevel(id: new_id, surface: object)
            let args = &mut [new_id(), obj(self.windows[i].surface)];
            let exported = self.send_new(self.exporter, p::zxdg_exporter_v2::REQ_EXPORT_TOPLEVEL, &p::zxdg_exported_v2::INTERFACE.0, None, args);
            self.listen(exported, Kind::Exported);
            self.windows[i].exported = exported;
        }
        let window = self.windows[i].id;
        // the handle comes as the first event of the new object
        for _ in 0..4 {
            let w = self.win_index(window)?;
            if self.windows[w].export_handle.is_some() || self.windows[w].exported.is_null() {
                break;
            }
            self.roundtrip().ok()?;
        }
        self.win_index(window).and_then(|w| self.windows[w].export_handle.clone())
    }

    /// Opens the `xdg_popup` of queued popup `i` (its parent is mapped)
    /// and commits, which asks for the first configure.
    fn open_popup(&mut self, i: usize) {
        let Some((pp, serial)) = self.windows[i].queued.take() else { return };
        let Some(pi) = self.win_index(pp.parent) else { return };
        let parent = &self.windows[pi];
        let grab = popup_grab(pp.grab, parent.popup_of.map(|(_, g)| g), serial != 0 && !self.seat.is_null());
        let (parent_xdg, w) = (parent.xdg_surface, &self.windows[i]);
        let popup = self.create_popup(w.xdg_surface, parent_xdg, &pp, w.width, w.height);
        let (id, surface) = (w.id, w.surface);
        if popup.is_null() {
            self.close_window(i);
            return;
        }
        self.listen(popup, Kind::Popup);
        if grab {
            // xdg_popup.grab(seat: object, serial: uint): menus take the input
            self.send(popup, p::xdg_popup::REQ_GRAB, &mut [obj(self.seat), uint(serial)]);
        }
        trace!("wayland: popup window {} opens (parent {}, grab: {grab})", id.0, pp.parent.0);
        let w = &mut self.windows[i];
        w.popup = popup;
        w.popup_of = Some((pp.parent, grab));
        self.send(surface, p::wl_surface::REQ_COMMIT, &mut []);
        self.flush();
    }

    /// Window `i` showed its first frame: open the popups that wait for it.
    fn set_mapped(&mut self, i: usize) {
        if std::mem::replace(&mut self.windows[i].mapped, true) {
            return;
        }
        let id = self.windows[i].id;
        while let Some(c) = self.windows.iter().position(|w| w.queued.is_some_and(|(pp, _)| pp.parent == id)) {
            self.open_popup(c);
        }
    }

    /// Asks the app to close window `i` (once).
    fn close_window(&mut self, i: usize) {
        let w = &mut self.windows[i];
        if !std::mem::replace(&mut w.close_sent, true) {
            self.events.push(Event::CloseRequested { window: w.id });
        }
    }

    /// A button press or a touch in the window `inside`: popups without
    /// an `xdg_popup` grab close when the press is not in them or in
    /// their sub-popups (the compositor closes grabbing ones itself).
    /// Presses in other apps are not seen here.
    fn close_popups_on_press(&mut self, inside: Option<WindowId>) {
        let popups: Vec<(WindowId, WindowId)> = self.windows.iter().filter_map(|w| Some((w.id, w.popup_of?.0))).collect();
        if popups.is_empty() {
            return;
        }
        for id in super::popup::popups_to_close(&popups, inside) {
            if let Some(i) = self.win_index(id)
                && self.windows[i].popup_of.is_some_and(|(_, grab)| !grab)
            {
                self.close_window(i);
            }
        }
    }

    /// An `xdg_popup` for `xdg_surface`, placed by `desc` next to its parent.
    fn create_popup(&self, xdg_surface: *mut wl_proxy, parent: *mut wl_proxy, desc: &crate::Popup, width: u32, height: u32) -> *mut wl_proxy {
        use p::xdg_positioner as pos;
        let positioner = self.send_new(self.wm_base, p::xdg_wm_base::REQ_CREATE_POSITIONER, &pos::INTERFACE.0, None, &mut [new_id()]);
        if positioner.is_null() {
            return positioner;
        }
        let (x, y, w, h) = desc.anchor;
        self.send(positioner, pos::REQ_SET_SIZE, &mut [int(width as i32), int(height as i32)]);
        // the anchor rectangle must not be empty
        self.send(positioner, pos::REQ_SET_ANCHOR_RECT, &mut [int(x), int(y), int(w.max(1) as i32), int(h.max(1) as i32)]);
        self.send(positioner, pos::REQ_SET_ANCHOR, &mut [uint(pos::BOTTOM_LEFT)]);
        self.send(positioner, pos::REQ_SET_GRAVITY, &mut [uint(pos::BOTTOM_RIGHT)]);
        self.send(positioner, pos::REQ_SET_CONSTRAINT_ADJUSTMENT, &mut [uint(pos::ADJUST_SLIDE_FLIP)]);
        // xdg_surface.get_popup(id: new_id, parent: ?object, positioner: object)
        let args = &mut [new_id(), obj(parent), obj(positioner)];
        let popup = self.send_new(xdg_surface, p::xdg_surface::REQ_GET_POPUP, &p::xdg_popup::INTERFACE.0, None, args);
        self.send_destroy(positioner, pos::REQ_DESTROY);
        popup
    }

    /// The way this compositor blurs what is behind a surface, if it has one.
    fn blur_way(&self) -> Option<BlurWay> {
        if !self.effect_manager.is_null() && self.effect_capabilities & p::ext_background_effect_manager_v1::CAPABILITY_BLUR != 0 {
            Some(BlurWay::BackgroundEffect)
        } else if !self.kde_blur_manager.is_null() {
            Some(BlurWay::Kde)
        } else {
            None
        }
    }

    /// The material the window shows: the compositor's blur for every
    /// material asked for, when it has one and the window is transparent.
    fn shown_material(&self, w: &Win) -> Material {
        match self.blur_way() {
            Some(_) if w.transparent => w.material.closest(&[Material::Blur]),
            _ => Material::None,
        }
    }

    /// Make the blur behind window `i` what its material asks for. The
    /// compositor shows the change with the surface's next frame.
    fn apply_material(&mut self, i: usize) {
        let w = &self.windows[i];
        let (surface, mut effect, mut kde_blur) = (w.surface, w.effect, w.kde_blur);
        if surface.is_null() {
            return;
        }
        let wanted = self.shown_material(w) != Material::None;
        // the way that is not used (any more) lets go of the surface
        let way = self.blur_way().filter(|_| wanted);
        if way != Some(BlurWay::BackgroundEffect) && !effect.is_null() {
            self.send_destroy(effect, p::ext_background_effect_surface_v1::REQ_DESTROY);
            effect = ptr::null_mut();
        }
        if way != Some(BlurWay::Kde) && !kde_blur.is_null() {
            // org_kde_kwin_blur_manager.unset(surface: object)
            self.send(self.kde_blur_manager, p::org_kde_kwin_blur_manager::REQ_UNSET, &mut [obj(surface)]);
            self.send_destroy(kde_blur, p::org_kde_kwin_blur::REQ_RELEASE);
            kde_blur = ptr::null_mut();
        }
        match way {
            Some(BlurWay::BackgroundEffect) => {
                if effect.is_null() {
                    // get_background_effect(id: new_id, surface: object)
                    let args = &mut [new_id(), obj(surface)];
                    effect = self.send_new(self.effect_manager, p::ext_background_effect_manager_v1::REQ_GET_BACKGROUND_EFFECT, &p::ext_background_effect_surface_v1::INTERFACE.0, None, args);
                }
                // The whole surface: a region larger than any window (the
                // compositor cuts it to the surface), so a resize needs nothing.
                let region = self.send_new(self.compositor, p::wl_compositor::REQ_CREATE_REGION, self.core.region, None, &mut [new_id()]);
                self.send(region, p::wl_region::REQ_ADD, &mut [int(0), int(0), int(i32::MAX), int(i32::MAX)]);
                // set_blur_region(region: ?object)
                self.send(effect, p::ext_background_effect_surface_v1::REQ_SET_BLUR_REGION, &mut [obj(region)]);
                self.send_destroy(region, p::wl_region::REQ_DESTROY);
            }
            Some(BlurWay::Kde) => {
                if kde_blur.is_null() {
                    // create(id: new_id, surface: object)
                    let args = &mut [new_id(), obj(surface)];
                    kde_blur = self.send_new(self.kde_blur_manager, p::org_kde_kwin_blur_manager::REQ_CREATE, &p::org_kde_kwin_blur::INTERFACE.0, None, args);
                }
                // set_region(region: ?object): no region is the whole surface
                self.send(kde_blur, p::org_kde_kwin_blur::REQ_SET_REGION, &mut [obj(ptr::null_mut())]);
                self.send(kde_blur, p::org_kde_kwin_blur::REQ_COMMIT, &mut []);
            }
            None => {}
        }
        let w = &mut self.windows[i];
        let changed = (w.effect, w.kde_blur) != (effect, kde_blur);
        (w.effect, w.kde_blur) = (effect, kde_blur);
        if changed {
            // the surface's next commit carries it
            w.redraw = true;
            trace!("wayland: window {} blur behind it: {:?}", w.id.0, way);
        }
        self.flush();
    }

    /// Destroys the protocol objects of a window, children first.
    fn destroy_window_objects(&self, w: &mut Win) {
        self.free_proxy(w.frame_callback);
        for (feedback, ..) in w.feedbacks.drain(..) {
            self.free_proxy(feedback);
        }
        self.send_destroy(w.effect, p::ext_background_effect_surface_v1::REQ_DESTROY);
        self.send_destroy(w.kde_blur, p::org_kde_kwin_blur::REQ_RELEASE);
        (w.effect, w.kde_blur) = (ptr::null_mut(), ptr::null_mut());
        self.send_destroy(w.exported, p::zxdg_exported_v2::REQ_DESTROY);
        self.send_destroy(w.decoration, p::zxdg_toplevel_decoration_v1::REQ_DESTROY);
        self.send_destroy(w.fractional, p::wp_fractional_scale_v1::REQ_DESTROY);
        self.send_destroy(w.viewport, p::wp_viewport::REQ_DESTROY);
        self.send_destroy(w.toplevel, p::xdg_toplevel::REQ_DESTROY);
        self.send_destroy(w.popup, p::xdg_popup::REQ_DESTROY);
        self.send_destroy(w.xdg_surface, p::xdg_surface::REQ_DESTROY);
        self.send_destroy(w.surface, p::wl_surface::REQ_DESTROY);
        for b in w.buffers.drain(..) {
            self.destroy_buffer(b);
        }
        w.frame_callback = ptr::null_mut();
        w.exported = ptr::null_mut();
        w.decoration = ptr::null_mut();
        w.fractional = ptr::null_mut();
        w.viewport = ptr::null_mut();
        w.toplevel = ptr::null_mut();
        w.popup = ptr::null_mut();
        w.xdg_surface = ptr::null_mut();
        w.surface = ptr::null_mut();
    }

    fn destroy_window(&mut self, id: WindowId) {
        let Some(i) = self.win_index(id) else { return };
        if self.pointer_locked(id) {
            // before its surface goes; nobody is left to tell
            self.end_lock(false);
        }
        let mut w = self.windows.remove(i);
        self.destroy_window_objects(&mut w);
        // popups still waiting for this window never open: close them
        for c in 0..self.windows.len() {
            if self.windows[c].queued.is_some_and(|(pp, _)| pp.parent == id) {
                self.close_window(c);
            }
        }
        if self.pointer_focus == Some(id) {
            self.pointer_focus = None;
        }
        self.touches.forget_window(id);
        if self.keyboard_focus == Some(id) {
            self.keyboard_focus = None;
        }
        if self.repeat.as_ref().is_some_and(|r| r.window == id) {
            self.repeat = None;
        }
        if self.ime.focus == Some(id) {
            // The surface is gone, so is its text input state.
            self.ime = TextInput::default();
        }
        self.forget_window_drags(id);
        self.flush();
        trace!("wayland: window {} destroyed", id.0);
    }

    /// `damage`: the boxes that differ from the last frame of this window;
    /// `None`: everything.
    fn present(&mut self, id: WindowId, pixels: &[u32], width: u32, height: u32, stride: u32, damage: Option<&[DamageRect]>) -> Result<(), Error> {
        if self.dead {
            return Err(self.lost_error());
        }
        let i = self.win_index(id).ok_or_else(|| Error("present: the window is closed".into()))?;
        let w = &self.windows[i];
        if !w.configured {
            // a queued popup (`Window::is_ready`): a buffer now would break
            // the protocol. Its first configure asks for a frame again.
            return Ok(());
        }
        let (surface, viewport) = (w.surface, w.viewport);
        let int_scale = self.integer_scale(w);

        // Without a viewport the buffer size must be a multiple of the
        // integer scale. Pad with transparent pixels if it is not.
        let (buf_w, buf_h) = if viewport.is_null() {
            (width.next_multiple_of(int_scale), height.next_multiple_of(int_scale))
        } else {
            (width, height)
        };
        // Damage counts only against a frame of the same size that the
        // compositor has; and before wl_surface version 4 damage is in
        // surface coordinates, which we do not compute.
        let damage = damage.filter(|_| self.windows[i].shown == Some((width, height)) && self.version(surface) >= 4);
        let bi = self.acquire_buffer(i, buf_w, buf_h)?;
        // every buffer of the window falls behind by this frame's damage
        for b in &mut self.windows[i].buffers {
            match (&mut b.behind, damage) {
                (Some(behind), Some(damage)) if behind.len() + damage.len() <= MAX_BEHIND => behind.extend(damage.iter().filter_map(|d| d.inside(width, height))),
                _ => b.behind = None,
            }
        }
        let buffer = &mut self.windows[i].buffers[bi];
        let proxy = buffer.proxy;
        debug_assert!(buffer.map.len() >= buf_w as usize * buf_h as usize * 4);
        // bring this buffer up to the frame: all of it, or the boxes it is behind
        let whole = [DamageRect { x: 0, y: 0, width, height }];
        let behind = buffer.behind.take();
        for r in behind.as_deref().unwrap_or(&whole) {
            for row in r.y as usize..(r.y + r.height) as usize {
                let src = &pixels[row * stride as usize + r.x as usize..][..r.width as usize];
                // SAFETY: the mapping holds buf_w * buf_h pixels, the box is
                // inside width x height (`DamageRect::inside`), width <= buf_w
                // and height <= buf_h. The mapping is page aligned, so aligned
                // for u32. `src` cannot overlap our private mapping.
                unsafe {
                    let dst = (buffer.map.as_mut_ptr() as *mut u32).add(row * buf_w as usize + r.x as usize);
                    ptr::copy_nonoverlapping(src.as_ptr(), dst, r.width as usize);
                }
            }
        }
        // it holds the newest frame now; keep the list's memory
        let mut behind = behind.unwrap_or_default();
        behind.clear();
        buffer.behind = Some(behind);
        self.windows[i].shown = Some((width, height));

        // wl_surface.attach(buffer: object, x: int, y: int)
        self.send(surface, p::wl_surface::REQ_ATTACH, &mut [obj(proxy), int(0), int(0)]);
        self.before_frame(i, width, height);
        match damage {
            // only these boxes of the buffer differ from the last frame:
            // the compositor draws (and scans out) only them again
            Some(damage) => {
                for d in damage.iter().filter_map(|d| d.inside(width, height)) {
                    self.send(surface, p::wl_surface::REQ_DAMAGE_BUFFER, &mut [int(d.x as i32), int(d.y as i32), int(d.width as i32), int(d.height as i32)]);
                }
            }
            None => {
                // Damage everything: (x, y, width, height).
                let all = &mut [int(0), int(0), int(i32::MAX), int(i32::MAX)];
                if self.version(surface) >= 4 {
                    self.send(surface, p::wl_surface::REQ_DAMAGE_BUFFER, all);
                } else {
                    self.send(surface, p::wl_surface::REQ_DAMAGE, all);
                }
            }
        }
        self.watch_frame(i);
        self.send(surface, p::wl_surface::REQ_COMMIT, &mut []);
        self.frame_committed(i, Instant::now());
        self.windows[i].buffers[bi].busy = true;
        self.set_mapped(i);
        self.flush();
        trace!("wayland: present {}x{} on window {} ({} buffers)", width, height, id.0, self.windows[i].buffers.len());
        Ok(())
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        // Windows hold an `Rc` to us, so none is left by now. Be safe anyway.
        for mut w in std::mem::take(&mut self.windows) {
            self.destroy_window_objects(&mut w);
        }
        // Free our side of every remaining object. The server frees its
        // side when the connection closes.
        for proxy in self.data_proxies() {
            self.free_proxy(proxy);
        }
        let lock = self.lock.take();
        for proxy in lock.iter().flat_map(|l| [l.relative, l.locked]) {
            self.free_proxy(proxy);
        }
        let proxies = [
            self.relative_manager,
            self.pointer_constraints,
            self.text_input,
            self.text_input_manager,
            self.primary_device,
            self.primary_manager,
            self.data_device,
            self.data_manager,
            self.cursor_device,
            self.pointer,
            self.keyboard,
            self.touch,
            self.seat,
            self.cursor_manager,
            self.effect_manager,
            self.kde_blur_manager,
            self.exporter,
            self.decoration_manager,
            self.fractional_manager,
            self.viewporter,
            self.wm_base,
            self.shm,
            self.compositor,
            self.registry,
        ];
        let outputs = std::mem::take(&mut self.outputs);
        for proxy in proxies.into_iter().chain(outputs.into_iter().map(|o| o.proxy)) {
            self.free_proxy(proxy);
        }
        // SAFETY: the display is valid and no proxy is used after this.
        // The capture queue and the library are still alive: they are
        // fields and drop after this function.
        unsafe {
            (self.wl.wl_display_flush)(self.display);
            (self.wl.wl_display_disconnect)(self.display);
        }
    }
}

// ---------------------------------------------------------------------------
// Backend and window objects
// ---------------------------------------------------------------------------

pub struct WaylandBackend {
    conn: Rc<RefCell<Conn>>,
    wake: Arc<WakeFd>,
    /// The desktop's dark mode and accent color (asked for on demand).
    appearance: Watcher,
}

impl WaylandBackend {
    pub fn connect() -> Result<WaylandBackend, Error> {
        WaylandBackend::connect_to(None)
    }

    /// Connects over `socket` (one end of a socket pair) instead of the
    /// compositor of `WAYLAND_DISPLAY`: for the tests with a fake
    /// compositor (`fake_compositor.rs`).
    #[cfg(test)]
    fn connect_fd(socket: OwnedFd) -> Result<WaylandBackend, Error> {
        WaylandBackend::connect_to(Some(socket))
    }

    fn connect_to(socket: Option<OwnedFd>) -> Result<WaylandBackend, Error> {
        let wl = WaylandLib::load(&["libwayland-client.so.0", "libwayland-client.so"])?;
        let xkb = Keyboard::new()?;
        let table = |name: &CStr| wl.lib.symbol(name).map(|p| p as *const wl_interface);
        let core = CoreInterfaces {
            registry: table(c"wl_registry_interface")?,
            compositor: table(c"wl_compositor_interface")?,
            surface: table(c"wl_surface_interface")?,
            shm: table(c"wl_shm_interface")?,
            shm_pool: table(c"wl_shm_pool_interface")?,
            buffer: table(c"wl_buffer_interface")?,
            seat: table(c"wl_seat_interface")?,
            pointer: table(c"wl_pointer_interface")?,
            keyboard: table(c"wl_keyboard_interface")?,
            touch: table(c"wl_touch_interface")?,
            output: table(c"wl_output_interface")?,
            callback: table(c"wl_callback_interface")?,
            data_device_manager: table(c"wl_data_device_manager_interface")?,
            data_device: table(c"wl_data_device_interface")?,
            data_source: table(c"wl_data_source_interface")?,
            region: table(c"wl_region_interface")?,
        };
        let wake = WakeFd::new()?;
        // SAFETY: null means "use WAYLAND_DISPLAY / WAYLAND_SOCKET". A
        // socket's fd belongs to libwayland from here on.
        let display = unsafe {
            match socket {
                None => (wl.wl_display_connect)(ptr::null()),
                Some(fd) => (wl.wl_display_connect_to_fd)(std::os::fd::IntoRawFd::into_raw_fd(fd)),
            }
        };
        if display.is_null() {
            let name = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
            return Err(Error(format!(
                "cannot connect to the Wayland display {name:?}: {}",
                std::io::Error::last_os_error()
            )));
        }
        // From here `Conn::drop` cleans up on every error path.
        let mut conn = Conn {
            display,
            core,
            registry: ptr::null_mut(),
            compositor: ptr::null_mut(),
            shm: ptr::null_mut(),
            wm_base: ptr::null_mut(),
            seat: ptr::null_mut(),
            viewporter: ptr::null_mut(),
            presentation: ptr::null_mut(),
            presentation_clock: CLOCK_MONOTONIC,
            fractional_manager: ptr::null_mut(),
            decoration_manager: ptr::null_mut(),
            effect_manager: ptr::null_mut(),
            effect_capabilities: 0,
            seat_caps: None,
            kde_blur_manager: ptr::null_mut(),
            cursor_manager: ptr::null_mut(),
            exporter: ptr::null_mut(),
            pointer_constraints: ptr::null_mut(),
            relative_manager: ptr::null_mut(),
            lock: None,
            pointer: ptr::null_mut(),
            keyboard: ptr::null_mut(),
            touch: ptr::null_mut(),
            touches: Touches::default(),
            cursor_device: ptr::null_mut(),
            data_manager: ptr::null_mut(),
            data_device: ptr::null_mut(),
            primary_manager: ptr::null_mut(),
            primary_device: ptr::null_mut(),
            text_input_manager: ptr::null_mut(),
            text_input: ptr::null_mut(),
            outputs: Vec::new(),
            windows: Vec::new(),
            events: Vec::new(),
            pointer_focus: None,
            pointer_pos: (0.0, 0.0),
            enter_serial: 0,
            axis: AxisFrame::default(),
            finger_scroll: false,
            keyboard_focus: None,
            mods: Modifiers::default(),
            repeat: None,
            repeat_rate: 25,
            repeat_delay: 600,
            input_serial: 0,
            button_serial: 0,
            buttons_down: 0,
            offers: Vec::new(),
            selections: [None, None],
            sources: [None, None],
            drop_in: None,
            dropping: None,
            drag_out: None,
            transfers: Vec::new(),
            poll_set: Vec::new(),
            life: super::linux_life::SystemWatch::new(),
            io: IoLog::default(),
            ime: TextInput::default(),
            dead: false,
            wake: wake.clone(),
            xkb,
            capture: Capture::new(wl.wl_proxy_add_dispatcher),
            wl,
        };
        // wl_display.get_registry(registry: new_id)
        conn.registry = conn.send_new(display, p::wl_display::REQ_GET_REGISTRY, conn.core.registry, None, &mut [new_id()]);
        if conn.registry.is_null() {
            return Err(Error("cannot create the Wayland registry".into()));
        }
        conn.listen(conn.registry, Kind::Registry);
        // First round trip: the list of globals (we bind them as they come).
        // Second: the first events of those globals (seat capabilities,
        // output scales).
        conn.roundtrip()?;
        conn.roundtrip()?;
        for (proxy, name) in [(conn.compositor, "wl_compositor"), (conn.shm, "wl_shm"), (conn.wm_base, "xdg_wm_base")] {
            if proxy.is_null() {
                return Err(Error(format!("the Wayland compositor does not support {name}")));
            }
        }
        trace!(
            "wayland: connected (viewporter: {}, fractional scale: {}, server decorations: {}, cursor shapes: {}, \
             clipboard: {}, primary selection: {}, text input: {}, pointer lock: {}, blur behind windows: {:?})",
            !conn.viewporter.is_null(),
            !conn.fractional_manager.is_null(),
            !conn.decoration_manager.is_null(),
            !conn.cursor_manager.is_null(),
            !conn.data_device.is_null(),
            !conn.primary_device.is_null(),
            !conn.text_input.is_null(),
            !conn.pointer_constraints.is_null() && !conn.relative_manager.is_null(),
            conn.blur_way()
        );
        let appearance = Watcher::new(wake.clone());
        Ok(WaylandBackend { conn: Rc::new(RefCell::new(conn)), wake, appearance })
    }
}

impl BackendImpl for WaylandBackend {
    fn kind(&self) -> Backend {
        Backend::Wayland
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        self.conn.borrow_mut().create_window(id, desc)?;
        Ok(Box::new(WaylandWindow { conn: self.conn.clone(), id }))
    }

    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        let deadline = timeout.map(|t| Instant::now() + t);
        let mut conn = self.conn.borrow_mut();
        let mut woken = false;
        // Even with a zero timeout we look at the socket once.
        let mut polled = false;
        loop {
            if self.appearance.take_changed() {
                // dark mode or the accent color changed: draw again
                conn.windows.iter_mut().for_each(|w| w.redraw = true);
            }
            conn.dispatch_pending();
            conn.collect_redraws();
            let now = Instant::now();
            conn.fire_repeat(now);
            conn.fire_frame_timers(now);
            // Events wait (made by the app with `inject`, by a timer, or
            // read earlier): the socket is still read once, without
            // waiting, before they go. Else an app that always has events
            // would never read it, and the compositor's queue to us would
            // fill up: no frame callbacks, no answer to its pings, input
            // that stays in the socket.
            let ready = !conn.events.is_empty() || woken;
            if ready && polled {
                break;
            }
            let mut wait = if ready { Some(Duration::ZERO) } else { deadline.map(|d| d.saturating_duration_since(now)) };
            if polled && wait.is_some_and(|w| w.is_zero()) {
                break;
            }
            let frames = conn.windows.iter().filter_map(|w| w.clock.deadline()).min();
            let timers = [conn.repeat.as_ref().map(|r| r.next), conn.transfer_deadline(), frames];
            for until in timers.into_iter().flatten() {
                let until = until.saturating_duration_since(now);
                wait = Some(wait.map_or(until, |w| w.min(until)));
            }
            woken |= conn.poll(wait);
            polled = true;
        }
        let events = std::mem::take(&mut conn.events);
        if super::log_enabled()
            && let Some(line) = conn.io.turn(events.len(), Instant::now())
        {
            trace!("{line}");
        }
        events
    }

    fn inject(&mut self, event: Event) {
        self.conn.borrow_mut().events.push(event);
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        self.wake.clone()
    }

    fn appearance(&self) -> crate::Appearance {
        let mut a = self.appearance.get();
        // a touch screen and a mouse, as the seat says (touch itself is not read yet)
        if let Some(caps) = self.conn.borrow().seat_caps {
            a.pointer = crate::PointerDevices::from_devices(caps & 1 != 0, caps & 4 != 0);
        }
        a
    }

    fn online(&self) -> bool {
        self.conn.borrow().life.online()
    }
}

/// What drives the frame clocks: the compositor's frame callbacks, or a
/// timer when `RF_FRAME_CLOCK=timer` asks for it.
fn clock_source() -> FrameSource {
    if super::timer_clock_forced() { FrameSource::Timer } else { FrameSource::Display }
}

struct WaylandWindow {
    conn: Rc<RefCell<Conn>>,
    id: WindowId,
}

impl WindowImpl for WaylandWindow {
    fn id(&self) -> WindowId {
        self.id
    }

    fn subpixel(&self) -> Subpixel {
        let conn = self.conn.borrow();
        conn.win_index(self.id).map_or(Subpixel::Unknown, |i| conn.subpixel(&conn.windows[i]))
    }

    fn size(&self) -> (u32, u32, f32) {
        let conn = self.conn.borrow();
        match conn.win_index(self.id) {
            Some(i) => {
                let w = &conn.windows[i];
                (w.width, w.height, conn.scale120(w) as f32 / 120.0)
            }
            None => (1, 1, 1.0),
        }
    }

    fn set_title(&mut self, title: &str) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id) {
            let title = cstring(title);
            conn.send(conn.windows[i].toplevel, p::xdg_toplevel::REQ_SET_TITLE, &mut [wl_argument { s: title.as_ptr() }]);
            conn.flush();
        }
    }

    fn transparent(&self) -> bool {
        // every Wayland surface can be transparent
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].transparent)
    }

    fn set_material(&mut self, material: Material) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id) {
            conn.windows[i].material = material;
            conn.apply_material(i);
        }
    }

    fn material(&self) -> Material {
        let conn = self.conn.borrow();
        conn.win_index(self.id).map_or(Material::None, |i| conn.shown_material(&conn.windows[i]))
    }

    fn set_size(&mut self, width: u32, height: u32) {
        // A client picks its own size, unless the compositor gave one
        // (tiled, maximized, fullscreen): then the next configure wins.
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id)
            && !conn.windows[i].toplevel.is_null()
        {
            (conn.windows[i].width, conn.windows[i].height) = (width, height);
            conn.announce(i);
        }
    }

    fn set_min_size(&mut self, size: Option<(u32, u32)>) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id) {
            let (w, h) = size.unwrap_or((0, 0)); // 0: no minimum
            conn.send(conn.windows[i].toplevel, p::xdg_toplevel::REQ_SET_MIN_SIZE, &mut [int(w as i32), int(h as i32)]);
            conn.flush();
        }
    }

    fn set_visible(&mut self, visible: bool) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id)
            && !visible
            && !conn.windows[i].toplevel.is_null()
        {
            conn.windows[i].hidden = true;
            conn.send(conn.windows[i].toplevel, p::xdg_toplevel::REQ_SET_MINIMIZED, &mut []);
            conn.flush();
            conn.tell_shown(i);
        }
    }

    fn is_visible(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| !conn.windows[i].hidden)
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id) {
            let toplevel = conn.windows[i].toplevel;
            if fullscreen {
                // no output: the compositor picks the screen
                conn.send(toplevel, p::xdg_toplevel::REQ_SET_FULLSCREEN, &mut [obj(ptr::null_mut())]);
            } else {
                conn.send(toplevel, p::xdg_toplevel::REQ_UNSET_FULLSCREEN, &mut []);
            }
            conn.flush();
        }
    }

    fn is_fullscreen(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].fullscreen)
    }

    fn set_maximized(&mut self, maximized: bool) {
        let conn = self.conn.borrow();
        if let Some(i) = conn.win_index(self.id)
            && !conn.windows[i].toplevel.is_null()
        {
            let req = if maximized { p::xdg_toplevel::REQ_SET_MAXIMIZED } else { p::xdg_toplevel::REQ_UNSET_MAXIMIZED };
            conn.send(conn.windows[i].toplevel, req, &mut []);
            conn.flush();
        }
    }

    fn is_maximized(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].maximized)
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id)
            && conn.windows[i].cursor != cursor
        {
            conn.windows[i].cursor = cursor;
            conn.apply_cursor(self.id);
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
        self.conn.borrow_mut().accept_drop(self.id, mime, action);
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

    fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        // Whole pixels that cover the area.
        let (x0, y0) = (x.floor(), y.floor());
        let area = [x0 as i32, y0 as i32, (x + width - x0).ceil() as i32, (y + height - y0).ceil() as i32];
        self.conn.borrow_mut().set_ime_cursor_area(self.id, area);
    }

    fn raw_handle(&self) -> RawHandle {
        let conn = self.conn.borrow();
        let surface = conn.win_index(self.id).map_or(ptr::null_mut(), |i| conn.windows[i].surface);
        RawHandle::Wayland { display: conn.display.cast(), surface: surface.cast() }
    }

    fn export_handle(&self) -> Option<String> {
        self.conn.borrow_mut().export_handle(self.id)
    }

    fn ready(&self) -> bool {
        let conn = self.conn.borrow();
        conn.win_index(self.id).is_some_and(|i| conn.windows[i].configured)
    }

    fn presented(&mut self, at: Instant) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id)
            && conn.windows[i].configured
        {
            conn.frame_committed(i, at);
            conn.set_mapped(i);
            // (a GPU frame without `will_present`: ack late, not never)
            if let Some(serial) = conn.windows[i].acks.frame() {
                let xdg = conn.windows[i].xdg_surface;
                conn.send(xdg, p::xdg_surface::REQ_ACK_CONFIGURE, &mut [uint(serial)]);
            }
        }
    }

    fn frame_count(&self) -> u64 {
        let conn = self.conn.borrow();
        conn.win_index(self.id).map_or(0, |i| conn.windows[i].frame_count)
    }

    fn request_frame(&mut self) -> Option<FrameTime> {
        let mut conn = self.conn.borrow_mut();
        let i = conn.win_index(self.id)?;
        // Until the compositor reported a shown frame (with the exact
        // interval), the interval is the refresh rate of the window's output.
        let interval = conn.output_interval(Some(&conn.windows[i]));
        let w = &mut conn.windows[i];
        if !w.clock.has_phase() && w.clock.interval() != interval {
            w.clock.set_source(interval, w.clock.source());
        }
        w.clock.request(Instant::now())
    }

    fn will_present(&mut self, width: u32, height: u32) {
        let mut conn = self.conn.borrow_mut();
        if let Some(i) = conn.win_index(self.id)
            && conn.windows[i].configured
        {
            conn.watch_frame(i);
            conn.windows[i].clock.presented(Instant::now());
            // the swapchain commits right after this: a frame at the
            // window's size answers the configure that waits, and the
            // viewport maps its buffer (see `frame_map`)
            conn.before_frame(i, width, height);
        }
    }

    fn frame_interval(&self) -> Duration {
        let conn = self.conn.borrow();
        conn.win_index(self.id).map_or(super::frame_clock::DEFAULT_FRAME_INTERVAL, |i| conn.windows[i].clock.interval())
    }
}

impl Drop for WaylandWindow {
    fn drop(&mut self) {
        self.conn.borrow_mut().destroy_window(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_shapes_match_the_protocol() {
        assert_eq!(cursor_shape(CursorIcon::Default), 1);
        assert_eq!(cursor_shape(CursorIcon::Pointer), 4);
        assert_eq!(cursor_shape(CursorIcon::Crosshair), 8);
        assert_eq!(cursor_shape(CursorIcon::Text), 9);
        assert_eq!(cursor_shape(CursorIcon::Move), 13);
        assert_eq!(cursor_shape(CursorIcon::NotAllowed), 15);
        assert_eq!(cursor_shape(CursorIcon::Grab), 16);
        assert_eq!(cursor_shape(CursorIcon::Grabbing), 17);
        assert_eq!(cursor_shape(CursorIcon::ResizeHorizontal), 26);
        assert_eq!(cursor_shape(CursorIcon::ResizeVertical), 27);
        assert_eq!(cursor_shape(CursorIcon::ResizeNesw), 28);
        assert_eq!(cursor_shape(CursorIcon::ResizeNwse), 29);
    }

    #[test]
    fn exported_handles_are_named_for_the_portal() {
        assert_eq!(portal_handle("a1b2-c3"), "wayland:a1b2-c3");
        let e = &p::zxdg_exported_v2::INTERFACE.0;
        assert_eq!((e.method_count, e.event_count), (1, 1));
        let x = &p::zxdg_exporter_v2::INTERFACE.0;
        // SAFETY: the tables are static and hold `*_count` entries.
        unsafe {
            assert_eq!(CStr::from_ptr(x.name), c"zxdg_exporter_v2");
            let m = &*x.methods.add(p::zxdg_exporter_v2::REQ_EXPORT_TOPLEVEL as usize);
            assert_eq!((CStr::from_ptr(m.name), CStr::from_ptr(m.signature)), (c"export_toplevel", c"no"));
            let ev = &*e.events.add(p::zxdg_exported_v2::EV_HANDLE as usize);
            assert_eq!((CStr::from_ptr(ev.name), CStr::from_ptr(ev.signature)), (c"handle", c"s"));
        }
    }

    #[test]
    fn popup_grabs_follow_the_protocol() {
        // on a normal window: as asked
        assert!(popup_grab(true, None, true));
        assert!(!popup_grab(false, None, true));
        // a sub-menu of a grabbing menu always grabs
        assert!(popup_grab(false, Some(true), true));
        // never a grab on a popup without one (a protocol error)
        assert!(!popup_grab(true, Some(false), true));
        // no input serial: no grab (the compositor would close it at once)
        assert!(!popup_grab(true, None, false));
    }

    #[test]
    fn evdev_buttons() {
        assert_eq!(mouse_button(0x110), MouseButton::Left);
        assert_eq!(mouse_button(0x111), MouseButton::Right);
        assert_eq!(mouse_button(0x112), MouseButton::Middle);
        assert_eq!(mouse_button(0x113), MouseButton::Other(0x113));
    }

    /// A window that is resized while frames are on their way: for every
    /// commit, the buffer, the viewport and the size the frame was laid
    /// out for must agree. A frame is never shown stretched.
    #[test]
    fn a_frame_is_never_shown_at_a_size_it_was_not_drawn_for() {
        for scale120 in [120u32, 150, 180, 240] {
            let scale = scale120 as f32 / 120.0;
            for (logical, drawn_for) in [((800, 600), (800, 600)), ((900, 650), (800, 600)), ((700, 500), (800, 600)), ((801, 601), (800, 600))] {
                // the frame was laid out for `drawn_for` (logical pixels)
                // and drawn into a buffer of that size in device pixels
                let buffer = crate::physical_size(drawn_for.0, drawn_for.1, scale);
                let map = frame_map(buffer, logical, scale120);
                // the size the compositor shows the buffer at, in device
                // pixels: no more than rounding apart from the buffer
                let shown = map.source.map_or(buffer, |s| (s[2], s[3]));
                for (dest, px) in [(map.destination.0, shown.0), (map.destination.1, shown.1)] {
                    let stretch = dest as f32 * scale / px as f32;
                    assert!((stretch - 1.0).abs() * px as f32 <= 1.0, "scale {scale}: {buffer:?} for {drawn_for:?} on {logical:?} shown at {map:?}");
                }
                // only a frame at the window's size answers the configure
                assert_eq!(map.fits, logical == drawn_for, "{logical:?} {drawn_for:?} at {scale}");
                if map.fits {
                    assert_eq!(map.destination, logical);
                } else {
                    assert_eq!(map.destination, drawn_for, "shown at the size it was drawn for");
                }
            }
        }
    }

    #[test]
    fn a_frame_at_the_window_size_is_cropped_to_the_rounded_size() {
        // 801 x 1.25 = 1001.25: the app draws 1002, the compositor expects 1001
        let map = frame_map((1002, 752), (801, 601), 150);
        assert_eq!(map, FrameMap { source: Some([0, 0, 1001, 751]), destination: (801, 601), fits: true });
        // whole numbers: the whole buffer
        assert_eq!(frame_map((1600, 1200), (800, 600), 240), FrameMap { source: None, destination: (800, 600), fits: true });
    }

    #[test]
    fn fractional_scale_rounding() {
        // 120 = scale 1, 150 = 1.25, 180 = 1.5.
        assert_eq!(round_scale120(800, 120), 800);
        assert_eq!(round_scale120(801, 150), 1001); // 1001.25
        assert_eq!(round_scale120(803, 150), 1004); // 1003.75
        assert_eq!(round_scale120(101, 180), 152); // 151.5 rounds up
        assert_eq!(round_scale120(0, 120), 1);
        // The rounded size never exceeds the `ceil` size that apps present.
        for w in 1..3000u32 {
            for s in [120u32, 135, 150, 165, 180, 210, 240, 360] {
                let ceil = crate::physical_size(w, 1, s as f32 / 120.0).0;
                assert_eq!(ceil as u64, (w as u64 * s as u64).div_ceil(120), "{w} at {s}");
                assert!(round_scale120(w, s) <= ceil);
            }
        }
    }

    #[test]
    fn wheel_deltas() {
        // Touchpad: pixel values pass through. Axis 0 is vertical.
        let f = AxisFrame { px: [12.5, -3.0], ..AxisFrame::default() };
        assert_eq!(f.deltas(), (-3.0, 12.5));
        // Wheel with value120: one notch down, half a notch left.
        let f = AxisFrame { px: [15.0, -7.5], v120: [120, -60], ..AxisFrame::default() };
        assert_eq!(f.deltas(), (-WHEEL_NOTCH_PX / 2.0, WHEEL_NOTCH_PX));
        assert_eq!(f.source(), WheelSource::Wheel);
        // Old seats: discrete steps.
        let f = AxisFrame { px: [-30.0, 0.0], discrete: [-2, 0], ..AxisFrame::default() };
        assert_eq!(f.deltas(), (0.0, -2.0 * WHEEL_NOTCH_PX));
        // The source decides when there are no notches.
        let f = AxisFrame { px: [3.0, 0.0], source: Some(AXIS_SOURCE_FINGER), ..AxisFrame::default() };
        assert_eq!(f.source(), WheelSource::Touchpad);
        assert_eq!(AxisFrame { source: Some(3), ..f }.source(), WheelSource::Wheel);
        assert_eq!(AxisFrame { source: None, ..f }.source(), WheelSource::Unknown);
    }

    #[test]
    fn interface_tables_are_consistent() {
        let t = &p::xdg_toplevel::INTERFACE.0;
        assert_eq!(t.method_count, 14);
        assert_eq!(t.event_count, 4);
        // SAFETY: the tables are static and hold `*_count` entries.
        unsafe {
            assert_eq!(CStr::from_ptr(t.name), c"xdg_toplevel");
            let m = &*t.methods.add(p::xdg_toplevel::REQ_SET_TITLE as usize);
            assert_eq!(CStr::from_ptr(m.name), c"set_title");
            assert_eq!(CStr::from_ptr(m.signature), c"s");
            let e = &*t.events.add(p::xdg_toplevel::EV_CONFIGURE as usize);
            assert_eq!(CStr::from_ptr(e.signature), c"iia");
            let s = &p::xdg_surface::INTERFACE.0;
            let m = &*s.methods.add(p::xdg_surface::REQ_ACK_CONFIGURE as usize);
            assert_eq!(CStr::from_ptr(m.name), c"ack_configure");
        }
    }
}
