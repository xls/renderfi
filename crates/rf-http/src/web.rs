//! The web: requests go through the page's `fetch`.
//!
//! A browser never lets a program wait, so [`crate::get`] cannot work here
//! (it fails: there are no sockets). [`fetch`] starts a request and returns
//! at once; the answer comes later, when the page calls the program again.
//!
//! The page's side is the loader `web/renderfi.js`: the import
//! `env.rf_http_fetch` starts the request, and the loader calls the export
//! `rf_http_fetch_done` with the body. The body's memory comes from the
//! export `rf_web_alloc` of rf-platform: at least one byte, from Rust's
//! allocator.
//!
//! The browser's rules apply, not rf-http's: it follows redirects itself,
//! a page can only read from other origins that allow it (CORS), and a URL
//! without a scheme is relative to the page.

use crate::{Error, Response};
use std::cell::RefCell;
use std::collections::HashMap;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Start `fetch(url)`; `rf_http_fetch_done(id, ...)` follows.
    fn rf_http_fetch(id: u32, url: *const u8, len: usize);
}

/// The URL that was asked for, and who gets the answer.
type Done = (String, Box<dyn FnOnce(Result<Response, Error>)>);

thread_local! {
    /// The requests that wait for their answer, and the last id given.
    static WAITING: RefCell<(HashMap<u32, Done>, u32)> = RefCell::new((HashMap::new(), 0));
}

/// GET `url` (absolute, or relative to the page). `done` gets the answer
/// later, on this thread: a status that is not 2xx is [`Error::Status`],
/// and a request the browser refused or could not make is [`Error::Io`].
pub fn fetch(url: &str, done: impl FnOnce(Result<Response, Error>) + 'static) {
    let id = WAITING.with(|w| {
        let mut w = w.borrow_mut();
        w.1 = w.1.wrapping_add(1);
        let id = w.1;
        w.0.insert(id, (url.to_string(), Box::new(done)));
        id
    });
    unsafe { rf_http_fetch(id, url.as_ptr(), url.len()) }
}

/// The page's answer to `rf_http_fetch`. `status` 0: the request failed and
/// the bytes are the reason as text. Else the bytes are the body.
///
/// # Safety
/// `data` is `len` bytes from `rf_web_alloc(len)`; they are freed here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_http_fetch_done(id: u32, status: u32, data: *mut u8, len: usize) {
    let body = if data.is_null() { Vec::new() } else { unsafe { Vec::from_raw_parts(data, len, len.max(1)) } };
    let Some((url, done)) = WAITING.with(|w| w.borrow_mut().0.remove(&id)) else { return };
    done(match status {
        0 => Err(Error::Io(String::from_utf8_lossy(&body).into_owned())),
        // (the browser does not tell the URL after redirects here)
        200..300 => Ok(Response { status: status as u16, body, url, content_type: None }),
        _ => Err(Error::Status(status as u16)),
    });
}
