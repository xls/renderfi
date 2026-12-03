//! macOS and iOS: NSURLSession (Foundation), through the Objective-C
//! runtime (`rf-objc`, public API only). UNTESTED: type-checked from Linux
//! (scripts/check-apple.sh), never run.
//!
//! - One session for the process, made at the first request and kept.
//!   Foundation keeps its connections (at most 6 to one host) and speaks
//!   HTTP/2 and HTTP/3 where the server does: many requests to one host
//!   share a connection. A second session of the same kind is for
//!   requests that accept any certificate
//!   ([`Wire::accept_invalid_certs`]): they never share a connection with
//!   the others.
//! - The session has one delegate. It knows which thread waits for which
//!   task (by the task's number) and sends the head, the body pieces and
//!   the upload count there over a channel. It refuses redirects (the
//!   caller follows them).
//! - Cookies, the URL cache and stored passwords of Foundation are off:
//!   the callers keep cookies and the cache themselves, the same way on
//!   every system.
//! - Foundation asks for gzip, deflate and brotli and decodes them.
//! - Foundation does not tell which address it connects to: with a check,
//!   the host is looked up and every address is checked before each
//!   request.
//! - An upload stream is read into memory first (Foundation would need an
//!   `NSInputStream`).
//! - `Set-Cookie` headers come joined with commas from Foundation; they
//!   are split again where a new `name=` starts.

use super::{Head, Io, POLL, Stack, Wire, WireBody, check_before, time_left};
use crate::{Error, Headers};
use rf_objc::{ClassBuilder, Id, NIL, NO, Obj, Pool, Sel, array_items, call_block1, call_block2, class, encoding, error_text, get_ivar, imp, msg, nsstring, sel, set_ivar, string_from};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Connections to one host at the same time, as in browsers.
const HOST_CONNECTIONS: isize = 6;

/// What the delegate tells the thread that waits for a task.
enum Ev {
    Head(u16, Headers),
    Data(Vec<u8>),
    Sent(u64),
    /// The task ended: `None`, or the NSError code and text.
    Done(Option<(isize, String)>),
}

/// The Rust side of a session's delegate: who waits for which task.
struct Routes {
    /// The task's `taskIdentifier` -> the thread that waits for it.
    tasks: Mutex<HashMap<usize, Sender<Ev>>>,
    /// Accept any server certificate.
    insecure: bool,
}

