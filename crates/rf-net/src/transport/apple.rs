//! macOS and iOS: Foundation, through the Objective-C runtime (`rf-objc`,
//! public API only). UNTESTED: type-checked from Linux
//! (scripts/check-apple.sh), never run.
//!
//! - HTTP goes through rf-http's shared stack (`rf_http::stack`): one
//!   NSURLSession for the process, with kept connections, HTTP/2 and
//!   HTTP/3.
//! - WebSockets: `NSURLSessionWebSocketTask` (macOS 10.15, iOS 13), each
//!   in a session of its own with a delegate of ours. It answers pings
//!   itself; a ping it sends has no payload, so its pong comes back
//!   empty. Foundation does not tell which address it connects to: with
//!   a check, the host is looked up and every address is checked before.

use super::{Io, Transport, Wire, WsConn, WsFrame, WsWire, check_before, time_left, ws_http_url};
use crate::Error;
use rf_http::stack::apple::{data_bytes, ns_data, ns_error, url_request};
use rf_objc::{ClassBuilder, Id, NIL, NO, Obj, Pool, Sel, block1, block2, call_block2, class, encoding, get_ivar, imp, msg, nsstring, sel, set_ivar, string_from};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub(crate) struct Foundation;

impl Foundation {
    pub(crate) fn new() -> Foundation {
        Foundation
    }
}

/// What the delegate tells the thread of the WebSocket.
enum Ev {
    /// The task ended: `None`, or the NSError code and text.
    Done(Option<(isize, String)>),
    /// A WebSocket opened, with the protocol the server picked.
    Open(String),
    Frame(WsFrame),
}

/// The Rust side of a delegate object.
struct Ctx {
    tx: Mutex<Sender<Ev>>,
    insecure: bool,
}

impl Ctx {
    fn send(&self, e: Ev) {
        let _ = self.tx.lock().unwrap_or_else(|e| e.into_inner()).send(e);
    }
}

const IVAR: &std::ffi::CStr = c"rf_net_ctx";

/// The delegate's context.
///
/// # Safety
/// `this` is a live delegate of our class whose context was set.
unsafe fn ctx<'a>(this: Id) -> Option<&'a Ctx> {
    unsafe { get_ivar(this, IVAR).cast::<Ctx>().as_ref() }
}

fn error_of(code: isize, text: String) -> Error {
    rf_http::stack::apple::error_of(code, text).into()
}

extern "C" fn did_complete(this: Id, _: Sel, _session: Id, _task: Id, error: Id) {
    // SAFETY: our delegate; error is nil or an NSError.
    unsafe {
        if let Some(c) = ctx(this) {
            c.send(Ev::Done(ns_error(error)));
        }
    }
}

extern "C" fn did_receive_challenge(this: Id, _: Sel, _session: Id, challenge: Id, handler: Id) {
    // SAFETY: live objects; the handler takes a disposition and a
    // credential (0 = use it, 1 = the default handling).
    unsafe {
        let space = msg![Id; challenge, "protectionSpace"];
        let method = string_from(msg![Id; space, "authenticationMethod"]);
        if ctx(this).is_some_and(|c| c.insecure) && method == "NSURLAuthenticationMethodServerTrust" {
            let trust = msg![*mut c_void; space, "serverTrust"];
            let cred = msg![Id; class!("NSURLCredential"), "credentialForTrust:", trust];
            call_block2::<isize, Id>(handler, 0, cred);
        } else {
            call_block2::<isize, Id>(handler, 1, NIL);
        }
    }
}

extern "C" fn did_open(this: Id, _: Sel, _session: Id, _task: Id, protocol: Id) {
    // SAFETY: our delegate; protocol is nil or an NSString.
    unsafe {
        if let Some(c) = ctx(this) {
            c.send(Ev::Open(string_from(protocol)));
        }
    }
}

extern "C" fn did_close(this: Id, _: Sel, _session: Id, _task: Id, code: isize, reason: Id) {
    // SAFETY: our delegate; reason is nil or NSData.
    unsafe {
        if let Some(c) = ctx(this) {
            c.send(Ev::Frame(WsFrame::Close(code as u16, data_text(reason))));
        }
    }
}

extern "C" fn did_invalidate(this: Id, _: Sel, _session: Id, _error: Id) {
    // the session is gone: free the context
    // SAFETY: the pointer came from Arc::into_raw in `session`.
    unsafe {
        let p = get_ivar(this, IVAR).cast::<Ctx>();
        set_ivar(this, IVAR, std::ptr::null_mut());
        if !p.is_null() {
            drop(Arc::from_raw(p));
        }
    }
}

/// The text of an NSData (empty for nil).
///
/// # Safety
/// `data` is nil or a live NSData.
unsafe fn data_text(data: Id) -> String {
    unsafe { String::from_utf8_lossy(&data_bytes(data)).into_owned() }
}

