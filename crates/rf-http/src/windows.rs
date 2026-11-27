//! https (and http with `Backend::System`) through WinHTTP. UNTESTED: it
//! was written without a Windows build or run.
//!
//! WinHTTP follows redirects on its own, up to `max_redirects`. It has no
//! limit for the whole request, so the deadline is checked between reads
//! and the receive timeout is set to the time left.

use crate::{Error, Request, Response, parse_url, push_body, remaining};
use std::ffi::c_void;
use rf_util::time::Instant;

type Handle = *mut c_void;
type Bool = i32;

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> Handle;
    fn WinHttpSetTimeouts(h: Handle, resolve: i32, connect: i32, send: i32, receive: i32) -> Bool;
    fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connect: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSetOption(h: Handle, option: u32, buffer: *const c_void, len: u32) -> Bool;
    fn WinHttpSendRequest(
        h: Handle,
        headers: *const u16,
        headers_len: u32,
        optional: *const c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> Bool;
    fn WinHttpReceiveResponse(h: Handle, reserved: *mut c_void) -> Bool;
    fn WinHttpQueryHeaders(
        h: Handle,
        info: u32,
        name: *const u16,
        buffer: *mut c_void,
        len: *mut u32,
        index: *mut u32,
    ) -> Bool;
    fn WinHttpQueryOption(h: Handle, option: u32, buffer: *mut c_void, len: *mut u32) -> Bool;
    fn WinHttpReadData(h: Handle, buffer: *mut c_void, to_read: u32, read: *mut u32) -> Bool;
    fn WinHttpCloseHandle(h: Handle) -> Bool;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
}

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_OPTION_URL: u32 = 34;
const WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS: u32 = 89;
const WINHTTP_QUERY_CONTENT_TYPE: u32 = 1;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

const ERROR_WINHTTP_TIMEOUT: u32 = 12002;
const ERROR_WINHTTP_INVALID_URL: u32 = 12005;
const ERROR_WINHTTP_UNRECOGNIZED_SCHEME: u32 = 12006;
const ERROR_WINHTTP_NAME_NOT_RESOLVED: u32 = 12007;
const ERROR_WINHTTP_REDIRECT_FAILED: u32 = 12156;

/// A WinHTTP handle, closed on drop.
struct Owned(Handle);

impl Owned {
    fn new(h: Handle, what: &str) -> Result<Owned, Error> {
        if h.is_null() { Err(last_error(what)) } else { Ok(Owned(h)) }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHTTP and is closed only here.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn last_error(what: &str) -> Error {
    // SAFETY: no needs.
    match unsafe { GetLastError() } {
        ERROR_WINHTTP_TIMEOUT => Error::Timeout,
        ERROR_WINHTTP_REDIRECT_FAILED => Error::TooManyRedirects,
        ERROR_WINHTTP_INVALID_URL | ERROR_WINHTTP_UNRECOGNIZED_SCHEME => Error::InvalidUrl(what.into()),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => Error::Io(format!("{what}: cannot resolve host")),
        code => Error::Io(format!("{what}: WinHTTP error {code}")),
    }
}

fn check(ok: Bool, what: &str) -> Result<(), Error> {
    if ok != 0 { Ok(()) } else { Err(last_error(what)) }
}

pub fn name() -> Result<&'static str, String> {
    Ok("WinHTTP")
}

/// Reads a wide-string header or option into a String.
fn query_string(f: impl FnOnce(*mut c_void, *mut u32) -> Bool) -> Option<String> {
    let mut buf = [0u16; 2048];
    let mut len = (buf.len() * 2) as u32;
    if f(buf.as_mut_ptr().cast(), &raw mut len) == 0 {
        return None;
    }
    let n = (len as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..n]);
    Some(s.trim_end_matches('\0').to_string())
}

pub fn get(req: &Request, url: &str, max_redirects: u32, deadline: Instant) -> Result<Response, Error> {
    // WinHTTP does not tell where it connects: check before, and follow no
    // redirect when there is a check (it could not see the new URL)
    req.allow_before(url)?;
    let max_redirects = if req.check.is_some() { 0 } else { max_redirects };
    let u = parse_url(url)?;
    let ms = |d: std::time::Duration| d.as_millis().clamp(1, i32::MAX as u128) as i32;

    // SAFETY for all calls below: every string is a live, null-ended wide
    // string; every handle is open (Owned closes it after use).
    let session = Owned::new(
        unsafe {
            WinHttpOpen(
                wide("renderfi").as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        },
        "WinHttpOpen",
    )?;
    let left = remaining(deadline)?;
    check(
        unsafe { WinHttpSetTimeouts(session.0, ms(left), ms(left.min(req.connect_timeout)), ms(left), ms(left)) },
        "WinHttpSetTimeouts",
    )?;
    let connect = Owned::new(unsafe { WinHttpConnect(session.0, wide(u.host).as_ptr(), u.port, 0) }, url)?;
    let flags = if u.scheme == "https" { WINHTTP_FLAG_SECURE } else { 0 };
    let request = Owned::new(
        unsafe {
            WinHttpOpenRequest(
                connect.0,
                wide("GET").as_ptr(),
                wide(&u.path_and_query).as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                flags,
            )
        },
        url,
    )?;
    let h = request.0;
    let max = max_redirects;
    check(
        unsafe { WinHttpSetOption(h, WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS, (&raw const max).cast(), 4) },
        "WinHttpSetOption",
    )?;
    check(unsafe { WinHttpSendRequest(h, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) }, url)?;
    check(unsafe { WinHttpReceiveResponse(h, std::ptr::null_mut()) }, url)?;

    let mut status: u32 = 0;
    let mut len = 4u32;
    check(
        unsafe {
            WinHttpQueryHeaders(
                h,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&raw mut status).cast(),
                &raw mut len,
                std::ptr::null_mut(),
            )
        },
        "status code",
    )?;
    let content_type = query_string(|buf, len| unsafe {
        WinHttpQueryHeaders(h, WINHTTP_QUERY_CONTENT_TYPE, std::ptr::null(), buf, len, std::ptr::null_mut())
    });
    let final_url = query_string(|buf, len| unsafe { WinHttpQueryOption(h, WINHTTP_OPTION_URL, buf, len) });

    let mut body = Vec::new();
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        remaining(deadline)?;
        let mut n = 0u32;
        check(unsafe { WinHttpReadData(h, buf.as_mut_ptr().cast(), buf.len() as u32, &raw mut n) }, url)?;
        if n == 0 {
            break;
        }
        push_body(req, &mut body, &buf[..n as usize])?;
    }
    Ok(Response {
        status: u16::try_from(status).map_err(|_| Error::Protocol(format!("bad status {status}")))?,
        body,
        url: final_url.unwrap_or_else(|| url.to_string()),
        content_type,
    })
}
