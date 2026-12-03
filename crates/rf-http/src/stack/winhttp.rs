//! Windows: WinHTTP, in its synchronous mode on the caller's thread.
//! UNTESTED: type-checked from Linux (scripts/check_windows.sh), never
//! run.
//!
//! - One WinHTTP session for the process, made at the first request and
//!   kept, and one connection handle for each host. WinHTTP keeps the
//!   connections of a session (at most 6 to one host here) and uses them
//!   again. HTTP/2 is turned on (Windows 10 1607 and newer), and HTTP/3
//!   where Windows has it (Windows 11, Server 2022); an older Windows
//!   says no to the option and speaks HTTP/1.1.
//! - Three more sessions of the same kind keep apart what must not share
//!   connections: requests that accept any certificate
//!   ([`Wire::accept_invalid_certs`]), and long exchanges
//!   ([`Wire::long`], with no limit of connections per host, so an event
//!   stream never takes a place from other requests).
//! - Redirects and cookies are turned off here (the callers do both).
//! - WinHTTP decodes gzip and deflate (Windows 8.1 and newer) when the
//!   caller set no `Accept-Encoding`. It has no brotli.
//! - WinHTTP does not tell which address it connects to: with a check, the
//!   host is looked up and every address is checked before each request.
//! - An upload stream of unknown length is read into memory first
//!   (WinHTTP needs the length, or chunks made by hand).

use super::{Head, Io, Stack, Wire, WireBody, check_before, time_left};
use crate::winhttp_sys::*;
use crate::{Error, Headers};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Connections to one host at the same time, as in browsers.
const HOST_CONNECTIONS: u32 = 6;
/// The most hosts whose connection handle is kept.
const KEPT_HOSTS: usize = 256;

/// A WinHTTP error as our error. `what`: the URL or the call.
pub fn error_of(code: u32, what: &str) -> Error {
    match code {
        ERROR_WINHTTP_TIMEOUT => Error::Timeout,
        ERROR_WINHTTP_INVALID_URL | ERROR_WINHTTP_UNRECOGNIZED_SCHEME => Error::InvalidUrl(what.into()),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => Error::Io(format!("{what}: cannot resolve the host")),
        ERROR_WINHTTP_CANNOT_CONNECT => Error::Io(format!("{what}: cannot connect")),
        ERROR_WINHTTP_CONNECTION_ERROR => Error::Io(format!("{what}: the connection broke")),
        ERROR_WINHTTP_SECURE_FAILURE => Error::Tls(format!("{what}: the certificate is not valid")),
        ERROR_WINHTTP_OPERATION_CANCELLED => Error::Cancelled,
        code => Error::Io(format!("{what}: WinHTTP error {code}")),
    }
}

fn last_error(what: &str) -> Error {
    // SAFETY: no needs.
    error_of(unsafe { GetLastError() }, what)
}

fn ok(r: Bool, what: &str) -> Result<(), Error> {
    if r != 0 { Ok(()) } else { Err(last_error(what)) }
}

fn handle(h: Handle, what: &str) -> Result<Owned, Error> {
    Owned::new(h).map_err(|code| error_of(code, what))
}

/// A session that lives as long as the process, with the connection
/// handles of its hosts.
struct Session {
    session: Owned,
    /// (host, port) -> the handle from WinHttpConnect.
    hosts: Mutex<HashMap<(String, u16), Arc<Owned>>>,
}

impl Session {
    fn new(long: bool) -> Result<Session, Error> {
        // SAFETY: the agent is a live wide string; options are u32 values.
        unsafe {
            let session = handle(WinHttpOpen(wide("renderfi").as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, std::ptr::null(), std::ptr::null(), 0), "WinHttpOpen")?;
            // HTTP/2 and HTTP/3; a Windows that knows only one of them (or
            // none) says no, which is fine
            let both: u32 = WINHTTP_PROTOCOL_FLAG_HTTP2 | WINHTTP_PROTOCOL_FLAG_HTTP3;
            if WinHttpSetOption(session.0, WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, (&raw const both).cast(), 4) == 0 {
                let two: u32 = WINHTTP_PROTOCOL_FLAG_HTTP2;
                WinHttpSetOption(session.0, WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, (&raw const two).cast(), 4);
            }
            if !long {
                let n: u32 = HOST_CONNECTIONS;
                WinHttpSetOption(session.0, WINHTTP_OPTION_MAX_CONNS_PER_SERVER, (&raw const n).cast(), 4);
                WinHttpSetOption(session.0, WINHTTP_OPTION_MAX_CONNS_PER_1_0_SERVER, (&raw const n).cast(), 4);
            }
            Ok(Session { session, hosts: Mutex::default() })
        }
    }

