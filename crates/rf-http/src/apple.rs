//! https on macOS and iOS through Foundation. UNTESTED: it compiles for
//! Apple targets, but has never run.
//!
//! It uses `[NSURLConnection sendSynchronousRequest:returningResponse:error:]`,
//! the smallest correct synchronous call: NSURLSession needs an Objective-C
//! block and a semaphore. The cost: the body arrives in one piece, so
//! `max_bytes` and `cancel` are checked only after the download, and
//! Foundation follows redirects on its own (its own limit, not
//! `max_redirects`). NSURLConnection is deprecated but still works.

use crate::{Error, Request, Response, push_body, remaining};
use std::ffi::{CStr, c_char, c_void};
use std::time::Instant;

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

// NSURLError codes.
const NS_URL_ERROR_TIMED_OUT: isize = -1001;
const NS_URL_ERROR_TOO_MANY_REDIRECTS: isize = -1007;
const NS_URL_ERROR_BAD_URL: isize = -1000;

/// Casts objc_msgSend to the signature of one call. `$t` is the fn type.
/// Use inside `unsafe`: objc_msgSend must be called through the exact type
/// of the method, and the callers pass matching types.
macro_rules! msg {
    ($t:ty) => {
        std::mem::transmute::<unsafe extern "C" fn(), $t>(objc_msgSend)
    };
}

fn class(name: &CStr) -> Id {
    // SAFETY: `name` is a valid C string.
    unsafe { objc_getClass(name.as_ptr()) }
}

fn sel(name: &CStr) -> Sel {
    // SAFETY: `name` is a valid C string.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// `[obj name]` returning an object.
fn get_obj(obj: Id, name: &CStr) -> Id {
    if obj.is_null() {
        return obj;
    }
    unsafe { msg!(unsafe extern "C" fn(Id, Sel) -> Id)(obj, sel(name)) }
}

/// Copies an NSString into a Rust String.
fn string(ns: Id) -> Option<String> {
    if ns.is_null() {
        return None;
    }
    let p = unsafe { msg!(unsafe extern "C" fn(Id, Sel) -> *const c_char)(ns, sel(c"UTF8String")) };
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

pub fn name() -> Result<&'static str, String> {
    Ok("NSURLConnection (Foundation)")
}

/// Pops the autorelease pool on drop.
struct Pool(*mut c_void);

impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

pub fn get(req: &Request, url: &str, _max_redirects: u32, deadline: Instant) -> Result<Response, Error> {
    let left = remaining(deadline)?;
    let c_url = std::ffi::CString::new(url).map_err(|_| Error::InvalidUrl(url.into()))?;
    let _pool = Pool(unsafe { objc_autoreleasePoolPush() });

    let ns_url_str = unsafe {
        msg!(unsafe extern "C" fn(Id, Sel, *const c_char) -> Id)(
            class(c"NSString"),
            sel(c"stringWithUTF8String:"),
            c_url.as_ptr(),
        )
    };
    let ns_url =
        unsafe { msg!(unsafe extern "C" fn(Id, Sel, Id) -> Id)(class(c"NSURL"), sel(c"URLWithString:"), ns_url_str) };
    if ns_url.is_null() {
        return Err(Error::InvalidUrl(url.into()));
    }
    // cachePolicy 0 = NSURLRequestUseProtocolCachePolicy.
    let request = unsafe {
        msg!(unsafe extern "C" fn(Id, Sel, Id, usize, f64) -> Id)(
            class(c"NSURLRequest"),
            sel(c"requestWithURL:cachePolicy:timeoutInterval:"),
            ns_url,
            0,
            left.as_secs_f64(),
        )
    };
    let mut response: Id = std::ptr::null_mut();
    let mut error: Id = std::ptr::null_mut();
    let data = unsafe {
        msg!(unsafe extern "C" fn(Id, Sel, Id, *mut Id, *mut Id) -> Id)(
            class(c"NSURLConnection"),
            sel(c"sendSynchronousRequest:returningResponse:error:"),
            request,
            &raw mut response,
            &raw mut error,
        )
    };
    if data.is_null() || response.is_null() {
        let code = if error.is_null() {
            0
        } else {
            unsafe { msg!(unsafe extern "C" fn(Id, Sel) -> isize)(error, sel(c"code")) }
        };
        return Err(match code {
            NS_URL_ERROR_TIMED_OUT => Error::Timeout,
            NS_URL_ERROR_TOO_MANY_REDIRECTS => Error::TooManyRedirects,
            NS_URL_ERROR_BAD_URL => Error::InvalidUrl(url.into()),
            _ => Error::Io(string(get_obj(error, c"localizedDescription")).unwrap_or_else(|| "request failed".into())),
        });
    }

    let status = unsafe { msg!(unsafe extern "C" fn(Id, Sel) -> isize)(response, sel(c"statusCode")) };
    let len = unsafe { msg!(unsafe extern "C" fn(Id, Sel) -> usize)(data, sel(c"length")) };
    let bytes = unsafe { msg!(unsafe extern "C" fn(Id, Sel) -> *const u8)(data, sel(c"bytes")) };
    let mut body = Vec::new();
    if len > 0 && !bytes.is_null() {
        push_body(req, &mut body, unsafe { std::slice::from_raw_parts(bytes, len) })?;
    } else if req.cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(Response {
        status: u16::try_from(status).map_err(|_| Error::Protocol(format!("bad status {status}")))?,
        body,
        url: string(get_obj(get_obj(response, c"URL"), c"absoluteString")).unwrap_or_else(|| url.to_string()),
        content_type: string(get_obj(response, c"MIMEType")),
    })
}
