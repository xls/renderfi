//! The web: requests, sockets and the store go through the browser
//! (`fetch`, `WebSocket`, `EventSource`, `localStorage`).
//!
//! Event streams run on `fetch` with rf-net's own parser, as natively.
//!
//! The page's side is the loader `web/renderfi.js`: the imports
//! `env.rf_net_*` start things, and the loader calls the exports
//! `rf_net_*` with what happened. Bytes the loader gives come from the
//! export `rf_web_alloc` of rf-platform and are freed here.
//!
//! The browser's rules apply: it follows redirects and keeps cookies
//! itself, a page reads other origins only when they allow it (CORS), and
//! some headers cannot be set (`Cookie`, `Host`, ...).

use crate::fetch::{Shared, StreamHandle};
use crate::request::Body;
use crate::transport::WsFrame;
use crate::ws::WsEvent;
use crate::{Client, Error, Headers, Json, Request, Response, WsRequest};
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Start `fetch`. `spec` is JSON: method, url, headers, redirect,
    /// credentials; the body is separate. Answers come through
    /// `rf_net_fetch_head`, `rf_net_fetch_data` and `rf_net_fetch_done`.
    fn rf_net_fetch(id: u32, spec: *const u8, spec_len: usize, body: *const u8, body_len: usize, has_body: u32);
    fn rf_net_fetch_abort(id: u32);
    fn rf_net_ws_open(id: u32, url: *const u8, url_len: usize, protocols: *const u8, protocols_len: usize);
    fn rf_net_ws_send(id: u32, binary: u32, data: *const u8, len: usize) -> u32;
    fn rf_net_ws_close(id: u32, code: u32, reason: *const u8, len: usize);
    /// Call `rf_net_timer_due(id)` in `ms` milliseconds.
    fn rf_net_timer(id: u32, ms: u32);
    /// `out` gets the value's (pointer, length) from `rf_web_alloc`.
    fn rf_net_storage_get(key: *const u8, key_len: usize, out: *mut u32) -> u32;
    fn rf_net_storage_set(key: *const u8, key_len: usize, value: *const u8, value_len: usize) -> u32;
    fn rf_net_storage_remove(key: *const u8, key_len: usize);
    fn rf_net_storage_clear();
    fn rf_net_storage_len() -> u32;
    fn rf_net_storage_key(index: u32, out: *mut u32) -> u32;
}

/// A task that runs on the browser's main thread.
type Task = Pin<Box<dyn Future<Output = ()>>>;

thread_local! {
    static FETCHES: RefCell<HashMap<u32, (Arc<Shared>, bool)>> = RefCell::new(HashMap::new());
    static SOCKETS: RefCell<HashMap<u32, Arc<crate::ws::Shared>>> = RefCell::new(HashMap::new());
    static TASKS: RefCell<HashMap<u32, Task>> = RefCell::new(HashMap::new());
    /// Tasks woken while they ran.
    static AGAIN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// Timers of `sleep`: fired, and the waker.
    static TIMERS: RefCell<HashMap<u32, (bool, Option<Waker>)>> = RefCell::new(HashMap::new());
    static NEXT: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
}

fn next_id() -> u32 {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1).max(1));
        id
    })
}

/// Bytes the loader gave (from `rf_web_alloc`).
///
/// # Safety
/// `ptr` and `len` come from `rf_web_alloc(len)`, or `ptr` is null.
unsafe fn take(ptr: *mut u8, len: usize) -> Vec<u8> {
    if ptr.is_null() { Vec::new() } else { unsafe { Vec::from_raw_parts(ptr, len, len.max(1)) } }
}

unsafe fn take_text(ptr: *mut u8, len: usize) -> String {
    String::from_utf8_lossy(&unsafe { take(ptr, len) }).into_owned()
}

/// [`Client::fetch`] in the browser.
pub(crate) fn fetch(client: &Client, mut req: Request, shared: Arc<Shared>) {
    let mut headers = client.cfg.headers.clone();
    for (n, v) in req.headers.iter() {
        headers.set(n, v);
    }
    if let Some(bad) = headers.invalid() {
        shared.finish(Err(Error::InvalidRequest(bad)));
        return;
    }
    let body = match std::mem::take(&mut req.body) {
        Body::Empty => None,
        Body::Bytes(b) => Some(b),
        Body::Stream(mut r, _) => {
            // the browser takes a whole body: read the stream first
            let mut all = Vec::new();
            if let Err(e) = std::io::Read::read_to_end(&mut r, &mut all) {
                shared.finish(Err(Error::Io(format!("cannot read the request body: {e}"))));
                return;
            }
            Some(all)
        }
    };
    if let Some(c) = client.merged_check(req.check.take())
        && let Err(why) = c(crate::Hop::Url(&req.url))
    {
        shared.finish(Err(Error::Blocked(why)));
        return;
    }
    let spec = Json::obj([
        ("method", Json::from(req.method.as_str())),
        ("url", Json::from(req.url.as_str())),
        ("headers", Json::Arr(headers.iter().map(|(n, v)| Json::arr([n, v])).collect())),
        ("redirect", Json::from(match req.redirect {
            crate::Redirect::Follow(_) => "follow",
            crate::Redirect::Manual => "manual",
            crate::Redirect::Error => "error",
        })),
        ("credentials", Json::from(if req.cookies { "include" } else { "omit" })),
        ("timeout", Json::from(client.deadline(req.timeout).map_or(0, |d| d.saturating_duration_since(rf_util::time::Instant::now()).as_millis() as u64))),
    ])
    .to_string();
    let id = next_id();
    FETCHES.with(|f| f.borrow_mut().insert(id, (shared.clone(), req.streaming)));
    shared.on_cancel(move || unsafe { rf_net_fetch_abort(id) });
    let (bp, bl) = body.as_ref().map_or((std::ptr::null(), 0), |b| (b.as_ptr(), b.len()));
    shared.set_progress(|p| p.send_total = body.as_ref().map(|b| b.len() as u64));
    unsafe { rf_net_fetch(id, spec.as_ptr(), spec.len(), bp, bl, body.is_some() as u32) };
}

