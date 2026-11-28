//! https (and http with `Backend::System`) through WinHTTP. UNTESTED: it
//! was written without a Windows build or run.
//!
//! WinHTTP follows redirects on its own, up to `max_redirects`. It has no
//! limit for the whole request, so the deadline is checked between reads
//! and the receive timeout is set to the time left.

use crate::winhttp_sys::*;
use crate::{Error, Request, Response, parse_url, push_body, remaining};
use rf_util::time::Instant;

fn last_error(what: &str) -> Error {
    // SAFETY: no needs.
    error_of(unsafe { GetLastError() }, what)
}

fn error_of(code: u32, what: &str) -> Error {
    match code {
        ERROR_WINHTTP_TIMEOUT => Error::Timeout,
        ERROR_WINHTTP_REDIRECT_FAILED => Error::TooManyRedirects,
        ERROR_WINHTTP_INVALID_URL | ERROR_WINHTTP_UNRECOGNIZED_SCHEME => Error::InvalidUrl(what.into()),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => Error::Io(format!("{what}: cannot resolve host")),
        code => Error::Io(format!("{what}: WinHTTP error {code}")),
    }
}

fn open(h: Handle, what: &str) -> Result<Owned, Error> {
    Owned::new(h).map_err(|code| error_of(code, what))
}

fn check(ok: Bool, what: &str) -> Result<(), Error> {
    if ok != 0 { Ok(()) } else { Err(last_error(what)) }
}

pub fn name() -> Result<&'static str, String> {
    Ok("WinHTTP")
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
    let session = open(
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
    let connect = open(unsafe { WinHttpConnect(session.0, wide(u.host).as_ptr(), u.port, 0) }, url)?;
    let flags = if u.scheme == "https" { WINHTTP_FLAG_SECURE } else { 0 };
    let request = open(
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
