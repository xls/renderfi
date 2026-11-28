//! The web page: a hidden copy of the tree in the DOM, with ARIA roles,
//! which the browser gives to the screen reader (see `web_map` for what
//! the copy says and `web/renderfi.js` for the page's side).
//!
//! It starts off. The page shows one hidden button, "Turn on screen reader
//! support"; a screen reader user presses it, the page calls
//! `rf_access_enable`, snapshots start, and the first one builds the copy.
//! After that each snapshot becomes the few edits it needs, sent to the page
//! in one call (`rf_access_apply`). The page's events (a click from the
//! screen reader, a moved focus, a new slider value) come back as lines
//! through `rf_access_event` and go to the UI thread as [`Request`]s.
//!
//! The page has one thread: `post` and the exports run on it, so the state
//! is a thread local. The page is never called while the state is borrowed
//! (the page may call an export back at once, for example on a focus change).
//!
//! The bridge holds back snapshots during animations and wakes the UI later
//! with a thread, which the web does not have. So after each snapshot the
//! page sets a timer (`rf_access_timer`) a bit longer than the bridge's
//! interval; when it fires (`rf_access_refresh`) a fresh snapshot is asked
//! for. A fresh snapshot with no changes sets no new timer, so this ends.

use super::web_map::{self, Page};
use crate::{Link, Options, Request, Update, WindowKey};
use std::cell::RefCell;

/// What Rust asks of the page. `web/renderfi.js` has each of these.
mod js {
    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// The bridge exists: show the button that turns it on (`active`
        /// 0), or say that it is on already (1, `Options::force`).
        pub fn rf_access_ready(active: u32);
        /// Apply edits to the copy: a JSON array (see `web_map`).
        pub fn rf_access_apply(ops: *const u8, len: usize);
        /// Call `rf_access_refresh` after this many milliseconds; a new
        /// call replaces the last one.
        pub fn rf_access_timer(ms: f64);
    }
}

struct Web {
    link: Link,
    page: Page,
    /// The timer asked for the snapshot that comes next.
    refreshing: bool,
    /// The timer's time; None: snapshots are never held back.
    delay_ms: Option<f64>,
}

thread_local! {
    static WEB: RefCell<Option<Web>> = const { RefCell::new(None) };
}

pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    let rate = if options.snapshots_per_second == 0 { 10 } else { options.snapshots_per_second };
    // (the bridge's interval, plus time for the frame that comes late)
    let delay_ms = (rate != u32::MAX).then(|| 1000.0 / rate as f64 + 50.0);
    if options.force {
        link.set_active(true);
    }
    WEB.with(|w| *w.borrow_mut() = Some(Web { link, page: Page::new(&options.app_name), refreshing: false, delay_ms }));
    // SAFETY: an import of the page that takes a number.
    unsafe { js::rf_access_ready(options.force as u32) };
    Some(Box::new(post))
}

/// An update from the UI thread: keep it, and send the page its edits.
fn post(u: Update) {
    let (ops, timer) = WEB.with(|w| {
        let mut w = w.borrow_mut();
        let Some(w) = w.as_mut() else { return (Vec::new(), None) };
        let snapshot = matches!(u, Update::Snapshot(..));
        let ops = w.page.update(u);
        // a snapshot held back during an animation must still come: one
        // more after each, unless the timer's own snapshot changed nothing
        let timer = if snapshot && (!w.refreshing || !ops.is_empty()) { w.delay_ms } else { None };
        if snapshot {
            w.refreshing = false;
        }
        (ops, timer)
    });
    if !ops.is_empty() {
        let text = web_map::encode(&ops);
        // SAFETY: the page reads `len` bytes at `ops` during the call.
        unsafe { js::rf_access_apply(text.as_ptr(), text.len()) };
    }
    if let Some(ms) = timer {
        // SAFETY: an import of the page that takes a number.
        unsafe { js::rf_access_timer(ms) };
    }
}

/// The link, while the bridge runs.
fn link() -> Option<Link> {
    WEB.with(|w| w.try_borrow().ok().and_then(|w| w.as_ref().map(|w| w.link.clone())))
}

/// Text the page gave: `len` bytes at `ptr`, from `rf_web_alloc` of
/// rf-platform (a `Vec<u8>` with room for `len.max(1)` bytes). Freed here.
///
/// # Safety
/// `ptr` and `len` are from one `rf_web_alloc` call, filled by the page.
unsafe fn take_text(ptr: *mut u8, len: usize) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise; the capacity is the one `rf_web_alloc` gave.
    let bytes = unsafe { Vec::from_raw_parts(ptr, len, len.max(1)) };
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What the page tells the bridge. `web/renderfi.js` calls these.
pub mod exports {
    use super::*;

    /// The user turned screen reader support on (the page's button, or
    /// the loader's `accessibility: "on"`): snapshots start.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_access_enable() {
        if let Some(link) = link() {
            link.set_active(true);
        }
    }

    /// The timer of `rf_access_timer` fired: ask for a fresh snapshot.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_access_refresh() {
        let link = WEB.with(|w| {
            let mut w = w.try_borrow_mut().ok()?;
            let w = w.as_mut().filter(|w| w.link.is_active())?;
            w.refreshing = true;
            Some(w.link.clone())
        });
        if let Some(link) = link {
            link.refresh();
        }
    }

    /// An event of the copy (one line, see `web_map::request`).
    ///
    /// # Safety
    /// The pointer is from `rf_web_alloc`, with this length.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rf_access_event(ptr: *mut u8, len: usize) {
        // SAFETY: the caller's promise.
        let line = unsafe { take_text(ptr, len) };
        let asked: Option<(Link, (WindowKey, Request))> = WEB.with(|w| {
            let w = w.try_borrow().ok()?;
            let w = w.as_ref()?;
            Some((w.link.clone(), w.page.request(&line)?))
        });
        if let Some((link, (key, r))) = asked {
            link.request(key, r);
        }
    }
}
