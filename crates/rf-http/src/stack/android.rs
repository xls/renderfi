//! Android: Java's `HttpURLConnection` through JNI (`android_sys`, the
//! Java side is `com.renderfi.Net`). Android has no libcurl and gives
//! native code no TLS, so Java does the HTTP and the TLS. UNTESTED here:
//! type-checked from Linux (scripts/check_android.sh).
//!
//! - Connections are kept by Java: `HttpURLConnection` has a keep-alive
//!   pool for the process (5 idle connections for each host, kept for 5
//!   minutes). A connection goes back to the pool when the body was read
//!   to its end and the stream was closed; this code always reads to the
//!   end, and stops an exchange with `disconnect` only when the caller
//!   leaves early (cancel, a time limit, an error).
//! - HTTP/1.1 only: Android's `HttpURLConnection` does not speak HTTP/2.
//!   Each request that runs needs a connection of its own (Java sets no
//!   limit per host). An app that needs HTTP/2 on Android gives rf-net a
//!   transport of its own (for example on Cronet).
//! - It follows no redirect and keeps no cookies and no cache (the
//!   callers do all three). When the caller set no `Accept-Encoding`,
//!   Android asks for gzip and decodes it itself.
//! - The blocking Java calls (the request, the status, the body) run on a
//!   thread of their own and send what they get over a channel. The
//!   calling thread waits on that channel, looks at the cancel flag and
//!   the deadline every 50 ms, and stops the exchange (`disconnect`) when
//!   asked: a blocked read then ends at once. A body from a stream is sent
//!   on the calling thread (it reads the caller's stream), and the cancel
//!   flag is checked between its pieces.
//! - Java does not tell which address it connects to: with a check, the
//!   host is looked up and every address is checked before each request.
//! - Methods: what `HttpURLConnection` sends (GET, HEAD, POST, PUT,
//!   DELETE, PATCH, OPTIONS, TRACE). Other methods fail with
//!   [`Error::Unsupported`].
//! - Plain `http://` goes through `HttpURLConnection` too. Android refuses
//!   it unless the app's manifest allows cleartext traffic;
//!   `scripts/build_android.sh` allows it (`usesCleartextTraffic`), as
//!   renderfi does on the other systems.

use super::{Head, Io, POLL, Stack, Wire, WireBody, check_before, time_left};
use crate::android_sys::{BodyLen, Http};
use crate::{Error, Headers};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};

/// The size of one piece of a body.
const PIECE: usize = 64 << 10;

struct Java;

pub(crate) fn stack() -> &'static dyn Stack {
    &Java
}

/// What the Java thread tells the calling thread.
enum Ev {
    Sent(u64),
    Head(Head),
    Data(Vec<u8>),
    /// The exchange ended: the body was read to its end, or the failure.
    Done(Result<(), Error>),
}

/// Stops the exchange when the calling thread leaves early (cancel, a
/// deadline, an error of the caller): the Java thread's blocked call
/// fails and it ends.
struct StopOnDrop<'a>(&'a Http, bool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        if !self.1 {
            self.0.cancel();
        }
    }
}

/// The Java thread: sends the body bytes (when they were given at once),
/// waits for the head, reads the body to its end. Stops when the calling
/// thread is gone (a send fails).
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
    // the caller
    let decoded = decoded && !headers.contains("content-encoding");
    tx.send(Ev::Head(Head { status, status_text: http.status_text(), headers, decoded, version: 11 })).map_err(gone)?;
    let mut buf = vec![0u8; PIECE];
    loop {
        let n = http.read(&mut buf)?;
        if n == 0 {
            // the end: closing the stream now gives the connection back
            return Ok(());
        }
        tx.send(Ev::Data(buf[..n].to_vec())).map_err(gone)?;
    }
}

impl Stack for Java {
    fn name(&self) -> &str {
        "HttpURLConnection (Java)"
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

        // a stream is read here (the caller's reader lives on this thread)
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
            .name("rf-http-java".into())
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
            match rx.recv_timeout(POLL) {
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
}
