//! Android: Java's network stack through JNI (`rf_http::android_sys`, the
//! Java side is `com.renderfi.Net`). Android has no libcurl and gives
//! native code no TLS, so Java does the HTTP and the TLS.
//!
//! - HTTP goes through rf-http's shared stack (`rf_http::stack`):
//!   `HttpURLConnection` with Java's keep-alive pool.
//! - WebSockets: Java gives a TCP connection (`Socket`), made TLS for
//!   `wss://` (`SSLSocket`; the certificate and its host name are
//!   checked), and rf-net's own framing (`ws_frame.rs`) speaks WebSocket
//!   over it, as on Linux. The check sees the real address, before the
//!   TLS handshake and before any byte is sent.

use super::{Io, Transport, Wire, WsConn, WsWire, time_left, ws_http_url};
use crate::Error;
use crate::ws_frame::{ByteIo, Framed};
use rf_http::android_sys::{Failure, Socket};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct Java;

impl Java {
    pub(crate) fn new() -> Java {
        Java
    }
}

impl From<Failure> for Error {
    fn from(f: Failure) -> Error {
        rf_http::Error::from(f).into()
    }
}

impl Transport for Java {
    fn name(&self) -> String {
        "HttpURLConnection (Java)".into()
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        super::exchange(rf_http::stack::system().map_err(Error::Unsupported)?, req, io)
    }

    fn websocket(&self, req: &WsWire) -> Result<Box<dyn WsConn>, Error> {
        let http = ws_http_url(req.url)?;
        let u = rf_http::parse_url(&http)?;
        let left = time_left(req.deadline)?;
        let connect = left.map_or(req.connect_timeout, |l| l.min(req.connect_timeout));
        let socket = Socket::connect(u.host, u.port, connect)?;
        if let Some(check) = req.check_addr {
            let ip = socket.address().ok_or_else(|| Error::Blocked("cannot read the address of the connection".into()))?;
            check(ip)?;
        }
        // the handshakes (TLS, then WebSocket) must end before the deadline
        socket.set_timeout(time_left(req.deadline)?);
        if u.scheme == "https" {
            socket.secure(u.host, req.accept_invalid_certs)?;
        }
        let io = JavaIo { socket, down: AtomicBool::new(false) };
        Ok(Box::new(Framed::open(Box::new(io), &http, req.headers, req.protocols)?))
    }
}

/// A Java connection below a WebSocket.
struct JavaIo {
    socket: Socket,
    down: AtomicBool,
}

impl ByteIo for JavaIo {
    fn read(&self, buf: &mut [u8]) -> Result<usize, Error> {
        match self.socket.read(buf) {
            Ok(n) => Ok(n),
            Err(_) if self.down.load(Ordering::Relaxed) => Err(Error::Closed),
            Err(e) => Err(e.into()),
        }
    }

    fn write_all(&self, data: &[u8]) -> Result<(), Error> {
        match self.socket.write(data) {
            Ok(()) => Ok(()),
            Err(_) if self.down.load(Ordering::Relaxed) => Err(Error::Closed),
            Err(e) => Err(e.into()),
        }
    }

    fn handshake_done(&self) {
        // from now on a read may wait for ever
        self.socket.set_timeout(None);
    }

    fn shutdown(&self) {
        if !self.down.swap(true, Ordering::Relaxed) {
            self.socket.close();
        }
    }
}
