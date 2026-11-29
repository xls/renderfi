//! Linux and other Unix systems: libcurl, opened at run time (or linked
//! statically with the `curl-static` feature). The table is rf-http's, so
//! the process opens libcurl once.
//!
//! - HTTP: one easy handle per exchange; libcurl decodes gzip and deflate
//!   when the app set no `Accept-Encoding`; TLS is checked unless the
//!   request says otherwise.
//! - WebSockets: libcurl's connect-only mode gives the connection (TLS
//!   included), and our own framing (`ws_frame.rs`) speaks WebSocket over
//!   it with `curl_easy_send` and `curl_easy_recv`. That works with every
//!   libcurl since 7.18, also those built without WebSocket support.

use super::{Head, Io, Transport, Wire, WireBody, WsConn, WsWire, time_left, ws_http_url};
use crate::ws_frame::{ByteIo, Framed};
use crate::{Error, Headers};
use rf_http::curl_sys::{self as sys, *};
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_short, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(crate) struct Curl {
    lib: &'static sys::Curl,
    name: String,
}

impl Curl {
    pub(crate) fn open() -> Result<Curl, String> {
        let lib = sys::lib().map_err(|e| format!("{e}. Install libcurl (the package is usually called libcurl4 or curl)"))?;
        Ok(Curl { lib, name: sys::name()?.to_string() })
    }
}

/// An easy handle, cleaned up on drop.
struct Easy {
    lib: &'static sys::Curl,
    h: *mut c_void,
}

// SAFETY: an easy handle may move between threads; it is used by one
// thread at a time (a mutex guards it where threads share it).
unsafe impl Send for Easy {}

impl Easy {
    fn new(lib: &'static sys::Curl) -> Result<Easy, Error> {
        // SAFETY: no needs.
        let h = unsafe { (lib.curl_easy_init)() };
        if h.is_null() { Err(Error::Io("curl_easy_init failed".into())) } else { Ok(Easy { lib, h }) }
    }
}

impl Drop for Easy {
    fn drop(&mut self) {
        // SAFETY: the handle came from curl_easy_init and is freed only here.
        unsafe { (self.lib.curl_easy_cleanup)(self.h) }
    }
}

/// A header list, freed on drop.
struct List {
    lib: &'static sys::Curl,
    p: *mut c_void,
}

impl List {
    fn push(&mut self, line: &str) -> Result<(), Error> {
        let c = CString::new(line).map_err(|_| Error::InvalidRequest("a header holds a zero byte".into()))?;
        // SAFETY: curl copies the string.
        let p = unsafe { (self.lib.curl_slist_append)(self.p, c.as_ptr()) };
        if p.is_null() {
            return Err(Error::Io("curl_slist_append failed".into()));
        }
        self.p = p;
        Ok(())
    }
}

impl Drop for List {
    fn drop(&mut self) {
        if !self.p.is_null() {
            // SAFETY: the list came from curl_slist_append.
            unsafe { (self.lib.curl_slist_free_all)(self.p) }
        }
    }
}

/// What the callbacks see during one perform.
struct Sink<'a> {
    io: &'a mut dyn Io,
    easy: *mut c_void,
    lib: &'static sys::Curl,
    /// The head being read, line by line.
    lines: Vec<String>,
    /// The head was given to `io`.
    head_sent: bool,
    decoded: bool,
    sent: u64,
    error: Option<Error>,
    check_addr: bool,
}

impl Sink<'_> {
    /// Stop the transfer with `e` (the first error counts).
    fn fail(&mut self, e: Error) {
        self.error.get_or_insert(e);
    }

    /// A head is complete: give it to `io` unless it is an interim one
    /// (1xx) or a proxy's answer to CONNECT (then curl has no response
    /// code yet).
    fn head_done(&mut self) {
        let lines = std::mem::take(&mut self.lines);
        let Some(status_line) = lines.first() else { return };
        let mut parts = status_line.splitn(3, ' ');
        let _version = parts.next();
        let status: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let text = parts.next().unwrap_or("").trim().to_string();
        if status < 200 {
            return;
        }
        let mut code: c_long = 0;
        // SAFETY: RESPONSE_CODE takes a long pointer.
        unsafe { (self.lib.curl_easy_getinfo)(self.easy, CURLINFO_RESPONSE_CODE, &raw mut code) };
        if code == 0 {
            return;
        }
        let headers = Headers::parse_lines(&lines[1..].join("\n"));
        self.head_sent = true;
        if let Err(e) = self.io.head(Head { status, status_text: text, headers, decoded: self.decoded }) {
            self.fail(e);
        }
    }
}