/// Our delegate class, made once.
fn delegate_class() -> rf_objc::Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        use encoding::{ID, NSINTEGER, VOID};
        // SAFETY: each method has the C signature of its selector.
        unsafe {
            let mut b = ClassBuilder::new(c"RfNetSessionDelegate", class!("NSObject")).expect("the class RfNetSessionDelegate is made once");
            b.add_pointer_ivar(IVAR);
            b.add_method(sel!("URLSession:task:didCompleteWithError:"), imp!(did_complete: extern "C" fn(Id, Sel, Id, Id, Id)), &[VOID, ID, ID, ID]);
            b.add_method(sel!("URLSession:didReceiveChallenge:completionHandler:"), imp!(did_receive_challenge: extern "C" fn(Id, Sel, Id, Id, Id)), &[VOID, ID, ID, ID]);
            b.add_method(sel!("URLSession:webSocketTask:didOpenWithProtocol:"), imp!(did_open: extern "C" fn(Id, Sel, Id, Id, Id)), &[VOID, ID, ID, ID]);
            b.add_method(sel!("URLSession:webSocketTask:didCloseWithCode:reason:"), imp!(did_close: extern "C" fn(Id, Sel, Id, Id, isize, Id)), &[VOID, ID, ID, NSINTEGER, ID]);
            b.add_method(sel!("URLSession:didBecomeInvalidWithError:"), imp!(did_invalidate: extern "C" fn(Id, Sel, Id, Id)), &[VOID, ID, ID]);
            b.register() as usize
        }
    }) as rf_objc::Class
}

/// A new session whose delegate sends to `tx`. Owned.
///
/// # Safety
/// Inside an autorelease pool.
unsafe fn session(tx: Sender<Ev>, insecure: bool, idle: Duration) -> Obj {
    unsafe {
        let config = msg![Id; class!("NSURLSessionConfiguration"), "ephemeralSessionConfiguration"];
        msg![(); config, "setHTTPShouldSetCookies:", NO];
        msg![(): config, "setHTTPCookieAcceptPolicy:", 1usize => usize]; // never
        msg![(): config, "setURLCache:", NIL => Id];
        msg![(): config, "setTimeoutIntervalForRequest:", idle.as_secs_f64() => f64];
        let delegate = msg![Id; msg![Id; delegate_class(), "alloc"], "init"];
        let ctx = Arc::new(Ctx { tx: Mutex::new(tx), insecure });
        set_ivar(delegate, IVAR, Arc::into_raw(ctx).cast_mut().cast());
        // the session keeps its delegate until it is invalidated
        let s = msg![Id: class!("NSURLSession"), "sessionWithConfiguration:delegate:delegateQueue:", config => Id, delegate => Id, NIL => Id];
        msg![(); delegate, "release"];
        Obj::retained(s).expect("NSURLSession")
    }
}

/// A task and its session, cancelled and let go on drop.
struct Running {
    session: Obj,
    task: Obj,
}

// SAFETY: NSURLSession and its tasks may be used from any thread.
unsafe impl Send for Running {}
unsafe impl Sync for Running {}

impl Drop for Running {
    fn drop(&mut self) {
        let _pool = Pool::new();
        // SAFETY: live objects we hold.
        unsafe {
            msg![(); self.task.id(), "cancel"];
            msg![(); self.session.id(), "finishTasksAndInvalidate"];
        }
    }
}

impl Transport for Foundation {
    fn name(&self) -> String {
        "NSURLSession (Foundation)".into()
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        super::exchange(rf_http::stack::system().map_err(Error::Unsupported)?, req, io)
    }

    fn websocket(&self, req: &WsWire) -> Result<Box<dyn WsConn>, Error> {
        let http = ws_http_url(req.url)?;
        if let Some(check) = req.check_addr {
            check_before(&http, &mut |ip| check(ip))?;
        }
        let (tx, rx) = channel();
        let running = {
            let _pool = Pool::new();
            // SAFETY: as in `exchange`.
            unsafe {
                let mut headers = req.headers.clone();
                if !req.protocols.is_empty() {
                    headers.set("Sec-WebSocket-Protocol", req.protocols.join(", "));
                }
                let r = url_request("GET", req.url, &headers, time_left(req.deadline)?).map_err(Error::from)?;
                let session = session(tx.clone(), req.accept_invalid_certs, Duration::from_secs(60 * 60 * 24 * 365));
                let task = msg![Id; session.id(), "webSocketTaskWithRequest:", r];
                let task = Obj::retained(task).ok_or_else(|| Error::Unsupported("WebSockets need macOS 10.15 or iOS 13".into()))?;
                msg![(); task.id(), "resume"];
                Running { session, task }
            }
        };
        // wait for the opening
        let protocol = loop {
            time_left(req.deadline)?;
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Ev::Open(p)) => break p,
                Ok(Ev::Done(Some((code, text)))) => return Err(error_of(code, text)),
                Ok(Ev::Done(None)) => return Err(Error::Protocol("the server refused the WebSocket".into())),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Io("the session ended".into())),
            }
        };
        Ok(Box::new(AppleWs { running, protocol, tx: Mutex::new(tx), rx: Mutex::new(rx), waiting: AtomicBool::new(false), down: AtomicBool::new(false) }))
    }
}

