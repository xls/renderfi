//! The web build: the router uses the browser's History API and URL.
//!
//! The page's side is the loader `web/renderfi.js`:
//! - `env.rf_router_push(index, ptr, len, replace)`: `history.pushState({ rf: index }, "", url)`
//!   (or `replaceState`).
//! - `env.rf_router_go(delta)`: `history.go(delta)`.
//! - `env.rf_router_location()`: the loader calls the export
//!   `rf_router_location_text(index, ptr, len)` at once with the page's URL
//!   (path, query and hash) and the index of its entry (`history.state.rf`,
//!   or 0 for a page the router has not seen).
//! - On `popstate` the loader calls the export `rf_router_popstate(index, ptr,
//!   len)` and wakes the program; [`crate::Router::poll`] takes it.
//!
//! The text's memory comes from the export `rf_web_alloc` of rf-platform.

use crate::HistoryHost;
use std::cell::RefCell;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn rf_router_push(index: u32, url: *const u8, len: usize, replace: u32);
    fn rf_router_go(delta: i32);
    fn rf_router_location();
}

thread_local! {
    static LOCATION: RefCell<(usize, String)> = const { RefCell::new((0, String::new())) };
    static POPPED: RefCell<Vec<(usize, String)>> = const { RefCell::new(Vec::new()) };
}

/// The browser's history.
pub struct BrowserHistory;

impl HistoryHost for BrowserHistory {
    fn push(&mut self, url: &str, index: usize, replace: bool) {
        unsafe { rf_router_push(index as u32, url.as_ptr(), url.len(), replace as u32) }
    }
    fn go(&mut self, delta: i32) {
        unsafe { rf_router_go(delta) }
    }
}

/// The page's entry index and URL.
pub fn location() -> (usize, String) {
    unsafe { rf_router_location() };
    LOCATION.with(|l| l.borrow().clone())
}

/// The popstates since the last call.
pub(crate) fn take_popstates() -> Vec<(usize, String)> {
    POPPED.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// Text from the loader: `len` bytes from `rf_web_alloc(len)`, freed here.
unsafe fn take_text(data: *mut u8, len: usize) -> String {
    if data.is_null() {
        return String::new();
    }
    let bytes = unsafe { Vec::from_raw_parts(data, len, len.max(1)) };
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The answer to `rf_router_location`.
///
/// # Safety
/// `data` is `len` bytes from `rf_web_alloc(len)` (or null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_router_location_text(index: u32, data: *mut u8, len: usize) {
    let url = unsafe { take_text(data, len) };
    LOCATION.with(|l| *l.borrow_mut() = (index as usize, url));
}

/// The browser moved in its history (`popstate`).
///
/// # Safety
/// `data` is `len` bytes from `rf_web_alloc(len)` (or null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_router_popstate(index: u32, data: *mut u8, len: usize) {
    let url = unsafe { take_text(data, len) };
    POPPED.with(|p| p.borrow_mut().push((index as usize, url)));
}