/// SAFETY for every callback: `user` is the `Sink` given with the
/// matching DATA option, alive during perform; `data` holds `size * n`
/// bytes.
extern "C" fn on_header(data: *const c_char, size: usize, n: usize, user: *mut c_void) -> usize {
    let sink = unsafe { &mut *user.cast::<Sink>() };
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size * n) };
    let line = String::from_utf8_lossy(bytes).trim_end_matches(['\r', '\n']).to_string();
    if line.is_empty() {
        sink.head_done();
    } else if line.starts_with("HTTP/") {
        sink.lines = vec![line];
    } else if !sink.lines.is_empty() {
        sink.lines.push(line);
    }
    if sink.error.is_some() { 0 } else { size * n }
}

extern "C" fn on_write(data: *const c_char, size: usize, n: usize, user: *mut c_void) -> usize {
    let sink = unsafe { &mut *user.cast::<Sink>() };
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size * n) };
    if !sink.head_sent {
        sink.fail(Error::Protocol("body bytes before the head".into()));
        return 0;
    }
    match sink.io.data(bytes) {
        Ok(()) => size * n,
        Err(e) => {
            sink.fail(e);
            0 // not `size * n`: curl stops with CURLE_WRITE_ERROR
        }
    }
}

extern "C" fn on_read(buf: *mut c_char, size: usize, n: usize, user: *mut c_void) -> usize {
    let sink = unsafe { &mut *user.cast::<Sink>() };
    let out = unsafe { std::slice::from_raw_parts_mut(buf.cast::<u8>(), size * n) };
    match sink.io.read_body(out) {
        Ok(got) => got,
        Err(e) => {
            sink.fail(e);
            CURL_READFUNC_ABORT
        }
    }
}

extern "C" fn on_progress(user: *mut c_void, _dltotal: i64, _dlnow: i64, _ultotal: i64, ulnow: i64) -> c_int {
    let sink = unsafe { &mut *user.cast::<Sink>() };
    if ulnow as u64 > sink.sent {
        sink.sent = ulnow as u64;
        sink.io.sent(sink.sent);
    }
    if sink.io.cancelled() {
        sink.fail(Error::Cancelled);
        return 1;
    }
    0
}

/// A connection is made, nothing is sent yet: the address goes to the
/// check.
extern "C" fn on_prereq(user: *mut c_void, primary_ip: *const c_char, _: *const c_char, _: c_int, _: c_int) -> c_int {
    let sink = unsafe { &mut *user.cast::<Sink>() };
    if !sink.check_addr {
        return 0;
    }
    let text = unsafe { CStr::from_ptr(primary_ip) }.to_string_lossy();
    let r = match text.split('%').next().unwrap_or("").parse() {
        Ok(ip) => sink.io.check_addr(ip),
        Err(_) => Err(Error::Blocked(format!("cannot read the address '{text}'"))),
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            sink.fail(e);
            1
        }
    }
}

