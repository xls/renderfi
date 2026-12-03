//! Linux and other Unix systems: libcurl, opened at run time (or linked
//! statically with the `curl-static` feature). The table is rf-http's, so
//! the process opens libcurl once.
//!
//! - HTTP goes through rf-http's shared stack (`rf_http::stack`): one
//!   multi handle for the process, with kept connections and HTTP/2.
//! - WebSockets: libcurl's connect-only mode gives the connection (TLS
//!   included), and our own framing (`ws_frame.rs`) speaks WebSocket over
//!   it with `curl_easy_send` and `curl_easy_recv`. That works with every
//!   libcurl since 7.18, also those built without WebSocket support.

use super::{Io, Transport, Wire, WsConn, WsWire, time_left, ws_http_url};
use crate::Error;
use crate::ws_frame::{ByteIo, Framed};
use rf_http::curl_sys::{self as sys, *};
use rf_http::stack::Stack;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_short};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct Curl {
    lib: &'static sys::Curl,
    stack: &'static dyn Stack,
}

impl Curl {
    pub(crate) fn open() -> Result<Curl, String> {
        let stack = rf_http::stack::system()?;
        Ok(Curl { lib: sys::lib()?, stack })
    }
}

impl Transport for Curl {
    fn name(&self) -> String {
        self.stack.name().to_string()
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        super::exchange(self.stack, req, io)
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
            // our framing speaks the HTTP/1.1 upgrade: TLS must not pick HTTP/2
            (lib.curl_easy_setopt)(easy.h, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_1_1);
            (lib.curl_easy_perform)(easy.h)
        };
        if rc != CURLE_OK {
            return Err(error_of(lib, rc, &errbuf[..], req.url).into());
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