    /// The connection handle of a host: kept, so that WinHTTP uses its
    /// connections again.
    fn host(&self, host: &str, port: u16, url: &str) -> Result<Arc<Owned>, Error> {
        let key = (host.to_ascii_lowercase(), port);
        let mut hosts = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = hosts.get(&key) {
            return Ok(h.clone());
        }
        // SAFETY: an open session and a live wide string. The call makes
        // no connection yet.
        let h = Arc::new(handle(unsafe { WinHttpConnect(self.session.0, wide(host).as_ptr(), port, 0) }, url)?);
        // an app that talks to very many hosts: the rest get a handle for
        // one request (a handle in use is never closed under a request)
        if hosts.len() < KEPT_HOSTS {
            hosts.insert(key, h.clone());
        }
        Ok(h)
    }
}

struct WinHttp {
    /// By `insecure` and `long`.
    sessions: [OnceLock<Result<Session, Error>>; 4],
}

pub(crate) fn stack() -> &'static dyn Stack {
    static STACK: WinHttp = WinHttp { sessions: [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()] };
    &STACK
}

/// Every header as "Name: value" lines.
fn header_block(headers: &Headers) -> Vec<u16> {
    let mut text = String::new();
    for (n, v) in headers.iter() {
        text.push_str(&format!("{n}: {v}\r\n"));
    }
    wide(&text)
}

/// The status, its text and the headers of a received response.
///
/// # Safety
/// `h` is an open request handle whose response was received.
pub unsafe fn read_head(h: Handle) -> Result<(u16, String, Headers), Error> {
    let mut status: u32 = 0;
    let mut len = 4u32;
    // SAFETY: a number into a u32.
    ok(unsafe { WinHttpQueryHeaders(h, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), (&raw mut status).cast(), &raw mut len, std::ptr::null_mut()) }, "status code")?;
    // SAFETY: strings into the buffers query_string gives.
    let text = query_string(|b, l| unsafe { WinHttpQueryHeaders(h, WINHTTP_QUERY_STATUS_TEXT, std::ptr::null(), b, l, std::ptr::null_mut()) }).unwrap_or_default();
    let raw = query_string(|b, l| unsafe { WinHttpQueryHeaders(h, WINHTTP_QUERY_RAW_HEADERS_CRLF, std::ptr::null(), b, l, std::ptr::null_mut()) }).unwrap_or_default();
    Ok((u16::try_from(status).map_err(|_| Error::Protocol(format!("bad status {status}")))?, text, Headers::parse_lines(&raw)))
}