/// A curl error as our error.
fn error_of(lib: &sys::Curl, rc: c_int, errbuf: &[c_char], url: &str) -> Error {
    // SAFETY: curl writes a C string into the error buffer.
    let detail = unsafe { CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy().into_owned();
    let msg = if detail.is_empty() { sys::strerror(lib, rc) } else { detail };
    match rc {
        CURLE_OPERATION_TIMEDOUT => Error::Timeout,
        CURLE_ABORTED_BY_CALLBACK => Error::Cancelled,
        CURLE_URL_MALFORMAT => Error::InvalidUrl(url.into()),
        CURLE_UNSUPPORTED_PROTOCOL => Error::Unsupported(msg),
        CURLE_SSL_CONNECT_ERROR | CURLE_PEER_FAILED_VERIFICATION | 51 | 53 | 54 | 58 | 59 | 64 | 66 | 77 | 80 | 82 | 83 | 90 | 91 => Error::Tls(msg),
        CURLE_GOT_NOTHING => Error::Protocol(msg),
        _ => Error::Io(msg),
    }
}

/// The options every handle gets: URL, time limits, TLS, protocols.
///
/// # Safety
/// `easy` is a live handle; `url` and `errbuf` live until it is done.
unsafe fn common(lib: &sys::Curl, easy: *mut c_void, url: &CStr, errbuf: *mut c_char, deadline: Option<rf_util::time::Instant>, connect: Duration, insecure: bool) -> Result<(), Error> {
    let ms = |d: Duration| d.as_millis().clamp(1, c_long::MAX as u128) as c_long;
    let left = time_left(deadline)?;
    let rcs = unsafe {
        [
            (lib.curl_easy_setopt)(easy, CURLOPT_URL, url.as_ptr()),
            (lib.curl_easy_setopt)(easy, CURLOPT_ERRORBUFFER, errbuf),
            (lib.curl_easy_setopt)(easy, CURLOPT_NOSIGNAL, 1 as c_long),
            (lib.curl_easy_setopt)(easy, CURLOPT_FOLLOWLOCATION, 0 as c_long),
            (lib.curl_easy_setopt)(easy, CURLOPT_TIMEOUT_MS, left.map_or(0, ms)),
            (lib.curl_easy_setopt)(easy, CURLOPT_CONNECTTIMEOUT_MS, ms(left.map_or(connect, |l| l.min(connect)))),
            (lib.curl_easy_setopt)(easy, CURLOPT_SSL_VERIFYPEER, (!insecure) as c_long),
            (lib.curl_easy_setopt)(easy, CURLOPT_SSL_VERIFYHOST, if insecure { 0 } else { 2 } as c_long),
        ]
    };
    if let Some(&bad) = rcs.iter().find(|&&rc| rc != CURLE_OK) {
        return Err(Error::Io(format!("curl_easy_setopt: {}", sys::strerror(lib, bad))));
    }
    // only http and https; libcurl before 7.85 does not know these options,
    // and its defaults are safe too
    unsafe {
        (lib.curl_easy_setopt)(easy, CURLOPT_PROTOCOLS_STR, c"http,https".as_ptr());
        (lib.curl_easy_setopt)(easy, CURLOPT_REDIR_PROTOCOLS_STR, c"http,https".as_ptr());
    }
    Ok(())
}

impl Transport for Curl {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        let lib = self.lib;
        let easy = Easy::new(lib)?;
        let h = easy.h;
        let url = CString::new(req.url).map_err(|_| Error::InvalidUrl(req.url.into()))?;
        let mut errbuf = [0 as c_char; CURL_ERROR_SIZE];
        // SAFETY: url and errbuf outlive `easy` (dropped at the end).
        unsafe { common(lib, h, &url, errbuf.as_mut_ptr(), req.deadline, req.connect_timeout, req.accept_invalid_certs)? };

        let mut list = List { lib, p: std::ptr::null_mut() };
        for (n, v) in req.headers.iter() {
            // "Name;" sends a header with an empty value
            list.push(&if v.is_empty() { format!("{n};") } else { format!("{n}: {v}") })?;
        }
        // no "Expect: 100-continue" pause, and no type curl makes up
        list.push("Expect:")?;
        if !req.headers.contains("content-type") {
            list.push("Content-Type:")?;
        }
        let method = CString::new(req.method).map_err(|_| Error::InvalidRequest("bad method".into()))?;
        let mut sink = Sink { io, easy: h, lib, lines: Vec::new(), head_sent: false, decoded: req.decode, sent: 0, error: None, check_addr: req.check_addr };
        let sink_ptr = (&raw mut sink).cast::<c_void>();

        // SAFETY: each option gets the type curl.h names; every pointer
        // (list, method, body, sink) lives until perform returns.
        let rc = unsafe {
            let set = |opt: c_int, v: c_long| (lib.curl_easy_setopt)(h, opt, v);
            let mut rcs = vec![
                (lib.curl_easy_setopt)(h, CURLOPT_HTTPHEADER, list.p),
                (lib.curl_easy_setopt)(h, CURLOPT_HEADERFUNCTION, on_header as WriteFn),
                (lib.curl_easy_setopt)(h, CURLOPT_HEADERDATA, sink_ptr),
                (lib.curl_easy_setopt)(h, CURLOPT_WRITEFUNCTION, on_write as WriteFn),
                (lib.curl_easy_setopt)(h, CURLOPT_WRITEDATA, sink_ptr),
                (lib.curl_easy_setopt)(h, CURLOPT_XFERINFOFUNCTION, on_progress as XferInfoFn),
                (lib.curl_easy_setopt)(h, CURLOPT_XFERINFODATA, sink_ptr),
                set(CURLOPT_NOPROGRESS, 0),
            ];
            if req.decode {
                // "": every encoding this libcurl can decode
                rcs.push((lib.curl_easy_setopt)(h, CURLOPT_ACCEPT_ENCODING, c"".as_ptr()));
            } else {
                rcs.push(set(CURLOPT_HTTP_CONTENT_DECODING, 0));
            }
            match (req.method, &req.body) {
                ("GET", WireBody::None) => rcs.push(set(CURLOPT_HTTPGET, 1)),
                ("HEAD", WireBody::None) => rcs.push(set(CURLOPT_NOBODY, 1)),
                (_, WireBody::None) => rcs.push((lib.curl_easy_setopt)(h, CURLOPT_CUSTOMREQUEST, method.as_ptr())),
                (m, WireBody::Bytes(b)) => {
                    rcs.push(set(CURLOPT_POST, 1));
                    rcs.push((lib.curl_easy_setopt)(h, CURLOPT_POSTFIELDSIZE_LARGE, b.len() as i64));
                    rcs.push((lib.curl_easy_setopt)(h, CURLOPT_POSTFIELDS, b.as_ptr()));
                    if m != "POST" {
                        rcs.push((lib.curl_easy_setopt)(h, CURLOPT_CUSTOMREQUEST, method.as_ptr()));
                    }
                }
                (m, WireBody::Stream(len)) => {
                    rcs.push(set(CURLOPT_UPLOAD, 1));
                    rcs.push((lib.curl_easy_setopt)(h, CURLOPT_READFUNCTION, on_read as ReadFn));
                    rcs.push((lib.curl_easy_setopt)(h, CURLOPT_READDATA, sink_ptr));
                    // -1: not known, sent chunked
                    rcs.push((lib.curl_easy_setopt)(h, CURLOPT_INFILESIZE_LARGE, len.map_or(-1, |n| n as i64)));
                    if m != "PUT" {
                        rcs.push((lib.curl_easy_setopt)(h, CURLOPT_CUSTOMREQUEST, method.as_ptr()));
                    }
                }
            }
            if let Some(&bad) = rcs.iter().find(|&&rc| rc != CURLE_OK) {
                return Err(Error::Io(format!("curl_easy_setopt: {}", sys::strerror(lib, bad))));
            }
            if req.check_addr {
                let rc = [(lib.curl_easy_setopt)(h, CURLOPT_PREREQFUNCTION, on_prereq as PrereqFn), (lib.curl_easy_setopt)(h, CURLOPT_PREREQDATA, sink_ptr)];
                if rc != [CURLE_OK; 2] {
                    return Err(Error::Unsupported("this libcurl is too old to check addresses (7.80 or newer is needed)".into()));
                }
            }
            (lib.curl_easy_perform)(h)
        };
        if let Some(e) = sink.error.take() {
            return Err(e);
        }
        if rc != CURLE_OK {
            return Err(error_of(lib, rc, &errbuf, req.url));
        }
        if !sink.head_sent {
            // a response without a body: the head was never given
            let lines = std::mem::take(&mut sink.lines);
            if !lines.is_empty() {
                sink.lines = lines;
                sink.head_done();
            }
            if let Some(e) = sink.error.take() {
                return Err(e);
            }
            if !sink.head_sent {
                return Err(Error::Protocol("the server sent no response".into()));
            }
        }
        drop(list);
        Ok(())
    }

    fn websocket(&self, req: &WsWire) -> Result<Box<dyn WsConn>, Error> {
        let lib = self.lib;
        let http = ws_http_url(req.url)?;
        let easy = Easy::new(lib)?;
        let url = CString::new(http.as_str()).map_err(|_| Error::InvalidUrl(req.url.into()))?;
        let mut errbuf = Box::new([0 as c_char; CURL_ERROR_SIZE]);
        // SAFETY: url lives through perform; the error buffer is boxed and
        // moves with the handle into the connection.
        let rc = unsafe {
            common(lib, easy.h, &url, errbuf.as_mut_ptr(), req.deadline, req.connect_timeout, req.accept_invalid_certs)?;
            // connect-only has no transfer: no time limit for the life of it
            (lib.curl_easy_setopt)(easy.h, CURLOPT_TIMEOUT_MS, 0 as c_long);
            (lib.curl_easy_setopt)(easy.h, CURLOPT_CONNECT_ONLY, 1 as c_long);
            (lib.curl_easy_perform)(easy.h)
        };
        if rc != CURLE_OK {
            return Err(error_of(lib, rc, &errbuf[..], req.url));
        }
        if let Some(check) = req.check_addr {
            let mut ip: *const c_char = std::ptr::null();
            // SAFETY: PRIMARY_IP gives a C string owned by the handle.
            unsafe { (lib.curl_easy_getinfo)(easy.h, CURLINFO_PRIMARY_IP, &raw mut ip) };
            let text = if ip.is_null() { String::new() } else { unsafe { CStr::from_ptr(ip) }.to_string_lossy().into_owned() };
            let addr = text.split('%').next().unwrap_or("").parse().map_err(|_| Error::Blocked(format!("cannot read the address '{text}'")))?;
            check(addr)?;
        }
        let mut fd: c_int = -1;
        // SAFETY: ACTIVESOCKET takes a curl_socket_t pointer (an int on Unix).
        unsafe { (lib.curl_easy_getinfo)(easy.h, CURLINFO_ACTIVESOCKET, &raw mut fd) };
        if fd < 0 {
            return Err(Error::Io("libcurl gave no socket".into()));
        }
        let io = CurlIo { easy: Mutex::new(easy), _errbuf: errbuf, fd, down: AtomicBool::new(false), deadline: Mutex::new(req.deadline) };
        let framed = Framed::open(Box::new(io), &http, req.headers, req.protocols)?;
        Ok(Box::new(framed))
    }
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

const POLLIN: c_short = 1;
const POLLOUT: c_short = 4;
const SHUT_RDWR: c_int = 2;

unsafe extern "C" {
    fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, timeout_ms: c_int) -> c_int;
    fn shutdown(fd: c_int, how: c_int) -> c_int;
}

