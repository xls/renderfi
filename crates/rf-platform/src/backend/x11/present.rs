//! The display's frames on X11: the Present extension.
//!
//! `PresentNotifyMSC` asks the server to tell when the screen starts its
//! next frame (MSC: the count of the screen's frames; UST: the time of
//! one, in microseconds of the monotonic clock). That is the frame clock
//! of an X11 window, for CPU frames and for a GPU swapchain alike.
//!
//! The events are XGE events with 64 bit fields. Xlib alone cannot read
//! them (that needs libXpresent, which few systems have). So this goes
//! the way Mesa goes: the XCB connection under the Xlib display
//! (`XGetXCBConnection`), with the events of our own event id sent to a
//! queue of their own (`xcb_register_for_special_xge`). Xlib never sees
//! them. Everything is loaded at run time (rf-syslib); when a library or
//! the extension is missing, the backend uses a timer.
//!
//! Under XWayland the backend uses the timer too. XWayland counts a
//! window's frames by the frame callbacks of its Wayland surface, which
//! only come after new content: measured, the answer comes at once or
//! after a quarter of a second, never with the display's frame.

use std::ffi::{c_int, c_void};
use rf_util::time::Instant;
use std::time::Duration;

use super::ffi::Display;
use crate::backend::linux_sys::{CLOCK_MONOTONIC, instant_of};

rf_syslib::syslib! {
    /// libX11-xcb: the XCB connection of an Xlib display.
    struct X11Xcb {
        dynamic: ["libX11-xcb.so.1", "libX11-xcb.so"],
        fn XGetXCBConnection(display: *mut Display) -> *mut c_void;
    }
}

rf_syslib::syslib! {
    /// libxcb: event ids and queues for special events.
    struct Xcb {
        dynamic: ["libxcb.so.1", "libxcb.so"],
        fn xcb_generate_id(c: *mut c_void) -> u32;
        fn xcb_flush(c: *mut c_void) -> c_int;
        fn xcb_get_extension_data(c: *mut c_void, ext: *mut c_void) -> *const ExtensionReply;
        fn xcb_register_for_special_xge(c: *mut c_void, ext: *mut c_void, eid: u32, stamp: *mut u32) -> *mut c_void;
        fn xcb_unregister_for_special_event(c: *mut c_void, queue: *mut c_void);
        fn xcb_poll_for_special_event(c: *mut c_void, queue: *mut c_void) -> *mut u8;
    }
}

rf_syslib::syslib! {
    /// libxcb-present: the requests of the Present extension. (The
    /// functions return a cookie: a struct of one `u32`.)
    struct XcbPresent {
        dynamic: ["libxcb-present.so.0", "libxcb-present.so"],
        fn xcb_present_select_input(c: *mut c_void, eid: u32, window: u32, event_mask: u32) -> u32;
        fn xcb_present_notify_msc(c: *mut c_void, window: u32, serial: u32, target_msc: u64, divisor: u64, remainder: u64) -> u32;
    }
}

unsafe extern "C" {
    fn free(p: *mut c_void);
}

/// `xcb_extension_t`: an extension's name for XCB (XCB writes the id).
#[repr(C)]
struct Extension {
    name: *const std::ffi::c_char,
    global_id: c_int,
}

/// `xcb_query_extension_reply_t`.
#[repr(C)]
struct ExtensionReply {
    response_type: u8,
    pad0: u8,
    sequence: u16,
    length: u32,
    present: u8,
    major_opcode: u8,
    first_event: u8,
    first_error: u8,
}

/// `XCB_PRESENT_EVENT_MASK_COMPLETE_NOTIFY`.
const MASK_COMPLETE_NOTIFY: u32 = 2;
/// `XCB_PRESENT_COMPLETE_NOTIFY`.
const EVENT_COMPLETE_NOTIFY: u16 = 1;
/// `XCB_PRESENT_COMPLETE_KIND_NOTIFY_MSC`.
const KIND_NOTIFY_MSC: u8 = 1;

/// The Present extension of a connection.
pub struct Present {
    xcb: &'static Xcb,
    present: &'static XcbPresent,
    conn: *mut c_void,
    /// `xcb_present_id`: the extension's name for XCB.
    ext: *mut c_void,
}

/// The frame events of one window.
pub struct WindowFrames {
    /// The XCB queue that gets this window's Present events.
    queue: *mut c_void,
    window: u32,
    /// A `PresentNotifyMSC` is on its way: the answer is the next frame.
    pub asked: bool,
    /// The last frame the server told: time (UST) and count (MSC).
    last: Option<(u64, u64)>,
}

/// One frame of the screen, as the server told it.
pub struct ScreenFrame {
    /// When the frame started; `None` when the server's time is not the
    /// monotonic clock (then only "now" is known).
    pub time: Option<Instant>,
    /// The time between two frames, when two were told.
    pub interval: Option<Duration>,
    /// The count of the screen's frames.
    pub msc: u64,
}

