//! Windows: WinHTTP. UNTESTED: type-checked from Linux
//! (scripts/check_windows.sh), never run.
//!
//! - HTTP goes through rf-http's shared stack (`rf_http::stack`): one
//!   WinHTTP session for the process, with kept connections and HTTP/2.
//! - WebSockets use WinHTTP's own API (Windows 8 and newer), each in a
//!   session of its own. It answers pings itself and cannot send one:
//!   `ping` is [`Error::Unsupported`]. WinHTTP does not tell which address
//!   it connects to: with a check, the host is looked up and every
//!   address is checked before.

use super::{Io, Transport, Wire, WsConn, WsFrame, WsWire, check_before, time_left, ws_http_url};
use crate::{Error, Headers};
use rf_http::stack::winhttp::read_head;
use rf_http::winhttp_sys::*;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::Duration;

pub(crate) struct WinHttp;

impl WinHttp {
    pub(crate) fn new() -> WinHttp {
        WinHttp
    }
}

fn error_of(code: u32, what: &str) -> Error {
    rf_http::stack::winhttp::error_of(code, what).into()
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

/// A session, a connection and a request for `url`.
struct Opened {
    _session: Owned,
    _connect: Owned,
    request: Owned,
}

fn open(method: &str, url: &str, deadline: Option<rf_util::time::Instant>, connect: Duration, insecure: bool) -> Result<Opened, Error> {
    let u = rf_http::parse_url(url)?;
    let ms = |d: Option<Duration>| d.map_or(i32::MAX, |d| d.as_millis().clamp(1, i32::MAX as u128) as i32);
    let left = time_left(deadline)?;
    // SAFETY for all calls: every string is a live wide string with a zero
    // at the end; every handle is open (Owned closes it).
    unsafe {
        let session = handle(WinHttpOpen(wide("renderfi").as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, std::ptr::null(), std::ptr::null(), 0), "WinHttpOpen")?;
        let c = left.map_or(connect, |l| l.min(connect));
        ok(WinHttpSetTimeouts(session.0, ms(left), ms(Some(c)), ms(left), ms(left)), "WinHttpSetTimeouts")?;
        let conn = handle(WinHttpConnect(session.0, wide(u.host).as_ptr(), u.port, 0), url)?;
        let flags = if u.scheme == "https" { WINHTTP_FLAG_SECURE } else { 0 };
        let request = handle(WinHttpOpenRequest(conn.0, wide(method).as_ptr(), wide(&u.path_and_query).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), flags), url)?;
        let off: u32 = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        ok(WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const off).cast(), 4), "WinHttpSetOption")?;
        if insecure {
            let f: u32 = SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID | SECURITY_FLAG_IGNORE_CERT_CN_INVALID | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE;
            ok(WinHttpSetOption(request.0, WINHTTP_OPTION_SECURITY_FLAGS, (&raw const f).cast(), 4), "WinHttpSetOption")?;
        }
        Ok(Opened { _session: session, _connect: conn, request })
    }
}

/// Every header as "Name: value" lines.
fn header_block(headers: &Headers, extra: &[String]) -> Vec<u16> {
    let mut text = String::new();
    for (n, v) in headers.iter() {
        text.push_str(&format!("{n}: {v}\r\n"));
    }
    for line in extra {
        text.push_str(line);
        text.push_str("\r\n");
    }
    wide(&text)
}

impl Transport for WinHttp {
    fn name(&self) -> String {
        "WinHTTP".into()
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        super::exchange(rf_http::stack::system().map_err(Error::Unsupported)?, req, io)
    }

    fn websocket(&self, req: &WsWire) -> Result<Box<dyn WsConn>, Error> {
        let http = ws_http_url(req.url)?;
        if let Some(check) = req.check_addr {
            check_before(&http, &mut |ip| check(ip))?;
        }
        let o = open("GET", &http, req.deadline, req.connect_timeout, req.accept_invalid_certs)?;
        let h = o.request.0;
        let extra: Vec<String> = if req.protocols.is_empty() { Vec::new() } else { vec![format!("Sec-WebSocket-Protocol: {}", req.protocols.join(", "))] };
        let headers = header_block(req.headers, &extra);
        // SAFETY: an open request; the header block lives through the call.
        unsafe {
            ok(WinHttpSetOption(h, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, std::ptr::null(), 0), "WinHttpSetOption")?;
            ok(WinHttpSendRequest(h, headers.as_ptr(), u32::MAX, std::ptr::null(), 0, 0, 0), req.url)?;
            ok(WinHttpReceiveResponse(h, std::ptr::null_mut()), req.url)?;
        }
        // SAFETY: the response of this open request was received.
        let (status, _, headers) = unsafe { read_head(h)? };
        if status != 101 {
            return Err(Error::Protocol(format!("the server refused the WebSocket (status {status})")));
        }
        // SAFETY: the request was upgraded.
        let ws = unsafe { WinHttpWebSocketCompleteUpgrade(h, 0) };
        if ws.is_null() {
            return Err(last_error("WinHttpWebSocketCompleteUpgrade"));
        }
        // after the upgrade no receive time limit: a socket may be quiet
        // SAFETY: an open session handle.
        unsafe { WinHttpSetTimeouts(o._session.0, 0, 0, 0, 0) };
        Ok(Box::new(WinWs { ws: AtomicPtr::new(ws), _opened: o, protocol: headers.get("sec-websocket-protocol").unwrap_or("").to_string(), send: Mutex::new(()) }))
    }
}

