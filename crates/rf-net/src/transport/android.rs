//! Android: Java's network stack through JNI (`rf_http::android_sys`, the
//! Java side is `com.renderfi.Net`). Android has no libcurl and gives
//! native code no TLS, so Java does the HTTP and the TLS.
//!
//! - HTTP: `HttpURLConnection`, one per exchange. It follows no redirect
//!   and keeps no cookies (the client does both). When the app set no
//!   `Accept-Encoding`, Android asks for gzip and decodes it itself.
//! - The blocking Java calls (the request, the status, the body) run on a
//!   thread of their own and send what they get over a channel. The
//!   worker thread waits on that channel, looks at the cancel flag and the
//!   deadline every 50 ms, and stops the exchange (`disconnect`) when
//!   asked: a blocked read then ends at once. A body from a stream is sent
//!   on the worker thread (it reads the app's stream), and the cancel flag
//!   is checked between its pieces.
//! - Java does not tell which address it connects to: with a check, the
//!   host is looked up and every address is checked before.
//! - Methods: what `HttpURLConnection` sends (GET, HEAD, POST, PUT,
//!   DELETE, PATCH, OPTIONS, TRACE). Other methods fail with
//!   [`Error::Unsupported`].
//! - Plain `http://` goes through `HttpURLConnection` too. Android refuses
//!   it unless the app's manifest allows cleartext traffic;
//!   `scripts/build_android.sh` allows it (`usesCleartextTraffic`), as
//!   renderfi does on the other systems.
//! - WebSockets: Java gives a TCP connection (`Socket`), made TLS for
//!   `wss://` (`SSLSocket`; the certificate and its host name are
//!   checked), and rf-net's own framing (`ws_frame.rs`) speaks WebSocket
//!   over it, as on Linux. The check sees the real address, before the
//!   TLS handshake and before any byte is sent.

use super::{Head, Io, Transport, Wire, WireBody, WsConn, WsWire, check_before, time_left, ws_http_url};
use crate::ws_frame::{ByteIo, Framed};
use crate::{Error, Headers};
use rf_http::android_sys::{BodyLen, Failure, Http, Kind, Socket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

/// The size of one piece of a body.
const PIECE: usize = 64 << 10;

pub(crate) struct Java;

impl From<Failure> for Error {
    fn from(f: Failure) -> Error {
        match f.kind {
            Kind::Timeout => Error::Timeout,
            Kind::Tls => Error::Tls(f.text),
            Kind::InvalidUrl => Error::InvalidUrl(f.text),
            Kind::Unsupported => Error::Unsupported(f.text),
            Kind::Io => Error::Io(f.text),
        }
    }
}

/// What the Java thread tells the worker thread.
enum Ev {
    Sent(u64),
    Head(Head),
    Data(Vec<u8>),
    /// The exchange ended: the body was read to its end, or the failure.
    Done(Result<(), Error>),
}

/// Stops the exchange when the worker thread leaves early (cancel, a
/// deadline, an error of the client): the Java thread's blocked call fails
/// and it ends.
struct StopOnDrop<'a>(&'a Http, bool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        if !self.1 {
            self.0.cancel();
        }
    }
}

/// The Java thread: sends the body bytes (when they were given at once),
/// waits for the head, reads the body. Stops when the worker thread is
/// gone (a send fails).
fn run(http: &Http, body: Option<Vec<u8>>, decoded: bool, tx: &SyncSender<Ev>) -> Result<(), Error> {
    let gone = |_| Error::Cancelled;
    if let Some(body) = body {
        let mut sent = 0u64;
        for piece in body.chunks(PIECE) {
            http.write(piece)?;
            sent += piece.len() as u64;
            tx.send(Ev::Sent(sent)).map_err(gone)?;
        }
    }
    let status = http.finish()?;
    let mut headers = Headers::new();
    for (n, v) in http.headers() {
        headers.append(n, v);
    }
    // Android decodes only the gzip it asked for: anything else is left to
    // the client
    let decoded = decoded && !headers.contains("content-encoding");
    tx.send(Ev::Head(Head { status, status_text: http.status_text(), headers, decoded })).map_err(gone)?;
    let mut buf = vec![0u8; PIECE];
    loop {
        let n = http.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        tx.send(Ev::Data(buf[..n].to_vec())).map_err(gone)?;
    }
}

impl Transport for Java {
    fn name(&self) -> String {
        "HttpURLConnection (Java)".into()
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        if io.cancelled() {
            return Err(Error::Cancelled);
        }
        if req.check_addr {
            check_before(req.url, &mut |ip| io.check_addr(ip))?;
        }
        let left = time_left(req.deadline)?;
        let connect = left.map_or(req.connect_timeout, |l| l.min(req.connect_timeout));
        let length = match req.body {
            WireBody::None => BodyLen::None,
            WireBody::Bytes(b) => BodyLen::Fixed(b.len() as u64),
            WireBody::Stream(Some(n)) => BodyLen::Fixed(n),
            WireBody::Stream(None) => BodyLen::Unknown,
        };
        let headers: Vec<(&str, &str)> = req.headers.iter().collect();
        let http = Arc::new(Http::open(req.url, req.method, &headers, connect, left, req.accept_invalid_certs, false, length)?);
        let mut stop = StopOnDrop(&http, false);

        // a stream is read here (the app's reader lives on this thread)
        if let WireBody::Stream(_) = req.body {
            let mut buf = vec![0u8; PIECE];
            loop {
                if io.cancelled() {
                    return Err(Error::Cancelled);
                }
                time_left(req.deadline)?;
                let n = io.read_body(&mut buf)?;
                if n == 0 {
                    break;
                }
                http.write(&buf[..n])?;
            }
        }
        let body = match req.body {
            WireBody::Bytes(b) => Some(b.to_vec()),
            _ => None,
        };

        let (tx, rx) = sync_channel::<Ev>(8);
        let java = http.clone();
        let decoded = req.decode;
        std::thread::Builder::new()
            .name("rf-net-java".into())
            .spawn(move || {
                let r = run(&java, body, decoded, &tx);
                let _ = tx.send(Ev::Done(r));
            })
            .map_err(|_| Error::Io("cannot start a thread".into()))?;

        loop {
            if io.cancelled() {
                return Err(Error::Cancelled);
            }
            time_left(req.deadline)?;
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Ev::Sent(n)) => io.sent(n),
                Ok(Ev::Head(head)) => io.head(head)?,
                Ok(Ev::Data(d)) => io.data(&d)?,
                Ok(Ev::Done(r)) => {
                    // read to the end (or failed): nothing to stop
                    stop.1 = true;
                    return r;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Io("the Java thread ended".into())),
            }
        }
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