impl Present {
    /// The extension of `display`, when the libraries and the server have it.
    pub fn open(display: *mut Display) -> Result<Present, String> {
        let (x11xcb, xcb, present) = (X11Xcb::get()?, Xcb::get()?, XcbPresent::get()?);
        let ext = rf_syslib::Library::open(&["libxcb-present.so.0", "libxcb-present.so"])?.sym("xcb_present_id")?;
        // SAFETY: an open Xlib display; the XCB connection lives as long
        // as it. `ext` is libxcb-present's extension record.
        unsafe {
            let conn = (x11xcb.XGetXCBConnection)(display);
            if conn.is_null() {
                return Err("the display has no XCB connection".into());
            }
            let reply = (xcb.xcb_get_extension_data)(conn, ext);
            if reply.is_null() || (*reply).present == 0 {
                return Err("the X server has no Present extension".into());
            }
            // (the record must live as long as the connection: XCB keeps its address)
            let xwayland: *mut Extension = Box::leak(Box::new(Extension { name: c"XWAYLAND".as_ptr(), global_id: 0 }));
            let reply = (xcb.xcb_get_extension_data)(conn, xwayland.cast());
            if !reply.is_null() && (*reply).present != 0 {
                return Err("XWayland does not tell the display's frames".into());
            }
            Ok(Present { xcb, present, conn, ext })
        }
    }

    /// Start to get the frame events of `window`.
    pub fn watch(&self, window: u64) -> Option<WindowFrames> {
        let window = window as u32;
        // SAFETY: a live connection and a window of ours. The queue is
        // freed in `unwatch`.
        unsafe {
            let eid = (self.xcb.xcb_generate_id)(self.conn);
            // (before the select: no event can be missed)
            let queue = (self.xcb.xcb_register_for_special_xge)(self.conn, self.ext, eid, std::ptr::null_mut());
            if queue.is_null() {
                return None;
            }
            (self.present.xcb_present_select_input)(self.conn, eid, window, MASK_COMPLETE_NOTIFY);
            Some(WindowFrames { queue, window, asked: false, last: None })
        }
    }

    /// The window is going away.
    pub fn unwatch(&self, frames: WindowFrames) {
        // SAFETY: the queue came from `watch` and is not used again.
        unsafe { (self.xcb.xcb_unregister_for_special_event)(self.conn, frames.queue) };
    }

    /// Ask to be told when the screen starts its next frame. One answer
    /// comes ([`Present::poll`]); asking again before it does nothing.
    pub fn ask(&self, frames: &mut WindowFrames) {
        if std::mem::replace(&mut frames.asked, true) {
            return;
        }
        self.notify(frames);
    }

    /// Send the request: for the frame after the last one the server
    /// told. Before it told any, a target of 0 is answered at once with
    /// the current frame (`poll` then asks for the one after it).
    fn notify(&self, frames: &WindowFrames) {
        let target = frames.last.map_or(0, |(_, msc)| msc + 1);
        // SAFETY: a live connection and window.
        unsafe {
            (self.present.xcb_present_notify_msc)(self.conn, frames.window, 0, target, 0, 0);
            (self.xcb.xcb_flush)(self.conn);
        }
    }

    /// The screen's frames that the server told since the last call (the
    /// newest one; older ones only give the interval). Never waits.
    pub fn poll(&self, frames: &mut WindowFrames) -> Option<ScreenFrame> {
        let mut newest = None;
        loop {
            // SAFETY: a live connection and queue. The event is ours to free.
            let event = unsafe { (self.xcb.xcb_poll_for_special_event)(self.conn, frames.queue) };
            if event.is_null() {
                break;
            }
            // xcb_present_complete_notify_event_t (packed): event_type at
            // 8, kind at 10, ust at 24, msc at 36
            // SAFETY: an XGE event of the Present extension is at least 44 bytes.
            let (event_type, kind, ust, msc) = unsafe {
                let read = (event.add(8).cast::<u16>().read_unaligned(), event.add(10).read(), event.add(24).cast::<u64>().read_unaligned(), event.add(36).cast::<u64>().read_unaligned());
                free(event.cast());
                read
            };
            if event_type != EVENT_COMPLETE_NOTIFY || kind != KIND_NOTIFY_MSC {
                continue;
            }
            let Some((_, known)) = frames.last else {
                // the answer to the first question: the frame the screen
                // is in now. The next one is the frame to wait for.
                frames.last = Some((ust, msc));
                self.notify(frames);
                continue;
            };
            if msc <= known {
                // (not a new frame: the server answered early) ask again
                self.notify(frames);
                continue;
            }
            frames.asked = false;
            let interval = frames.last.and_then(|(ust0, msc0)| {
                let (frames_passed, micros) = (msc.checked_sub(msc0)?, ust.checked_sub(ust0)?);
                (1..=16).contains(&frames_passed).then(|| Duration::from_micros(micros / frames_passed))
            });
            frames.last = Some((ust, msc));
            let time = instant_of(CLOCK_MONOTONIC, ust / 1_000_000, (ust % 1_000_000) as u32 * 1000);
            newest = Some(ScreenFrame { time, interval, msc });
        }
        newest
    }
}