/// A connect-only connection: bytes through curl_easy_send and
/// curl_easy_recv (which do the TLS). The mutex keeps the handle to one
/// thread at a time; waiting happens outside it, in `poll`.
struct CurlIo {
    easy: Mutex<Easy>,
    _errbuf: Box<[c_char; CURL_ERROR_SIZE]>,
    fd: c_int,
    down: AtomicBool,
    /// The limit for the handshake; cleared after it.
    deadline: Mutex<Option<rf_util::time::Instant>>,
}

impl CurlIo {
    /// Wait until the socket is ready for `events`, at most 100 ms.
    fn wait(&self, events: c_short) -> Result<(), Error> {
        if self.down.load(Ordering::Relaxed) {
            return Err(Error::Closed);
        }
        time_left(*self.deadline.lock().unwrap_or_else(|e| e.into_inner()))?;
        let mut p = PollFd { fd: self.fd, events, revents: 0 };
        // SAFETY: one valid pollfd.
        unsafe { poll(&raw mut p, 1, 100) };
        Ok(())
    }
}

impl ByteIo for CurlIo {
    fn read(&self, buf: &mut [u8]) -> Result<usize, Error> {
        loop {
            let (rc, got) = {
                let e = self.easy.lock().unwrap_or_else(|e| e.into_inner());
                let mut got = 0usize;
                // SAFETY: a live handle in connect-only mode; buf is writable.
                let rc = unsafe { (e.lib.curl_easy_recv)(e.h, buf.as_mut_ptr().cast(), buf.len(), &raw mut got) };
                (rc, got)
            };
            match rc {
                CURLE_OK => return Ok(got),
                CURLE_AGAIN => self.wait(POLLIN)?,
                _ if self.down.load(Ordering::Relaxed) => return Err(Error::Closed),
                CURLE_RECV_ERROR | CURLE_GOT_NOTHING => return Err(Error::Closed),
                rc => return Err(Error::Io(format!("curl_easy_recv: {rc}"))),
            }
        }
    }

    fn write_all(&self, mut data: &[u8]) -> Result<(), Error> {
        while !data.is_empty() {
            let (rc, sent) = {
                let e = self.easy.lock().unwrap_or_else(|e| e.into_inner());
                let mut sent = 0usize;
                // SAFETY: a live handle in connect-only mode.
                let rc = unsafe { (e.lib.curl_easy_send)(e.h, data.as_ptr().cast(), data.len(), &raw mut sent) };
                (rc, sent)
            };
            match rc {
                CURLE_OK => data = &data[sent..],
                CURLE_AGAIN => self.wait(POLLOUT)?,
                _ if self.down.load(Ordering::Relaxed) => return Err(Error::Closed),
                rc => return Err(Error::Io(format!("curl_easy_send: {rc}"))),
            }
        }
        Ok(())
    }

    fn handshake_done(&self) {
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn shutdown(&self) {
        if !self.down.swap(true, Ordering::Relaxed) {
            // wake a reader in poll; curl closes the socket at cleanup
            // SAFETY: the socket is open until the handle is cleaned up.
            unsafe { shutdown(self.fd, SHUT_RDWR) };
        }
    }
}