impl Stack for WinHttp {
    fn name(&self) -> &str {
        "WinHTTP"
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        if io.cancelled() {
            return Err(Error::Cancelled);
        }
        if req.check_addr {
            check_before(req.url, &mut |ip| io.check_addr(ip))?;
        }
        let u = crate::parse_url(req.url)?;
        let session = self.sessions[req.accept_invalid_certs as usize * 2 + req.long as usize].get_or_init(|| Session::new(req.long)).as_ref().map_err(Clone::clone)?;
        let host = session.host(u.host, u.port, req.url)?;
        let ms = |d: Option<Duration>| d.map_or(i32::MAX, |d| d.as_millis().clamp(1, i32::MAX as u128) as i32);
        let left = time_left(req.deadline)?;
        let flags = if u.scheme == "https" { WINHTTP_FLAG_SECURE } else { 0 };
        // SAFETY for all calls: every string is a live wide string with a
        // zero at the end; every handle is open (`Owned` closes it).
        let request = unsafe {
            let request = handle(WinHttpOpenRequest(host.0, wide(req.method).as_ptr(), wide(&u.path_and_query).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), flags), req.url)?;
            let connect = left.map_or(req.connect_timeout, |l| l.min(req.connect_timeout));
            ok(WinHttpSetTimeouts(request.0, ms(left), ms(Some(connect)), ms(left), ms(left)), "WinHttpSetTimeouts")?;
            let off: u32 = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
            ok(WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const off).cast(), 4), "WinHttpSetOption")?;
            if req.accept_invalid_certs {
                let f: u32 = SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID | SECURITY_FLAG_IGNORE_CERT_CN_INVALID | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE;
                ok(WinHttpSetOption(request.0, WINHTTP_OPTION_SECURITY_FLAGS, (&raw const f).cast(), 4), "WinHttpSetOption")?;
            }
            request
        };
        let h = request.0;
        let mut decoded = false;
        if req.decode {
            let all = WINHTTP_DECOMPRESSION_FLAG_ALL;
            // SAFETY: a u32 option; older Windows says no, which is fine.
            decoded = unsafe { WinHttpSetOption(h, WINHTTP_OPTION_DECOMPRESSION, (&raw const all).cast(), 4) } != 0;
        }
        // a stream of unknown length is read first
        let mut whole = Vec::new();
        let (body, stream_len): (&[u8], Option<u64>) = match req.body {
            WireBody::None => (&[], None),
            WireBody::Bytes(b) => (b, None),
            WireBody::Stream(Some(n)) => (&[], Some(n)),
            WireBody::Stream(None) => {
                let mut buf = vec![0u8; 64 << 10];
                loop {
                    let n = io.read_body(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    whole.extend_from_slice(&buf[..n]);
                }
                (&whole[..], None)
            }
        };
        let total = stream_len.unwrap_or(body.len() as u64);
        let total32 = u32::try_from(total).map_err(|_| Error::InvalidRequest("WinHTTP sends at most 4 GiB".into()))?;
        let headers = header_block(req.headers);
        // SAFETY: the header block and the body live through the call.
        unsafe {
            ok(WinHttpSendRequest(h, headers.as_ptr(), u32::MAX, if body.is_empty() { std::ptr::null() } else { body.as_ptr().cast() }, body.len() as u32, total32, 0), req.url)?;
        }
        if !body.is_empty() {
            io.sent(body.len() as u64);
        }
        if stream_len.is_some() {
            let mut buf = vec![0u8; 64 << 10];
            let mut sent = 0u64;
            loop {
                if io.cancelled() {
                    return Err(Error::Cancelled);
                }
                time_left(req.deadline)?;
                let n = io.read_body(&mut buf)?;
                if n == 0 {
                    break;
                }
                let mut written = 0u32;
                // SAFETY: n bytes of buf are filled.
                ok(unsafe { WinHttpWriteData(h, buf.as_ptr().cast(), n as u32, &raw mut written) }, req.url)?;
                sent += n as u64;
                io.sent(sent);
            }
        }
        // SAFETY: an open request that was sent.
        ok(unsafe { WinHttpReceiveResponse(h, std::ptr::null_mut()) }, req.url)?;
        // SAFETY: the response of this open request was received.
        let (status, status_text, headers) = unsafe { read_head(h)? };
        let mut used: u32 = 0;
        let mut len = 4u32;
        // SAFETY: a u32 option; an older Windows says no and leaves the 0.
        let known = unsafe { WinHttpQueryOption(h, WINHTTP_OPTION_HTTP_PROTOCOL_USED, (&raw mut used).cast(), &raw mut len) } != 0;
        let version = match used {
            _ if !known => 0,
            u if u & WINHTTP_PROTOCOL_FLAG_HTTP3 != 0 => 30,
            u if u & WINHTTP_PROTOCOL_FLAG_HTTP2 != 0 => 20,
            _ => 11,
        };
        io.head(Head { status, status_text, headers, decoded, version })?;
        let mut buf = vec![0u8; 64 << 10];
        loop {
            if io.cancelled() {
                return Err(Error::Cancelled);
            }
            time_left(req.deadline)?;
            let mut n = 0u32;
            // SAFETY: buf is writable for its length.
            ok(unsafe { WinHttpReadData(h, buf.as_mut_ptr().cast(), buf.len() as u32, &raw mut n) }, req.url)?;
            if n == 0 {
                // read to its end: the connection goes back to the pool
                return Ok(());
            }
            io.data(&buf[..n as usize])?;
        }
    }
}