impl Routes {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<usize, Sender<Ev>>> {
        self.tasks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// # Safety
    /// `task` is a live NSURLSessionTask.
    unsafe fn send(&self, task: Id, e: Ev) {
        let id = unsafe { msg![usize; task, "taskIdentifier"] };
        if let Some(tx) = self.lock().get(&id) {
            let _ = tx.send(e);
        }
    }
}

const IVAR: &std::ffi::CStr = c"rf_http_routes";

/// The delegate's routes.
///
/// # Safety
/// `this` is a live delegate of our class whose routes were set.
unsafe fn routes<'a>(this: Id) -> Option<&'a Routes> {
    unsafe { get_ivar(this, IVAR).cast::<Routes>().as_ref() }
}

// NSError codes (NSURLErrorDomain).
const CANCELLED: isize = -999;
const TIMED_OUT: isize = -1001;
const BAD_URL: isize = -1000;

/// An NSURLError as our error.
pub fn error_of(code: isize, text: String) -> Error {
    match code {
        TIMED_OUT => Error::Timeout,
        CANCELLED => Error::Cancelled,
        BAD_URL => Error::InvalidUrl(text),
        -1206..=-1200 | -2000 => Error::Tls(text),
        _ => Error::Io(text),
    }
}

/// `Set-Cookie: a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT, b=2` back
/// into its cookies: split at a comma that starts a new `name=`.
fn split_set_cookie(joined: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in joined.split(',') {
        let starts_cookie = part.trim_start().split_once('=').is_some_and(|(n, _)| !n.is_empty() && !n.contains([';', ' ']));
        match out.last_mut() {
            Some(last) if !starts_cookie => {
                last.push(',');
                last.push_str(part);
            }
            _ => out.push(part.trim().to_string()),
        }
    }
    out
}

/// The headers of an `NSHTTPURLResponse`.
///
/// # Safety
/// `response` is a live NSHTTPURLResponse.
unsafe fn response_headers(response: Id) -> Headers {
    let mut h = Headers::new();
    unsafe {
        let dict = msg![Id; response, "allHeaderFields"];
        for key in array_items(msg![Id; dict, "allKeys"]) {
            let name = string_from(key);
            let value = string_from(msg![Id; dict, "objectForKey:", key]);
            if name.eq_ignore_ascii_case("set-cookie") {
                for c in split_set_cookie(&value) {
                    h.append(name.clone(), c);
                }
            } else {
                h.append(name, value);
            }
        }
    }
    h
}

/// The NSError code and text, `None` for nil.
///
/// # Safety
/// `error` is nil or a live NSError.
pub unsafe fn ns_error(error: Id) -> Option<(isize, String)> {
    (!error.is_null()).then(|| unsafe { (msg![isize; error, "code"], error_text(error)) })
}

/// The bytes of an NSData (empty for nil).
///
/// # Safety
/// `data` is nil or a live NSData.
pub unsafe fn data_bytes(data: Id) -> Vec<u8> {
    unsafe {
        let n = msg![usize; data, "length"];
        let p = msg![*const u8; data, "bytes"];
        if n == 0 || p.is_null() { Vec::new() } else { std::slice::from_raw_parts(p, n).to_vec() }
    }
}

/// An autoreleased NSData with a copy of `bytes`.
///
/// # Safety
/// Inside an autorelease pool.
pub unsafe fn ns_data(bytes: &[u8]) -> Id {
    unsafe { msg![Id: class!("NSData"), "dataWithBytes:length:", bytes.as_ptr() as *const c_void => *const c_void, bytes.len() => usize] }
}

/// An NSMutableURLRequest for `url` with the method and headers, and no
/// cookies or cache of Foundation. `timeout`: how long the request may
/// wait for the next bytes.
///
/// # Safety
/// Inside an autorelease pool.
pub unsafe fn url_request(method: &str, url: &str, headers: &Headers, timeout: Option<Duration>) -> Result<Id, Error> {
    unsafe {
        let ns_url = msg![Id; class!("NSURL"), "URLWithString:", nsstring(url).id()];
        if ns_url.is_null() {
            return Err(Error::InvalidUrl(url.into()));
        }
        let r = msg![Id; class!("NSMutableURLRequest"), "requestWithURL:", ns_url];
        msg![(); r, "setHTTPMethod:", nsstring(method).id()];
        msg![(); r, "setHTTPShouldHandleCookies:", NO];
        // 1 = NSURLRequestReloadIgnoringLocalCacheData
        msg![(): r, "setCachePolicy:", 1usize => usize];
        if let Some(t) = timeout {
            msg![(): r, "setTimeoutInterval:", t.as_secs_f64() => f64];
        }
        for (n, v) in headers.iter() {
            msg![(); r, "addValue:forHTTPHeaderField:", nsstring(v).id(), nsstring(n).id()];
        }
        Ok(r)
    }
}

extern "C" fn did_receive_response(this: Id, _: Sel, _session: Id, task: Id, response: Id, handler: Id) {
    // SAFETY: called by Foundation with live objects; the handler takes an
    // NSURLSessionResponseDisposition (1 = allow).
    unsafe {
        if let Some(r) = routes(this) {
            let status = msg![isize; response, "statusCode"];
            r.send(task, Ev::Head(u16::try_from(status).unwrap_or(0), response_headers(response)));
        }
        call_block1::<isize>(handler, 1);
    }
}

extern "C" fn did_receive_data(this: Id, _: Sel, _session: Id, task: Id, data: Id) {
    // SAFETY: a live task and a live NSData.
    unsafe {
        if let Some(r) = routes(this) {
            let bytes = data_bytes(data);
            if !bytes.is_empty() {
                r.send(task, Ev::Data(bytes));
            }
        }
    }
}

extern "C" fn did_send(this: Id, _: Sel, _session: Id, task: Id, _sent: i64, total_sent: i64, _expected: i64) {
    // SAFETY: our delegate and a live task.
    unsafe {
        if let Some(r) = routes(this) {
            r.send(task, Ev::Sent(total_sent.max(0) as u64));
        }
    }
}

extern "C" fn did_complete(this: Id, _: Sel, _session: Id, task: Id, error: Id) {
    // SAFETY: our delegate; error is nil or an NSError.
    unsafe {
        if let Some(r) = routes(this) {
            r.send(task, Ev::Done(ns_error(error)));
        }
    }
}

extern "C" fn will_redirect(_this: Id, _: Sel, _session: Id, _task: Id, _response: Id, _request: Id, handler: Id) {
    // nil: do not follow; the 3xx comes to the caller, which follows it
    // SAFETY: the handler takes an NSURLRequest.
    unsafe { call_block1::<Id>(handler, NIL) }
}

extern "C" fn did_receive_challenge(this: Id, _: Sel, _session: Id, challenge: Id, handler: Id) {
    // SAFETY: live objects; the handler takes a disposition and a
    // credential (0 = use it, 1 = the default handling).
    unsafe {
        let space = msg![Id; challenge, "protectionSpace"];
        let method = string_from(msg![Id; space, "authenticationMethod"]);
        if routes(this).is_some_and(|r| r.insecure) && method == "NSURLAuthenticationMethodServerTrust" {
            let trust = msg![*mut c_void; space, "serverTrust"];
            let cred = msg![Id; class!("NSURLCredential"), "credentialForTrust:", trust];
            call_block2::<isize, Id>(handler, 0, cred);
        } else {
            call_block2::<isize, Id>(handler, 1, NIL);
        }
    }
}

/// Our delegate class, made once.
fn delegate_class() -> rf_objc::Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        use encoding::{ID, VOID};
        const I64: &str = "q";
        // SAFETY: each method has the C signature of its selector.
        unsafe {
            let mut b = ClassBuilder::new(c"RfHttpSessionDelegate", class!("NSObject")).expect("the class RfHttpSessionDelegate is made once");
            b.add_pointer_ivar(IVAR);
            b.add_method(sel!("URLSession:dataTask:didReceiveResponse:completionHandler:"), imp!(did_receive_response: extern "C" fn(Id, Sel, Id, Id, Id, Id)), &[VOID, ID, ID, ID, ID]);
            b.add_method(sel!("URLSession:dataTask:didReceiveData:"), imp!(did_receive_data: extern "C" fn(Id, Sel, Id, Id, Id)), &[VOID, ID, ID, ID]);
            b.add_method(sel!("URLSession:task:didSendBodyData:totalBytesSent:totalBytesExpectedToSend:"), imp!(did_send: extern "C" fn(Id, Sel, Id, Id, i64, i64, i64)), &[VOID, ID, ID, I64, I64, I64]);
            b.add_method(sel!("URLSession:task:didCompleteWithError:"), imp!(did_complete: extern "C" fn(Id, Sel, Id, Id, Id)), &[VOID, ID, ID, ID]);
            b.add_method(sel!("URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:"), imp!(will_redirect: extern "C" fn(Id, Sel, Id, Id, Id, Id, Id)), &[VOID, ID, ID, ID, ID, ID]);
            b.add_method(sel!("URLSession:didReceiveChallenge:completionHandler:"), imp!(did_receive_challenge: extern "C" fn(Id, Sel, Id, Id, Id)), &[VOID, ID, ID, ID]);
            b.register() as usize
        }
    }) as rf_objc::Class
}