/// A WinHTTP WebSocket. One receive and one send may run at the same time
/// (WinHTTP allows that); sends wait for each other.
struct WinWs {
    ws: AtomicPtr<c_void>,
    _opened: Opened,
    protocol: String,
    send: Mutex<()>,
}

// SAFETY: WinHTTP handles may be used from any thread.
unsafe impl Send for WinWs {}
unsafe impl Sync for WinWs {}

impl WsConn for WinWs {
    fn protocol(&self) -> String {
        self.protocol.clone()
    }

    fn send(&self, frame: WsFrame) -> Result<(), Error> {
        let ws = self.ws.load(Ordering::Acquire);
        if ws.is_null() {
            return Err(Error::Closed);
        }
        let _one = self.send.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: an open WebSocket handle; the data lives through the call.
        let rc = unsafe {
            match &frame {
                WsFrame::Text(t) => WinHttpWebSocketSend(ws, WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, t.as_ptr().cast(), t.len() as u32),
                WsFrame::Binary(b) => WinHttpWebSocketSend(ws, WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE, b.as_ptr().cast(), b.len() as u32),
                WsFrame::Close(code, reason) => WinHttpWebSocketShutdown(ws, *code, reason.as_ptr().cast(), reason.len() as u32),
                WsFrame::Pong(_) => 0, // WinHTTP answers pings itself
                WsFrame::Ping(_) => return Err(Error::Unsupported("WinHTTP cannot send a ping".into())),
            }
        };
        if rc == 0 { Ok(()) } else { Err(error_of(rc, "WinHttpWebSocketSend")) }
    }

    fn recv(&self) -> Result<WsFrame, Error> {
        let mut message = Vec::new();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let ws = self.ws.load(Ordering::Acquire);
            if ws.is_null() {
                return Err(Error::Closed);
            }
            let (mut n, mut kind) = (0u32, 0u32);
            // SAFETY: an open handle; buf is writable for its length.
            let rc = unsafe { WinHttpWebSocketReceive(ws, buf.as_mut_ptr().cast(), buf.len() as u32, &raw mut n, &raw mut kind) };
            if rc != 0 {
                return Err(if self.ws.load(Ordering::Acquire).is_null() { Error::Closed } else { error_of(rc, "WinHttpWebSocketReceive") });
            }
            message.extend_from_slice(&buf[..n as usize]);
            match kind {
                WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE | WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE => {
                    if message.len() > 64 << 20 {
                        return Err(Error::TooLarge);
                    }
                }
                WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE => return String::from_utf8(message).map(WsFrame::Text).map_err(|_| Error::Protocol("a text message is not UTF-8".into())),
                WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE => return Ok(WsFrame::Binary(message)),
                WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE => {
                    let (mut code, mut got) = (0u16, 0u32);
                    let mut reason = [0u8; 123];
                    // SAFETY: an open handle that received a close.
                    unsafe { WinHttpWebSocketQueryCloseStatus(ws, &raw mut code, reason.as_mut_ptr().cast(), reason.len() as u32, &raw mut got) };
                    return Ok(WsFrame::Close(if code == 0 { 1005 } else { code }, String::from_utf8_lossy(&reason[..got as usize]).into_owned()));
                }
                _ => return Err(Error::Protocol(format!("unknown WebSocket buffer type {kind}"))),
            }
        }
    }

    fn shutdown(&self) {
        let ws = self.ws.swap(std::ptr::null_mut(), Ordering::AcqRel);
        if !ws.is_null() {
            // closing the handle ends a receive that waits
            // SAFETY: taken out above, so closed once.
            unsafe { WinHttpCloseHandle(ws) };
        }
    }
}

impl Drop for WinWs {
    fn drop(&mut self) {
        self.shutdown();
    }
}