/// The head of a response: `head` is JSON (statusText, url, redirected,
/// headers).
///
/// # Safety
/// `head` and `len` come from `rf_web_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_net_fetch_head(id: u32, status: u32, head: *mut u8, len: usize) {
    let text = unsafe { take_text(head, len) };
    let Some((shared, streaming)) = FETCHES.with(|f| f.borrow().get(&id).cloned()) else { return };
    let j = Json::parse(&text).unwrap_or_default();
    let headers: Headers = j.get("headers").items().iter().filter_map(|p| Some((p.items().first()?.as_str()?.to_string(), p.items().get(1)?.as_str()?.to_string()))).collect();
    let mut resp = Response::new(status as u16, j.get("statusText").as_str().unwrap_or("").into(), j.get("url").as_str().unwrap_or("").into(), headers);
    resp.redirected = j.get("redirected").as_bool().unwrap_or(false);
    let total = resp.header("content-length").and_then(|v| v.parse().ok()).filter(|_| !resp.headers.contains("content-encoding"));
    shared.set_progress(|p| {
        p.sent = p.send_total.unwrap_or(0);
        p.receive_total = total;
    });
    if streaming {
        resp.stream = Some(StreamHandle(shared.clone()));
        shared.finish(Ok(resp));
    } else {
        // kept until the body is there
        PENDING.with(|p| p.borrow_mut().insert(id, (resp, Vec::new())));
    }
}

thread_local! {
    /// Responses that wait for the rest of their body.
    static PENDING: RefCell<HashMap<u32, (Response, Vec<u8>)>> = RefCell::new(HashMap::new());
}

/// A piece of the body.
///
/// # Safety
/// `data` and `len` come from `rf_web_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_net_fetch_data(id: u32, data: *mut u8, len: usize) {
    let bytes = unsafe { take(data, len) };
    let Some((shared, streaming)) = FETCHES.with(|f| f.borrow().get(&id).cloned()) else { return };
    let n = bytes.len() as u64;
    if streaming {
        let _ = shared.push_chunk(bytes);
    } else {
        PENDING.with(|p| {
            if let Some((_, body)) = p.borrow_mut().get_mut(&id) {
                body.extend_from_slice(&bytes);
            }
        });
    }
    shared.set_progress(|p| p.received += n);
}

/// The end: `ok` 1, or 0 with the reason as text.
///
/// # Safety
/// `data` and `len` come from `rf_web_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_net_fetch_done(id: u32, ok: u32, data: *mut u8, len: usize) {
    let why = unsafe { take_text(data, len) };
    let Some((shared, _)) = FETCHES.with(|f| f.borrow_mut().remove(&id)) else { return };
    let pending = PENDING.with(|p| p.borrow_mut().remove(&id));
    if ok == 0 {
        let e = if why == "timeout" { Error::Timeout } else if why == "abort" { Error::Cancelled } else { Error::Io(why) };
        shared.finish(Err(e.clone()));
        shared.end(Err(e));
        return;
    }
    if let Some((mut resp, body)) = pending {
        resp.body = body;
        shared.finish(Ok(resp));
    }
    shared.end(Ok(()));
}

/// [`Client::websocket`] in the browser.
pub(crate) fn websocket(req: &WsRequest, shared: Arc<crate::ws::Shared>) {
    let id = next_id();
    SOCKETS.with(|s| s.borrow_mut().insert(id, shared.clone()));
    shared.set_web(id);
    let protocols = req.protocols.join(",");
    unsafe { rf_net_ws_open(id, req.url.as_ptr(), req.url.len(), protocols.as_ptr(), protocols.len()) };
}

pub(crate) fn ws_send(id: u32, frame: &WsFrame) -> Result<(), Error> {
    let ok = match frame {
        WsFrame::Text(t) => unsafe { rf_net_ws_send(id, 0, t.as_ptr(), t.len()) },
        WsFrame::Binary(b) => unsafe { rf_net_ws_send(id, 1, b.as_ptr(), b.len()) },
        _ => return Err(Error::Unsupported("the browser sends pings and pongs itself".into())),
    };
    if ok != 0 { Ok(()) } else { Err(Error::Closed) }
}