/// An NSURLSessionWebSocketTask.
struct AppleWs {
    running: Running,
    protocol: String,
    /// For the completion handlers of receive and ping.
    tx: Mutex<Sender<Ev>>,
    rx: Mutex<Receiver<Ev>>,
    /// A receive is asked for and has not come back.
    waiting: AtomicBool,
    down: AtomicBool,
}

impl AppleWs {
    fn task(&self) -> Id {
        self.running.task.id()
    }

    fn sender(&self) -> Sender<Ev> {
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The close code and reason the task saw, when it saw one.
    fn close_frame(&self) -> Option<WsFrame> {
        // SAFETY: a live task.
        unsafe {
            let code = msg![isize; self.task(), "closeCode"];
            (code != 0).then(|| WsFrame::Close(code as u16, data_text(msg![Id; self.task(), "closeReason"])))
        }
    }
}

impl WsConn for AppleWs {
    fn protocol(&self) -> String {
        self.protocol.clone()
    }

    fn send(&self, frame: WsFrame) -> Result<(), Error> {
        let _pool = Pool::new();
        let task = self.task();
        // SAFETY: documented methods with their types; the message object
        // is owned and released after the call.
        unsafe {
            let message = match &frame {
                WsFrame::Text(t) => msg![Id; msg![Id; class!("NSURLSessionWebSocketMessage"), "alloc"], "initWithString:", nsstring(t).id()],
                WsFrame::Binary(b) => msg![Id; msg![Id; class!("NSURLSessionWebSocketMessage"), "alloc"], "initWithData:", ns_data(b)],
                WsFrame::Close(code, reason) => {
                    msg![(): task, "cancelWithCloseCode:reason:", *code as isize => isize, ns_data(reason.as_bytes()) => Id];
                    return Ok(());
                }
                WsFrame::Pong(_) => return Ok(()), // Foundation answers pings
                WsFrame::Ping(_) => {
                    let tx = self.sender();
                    let done = block1(move |error: Id| {
                        if error.is_null() {
                            let _ = tx.send(Ev::Frame(WsFrame::Pong(Vec::new())));
                        }
                    });
                    msg![(); task, "sendPingWithPongReceiveHandler:", done.as_ptr()];
                    return Ok(());
                }
            };
            let message = Obj::owned(message).ok_or_else(|| Error::Unsupported("WebSockets need macOS 10.15 or iOS 13".into()))?;
            let (dtx, drx) = channel::<Option<String>>();
            let done = block1(move |error: Id| {
                let _ = dtx.send(ns_error(error).map(|e| e.1));
            });
            msg![(); task, "sendMessage:completionHandler:", message.id(), done.as_ptr()];
            match drx.recv_timeout(Duration::from_secs(60)) {
                Ok(None) => Ok(()),
                Ok(Some(e)) => Err(Error::Io(e)),
                Err(_) => Err(Error::Timeout),
            }
        }
    }

    fn recv(&self) -> Result<WsFrame, Error> {
        let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.down.load(Ordering::Relaxed) {
                return Err(Error::Closed);
            }
            if !self.waiting.swap(true, Ordering::AcqRel) {
                let tx = self.sender();
                let _pool = Pool::new();
                let handler = block2(move |message: Id, error: Id| {
                    // SAFETY: Foundation gives a live message or an error.
                    let ev = unsafe {
                        if message.is_null() {
                            Ev::Done(ns_error(error))
                        } else if msg![isize; message, "type"] == 1 {
                            Ev::Frame(WsFrame::Text(string_from(msg![Id; message, "string"])))
                        } else {
                            Ev::Frame(WsFrame::Binary(data_bytes(msg![Id; message, "data"])))
                        }
                    };
                    let _ = tx.send(ev);
                });
                // SAFETY: a live task; the block is copied by Foundation.
                unsafe { msg![(); self.task(), "receiveMessageWithCompletionHandler:", handler.as_ptr()] };
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Ev::Frame(f @ (WsFrame::Text(_) | WsFrame::Binary(_)))) => {
                    self.waiting.store(false, Ordering::Release);
                    return Ok(f);
                }
                Ok(Ev::Frame(f)) => return Ok(f),
                Ok(Ev::Done(_)) => {
                    // the receive failed: the socket closed or broke
                    return self.close_frame().ok_or(Error::Closed);
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Closed),
            }
        }
    }

    fn shutdown(&self) {
        if !self.down.swap(true, Ordering::AcqRel) {
            let _pool = Pool::new();
            // SAFETY: a live task.
            unsafe { msg![(); self.task(), "cancel"] };
        }
    }
}