/// A session that lives as long as the process, and its routes.
struct Session {
    session: Obj,
    routes: &'static Routes,
}

// SAFETY: NSURLSession may be used from any thread.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

impl Session {
    fn new(insecure: bool) -> Session {
        let _pool = Pool::new();
        // the delegate points to the routes for as long as the process lives
        let routes: &'static Routes = Box::leak(Box::new(Routes { tasks: Mutex::default(), insecure }));
        // SAFETY: documented Foundation calls with their C types.
        unsafe {
            let config = msg![Id; class!("NSURLSessionConfiguration"), "defaultSessionConfiguration"];
            msg![(); config, "setHTTPShouldSetCookies:", NO];
            msg![(): config, "setHTTPCookieAcceptPolicy:", 1usize => usize]; // never
            msg![(): config, "setHTTPCookieStorage:", NIL => Id];
            msg![(): config, "setURLCache:", NIL => Id];
            msg![(): config, "setURLCredentialStorage:", NIL => Id];
            msg![(): config, "setHTTPMaximumConnectionsPerHost:", HOST_CONNECTIONS => isize];
            let delegate = msg![Id; msg![Id; delegate_class(), "alloc"], "init"];
            set_ivar(delegate, IVAR, std::ptr::from_ref(routes).cast_mut().cast());
            // the session keeps its delegate; a nil queue: Foundation makes
            // a serial queue for the delegate calls
            let s = msg![Id: class!("NSURLSession"), "sessionWithConfiguration:delegate:delegateQueue:", config => Id, delegate => Id, NIL => Id];
            msg![(); delegate, "release"];
            Session { session: Obj::retained(s).expect("NSURLSession"), routes }
        }
    }
}