pub(crate) fn ws_close(id: u32, code: u16, reason: &str) {
    unsafe { rf_net_ws_close(id, code as u32, reason.as_ptr(), reason.len()) }
}

/// What a browser socket did: `kind` 0 open (data: the protocol), 1 text,
/// 2 binary, 3 error, 4 a clean close, 5 a close that was not clean
/// (`code` and the reason as data).
///
/// # Safety
/// `data` and `len` come from `rf_web_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_net_ws_event(id: u32, kind: u32, code: u32, data: *mut u8, len: usize) {
    let bytes = unsafe { take(data, len) };
    let Some(s) = SOCKETS.with(|s| s.borrow().get(&id).cloned()) else { return };
    let text = || String::from_utf8_lossy(&bytes).into_owned();
    match kind {
        0 => s.push(WsEvent::Open { protocol: text() }),
        1 => s.push(WsEvent::Text(text())),
        2 => s.push(WsEvent::Binary(bytes.clone())),
        3 => s.push(WsEvent::Error(Error::Io(text()))),
        _ => {
            SOCKETS.with(|s| s.borrow_mut().remove(&id));
            s.push(WsEvent::Close { code: code as u16, reason: text(), clean: kind == 4 });
        }
    }
}

/// A task that runs when it is woken (the web has one thread and no
/// executor of its own): the event streams.
pub(crate) fn spawn(task: impl Future<Output = ()> + 'static) {
    let id = next_id();
    TASKS.with(|t| t.borrow_mut().insert(id, Box::pin(task)));
    poll_task(id);
}

struct TaskWake(u32);

impl Wake for TaskWake {
    fn wake(self: Arc<Self>) {
        poll_task(self.0);
    }
}

/// Polls a task. A wake while it runs (it is out of the map then) makes it
/// run once more after.
fn poll_task(id: u32) {
    let Some(mut task) = TASKS.with(|t| t.borrow_mut().remove(&id)) else {
        AGAIN.with(|a| a.borrow_mut().push(id));
        return;
    };
    loop {
        let waker = Waker::from(Arc::new(TaskWake(id)));
        if task.as_mut().poll(&mut Context::from_waker(&waker)).is_ready() {
            return;
        }
        let again = AGAIN.with(|a| {
            let mut a = a.borrow_mut();
            let n = a.len();
            a.retain(|&x| x != id);
            n != a.len()
        });
        if !again {
            TASKS.with(|t| t.borrow_mut().insert(id, task));
            return;
        }
    }
}

/// Waits `ms` milliseconds (a timer of the page).
pub(crate) fn sleep(ms: u64) -> impl Future<Output = ()> {
    let id = next_id();
    TIMERS.with(|t| t.borrow_mut().insert(id, (false, None)));
    unsafe { rf_net_timer(id, ms.min(u32::MAX as u64) as u32) };
    std::future::poll_fn(move |cx| {
        TIMERS.with(|t| {
            let mut t = t.borrow_mut();
            match t.get_mut(&id) {
                Some((true, _)) | None => {
                    t.remove(&id);
                    Poll::Ready(())
                }
                Some((false, w)) => {
                    *w = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        })
    })
}

/// A timer of [`sleep`] is due.
#[unsafe(no_mangle)]
pub extern "C" fn rf_net_timer_due(id: u32) {
    let w = TIMERS.with(|t| t.borrow_mut().get_mut(&id).and_then(|(fired, w)| {
        *fired = true;
        w.take()
    }));
    if let Some(w) = w {
        w.wake();
    }
}

/// A string the loader wrote as (pointer, length) into `out`.
fn out_string(f: impl FnOnce(*mut u32) -> u32) -> Option<String> {
    let mut out = [0u32; 2];
    if f(out.as_mut_ptr()) == 0 {
        return None;
    }
    Some(unsafe { take_text(out[0] as usize as *mut u8, out[1] as usize) })
}

pub(crate) fn storage_get(key: &str) -> Option<String> {
    out_string(|out| unsafe { rf_net_storage_get(key.as_ptr(), key.len(), out) })
}

pub(crate) fn storage_set(key: &str, value: &str) -> Result<(), Error> {
    if unsafe { rf_net_storage_set(key.as_ptr(), key.len(), value.as_ptr(), value.len()) } != 0 { Ok(()) } else { Err(Error::TooLarge) }
}

pub(crate) fn storage_remove(key: &str) -> Result<(), Error> {
    unsafe { rf_net_storage_remove(key.as_ptr(), key.len()) };
    Ok(())
}

pub(crate) fn storage_clear() -> Result<(), Error> {
    unsafe { rf_net_storage_clear() };
    Ok(())
}

pub(crate) fn storage_len() -> usize {
    unsafe { rf_net_storage_len() as usize }
}

pub(crate) fn storage_key(index: usize) -> Option<String> {
    out_string(|out| unsafe { rf_net_storage_key(index as u32, out) })
}
