//! https on macOS and iOS through Foundation. UNTESTED: it compiles for
//! Apple targets, but has never run.
//!
//! It uses `[NSURLConnection sendSynchronousRequest:returningResponse:error:]`,
//! the smallest correct synchronous call: NSURLSession needs an Objective-C
//! block and a semaphore. The cost: the body arrives in one piece, so
//! `max_bytes` and `cancel` are checked only after the download, and
//! Foundation follows redirects on its own (its own limit, not
//! `max_redirects`). NSURLConnection is deprecated but still works, and it
//! is public API.
//!
//! Objective-C is called through the shared `rf-objc` crate.

use crate::{Error, Request, Response, push_body, remaining};
use rf_objc::{Id, NIL, Pool, class, error_text, msg, nsstring, string_from};
use rf_util::time::Instant;

// NSURLError codes.
const NS_URL_ERROR_TIMED_OUT: isize = -1001;
const NS_URL_ERROR_TOO_MANY_REDIRECTS: isize = -1007;
const NS_URL_ERROR_BAD_URL: isize = -1000;

pub fn name() -> Result<&'static str, String> {
    Ok("NSURLConnection (Foundation)")
}

/// The text of an `NSString`, `None` for nil.
///
/// # Safety
/// `ns` is nil or a live `NSString`.
unsafe fn string(ns: Id) -> Option<String> {
    (!ns.is_null()).then(|| unsafe { string_from(ns) })
}

pub fn get(req: &Request, url: &str, _max_redirects: u32, deadline: Instant) -> Result<Response, Error> {
    // Foundation does not tell where it connects: check before
    req.allow_before(url)?;
    let left = remaining(deadline)?;
    if url.contains('\0') {
        return Err(Error::InvalidUrl(url.into()));
    }
    let _pool = Pool::new();

    // SAFETY: documented Foundation methods with their C argument types;
    // every object lives until the pool above ends.
    unsafe {
        let ns_url = msg![Id: class!("NSURL"), "URLWithString:", nsstring(url).id() => Id];
        if ns_url.is_null() {
            return Err(Error::InvalidUrl(url.into()));
        }
        // cachePolicy 0 = NSURLRequestUseProtocolCachePolicy.
        let request = msg![Id: class!("NSURLRequest"), "requestWithURL:cachePolicy:timeoutInterval:", ns_url => Id, 0 => usize, left.as_secs_f64() => f64];
        let mut response: Id = NIL;
        let mut error: Id = NIL;
        let data = msg![Id: class!("NSURLConnection"), "sendSynchronousRequest:returningResponse:error:",
            request => Id, &raw mut response => *mut Id, &raw mut error => *mut Id];
        if data.is_null() || response.is_null() {
            let code = if error.is_null() { 0 } else { msg![isize: error, "code"] };
            return Err(match code {
                NS_URL_ERROR_TIMED_OUT => Error::Timeout,
                NS_URL_ERROR_TOO_MANY_REDIRECTS => Error::TooManyRedirects,
                NS_URL_ERROR_BAD_URL => Error::InvalidUrl(url.into()),
                _ => Error::Io(Some(error_text(error)).filter(|t| !t.is_empty()).unwrap_or_else(|| "request failed".into())),
            });
        }

        let final_url = string(msg![Id: msg![Id: response, "URL"], "absoluteString"]).unwrap_or_else(|| url.to_string());
        if final_url != url {
            // Foundation followed redirects on its own: the check can only
            // refuse the result now
            req.allow_before(&final_url)?;
        }
        let status = msg![isize: response, "statusCode"];
        let len = msg![usize: data, "length"];
        let bytes = msg![*const u8: data, "bytes"];
        let mut body = Vec::new();
        if len > 0 && !bytes.is_null() {
            push_body(req, &mut body, std::slice::from_raw_parts(bytes, len))?;
        } else if req.cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(Response {
            status: u16::try_from(status).map_err(|_| Error::Protocol(format!("bad status {status}")))?,
            body,
            url: final_url,
            content_type: string(msg![Id: response, "MIMEType"]),
        })
    }
}