/// A task that runs: cancelled and forgotten on drop.
struct Running<'a> {
    task: Obj,
    id: usize,
    routes: &'a Routes,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.routes.lock().remove(&self.id);
        let _pool = Pool::new();
        // SAFETY: a live task; a task that ended ignores the cancel.
        unsafe { msg![(); self.task.id(), "cancel"] };
    }
}

struct Foundation {
    secure: OnceLock<Session>,
    insecure: OnceLock<Session>,
}

pub(crate) fn stack() -> &'static dyn Stack {
    static STACK: Foundation = Foundation { secure: OnceLock::new(), insecure: OnceLock::new() };
    &STACK
}

impl Stack for Foundation {
    fn name(&self) -> &str {
        "NSURLSession (Foundation)"
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        if io.cancelled() {
            return Err(Error::Cancelled);
        }
        if req.check_addr {
            check_before(req.url, &mut |ip| io.check_addr(ip))?;
        }
        let body: Option<Vec<u8>> = match req.body {
            WireBody::None => None,
            WireBody::Bytes(b) => Some(b.to_vec()),
            WireBody::Stream(_) => {
                let mut all = Vec::new();
                let mut buf = vec![0u8; 64 << 10];
                loop {
                    let n = io.read_body(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    all.extend_from_slice(&buf[..n]);
                }
                Some(all)
            }
        };
        let session = if req.accept_invalid_certs { self.insecure.get_or_init(|| Session::new(true)) } else { self.secure.get_or_init(|| Session::new(false)) };
        let (tx, rx) = channel();
        let _running = {
            let _pool = Pool::new();
            // SAFETY: Foundation calls with their documented types; the
            // objects live in the pool or in `Running`.
            unsafe {
                let r = url_request(req.method, req.url, req.headers, time_left(req.deadline)?)?;
                if let Some(b) = &body {
                    msg![(); r, "setHTTPBody:", ns_data(b)];
                }
                let task = msg![Id; session.session.id(), "dataTaskWithRequest:", r];
                let task = Obj::retained(task).ok_or_else(|| Error::Io("NSURLSession made no task".into()))?;
                let id = msg![usize; task.id(), "taskIdentifier"];
                // the route is there before the task starts
                session.routes.lock().insert(id, tx);
                let running = Running { task, id, routes: session.routes };
                msg![(); running.task.id(), "resume"];
                running
            }
        };
        let mut head_seen = false;
        loop {
            if io.cancelled() {
                return Err(Error::Cancelled);
            }
            time_left(req.deadline)?;
            match rx.recv_timeout(POLL) {
                Ok(Ev::Head(status, headers)) => {
                    head_seen = true;
                    io.head(Head { status, status_text: String::new(), headers, decoded: true, version: 0 })?;
                }
                Ok(Ev::Data(d)) => io.data(&d)?,
                Ok(Ev::Sent(n)) => io.sent(n),
                Ok(Ev::Done(None)) if head_seen => return Ok(()),
                Ok(Ev::Done(None)) => return Err(Error::Protocol("the server sent no response".into())),
                Ok(Ev::Done(Some((code, text)))) => return Err(error_of(code, text)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Io("the session ended".into())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn set_cookie_split() {
        assert_eq!(super::split_set_cookie("a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT, b=2; Path=/"), ["a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT", "b=2; Path=/"]);
    }
}
