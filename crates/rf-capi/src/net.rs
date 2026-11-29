//! The C API of rf-net: requests (rfFetch), WebSockets and event streams
//! (rfSocketOpen) and the key/value store (rfStorage). One client per
//! context (with its cookie jar), owner thread only.
//!
//! Work runs on rf-net's threads. Each rfUpdate ([`update`]) polls the
//! requests and sockets of the context with a waker that is the context's
//! wake callback (what rfRun's windows set), so a finished request wakes
//! rfRun; their events then go to the callbacks and, with an action name,
//! into the action queue.

use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::{Action, NodeId, Ui, Value};
use rf_net::{Client, Error, EventSource, Fetch, Method, Multipart, Progress, Redirect, Request, Response, SseEvent, Storage, WebSocket, WsEvent, WsRequest, WsState};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

type WakeFn = Arc<dyn Fn() + Send + Sync>;

/// A std waker that runs the context's wake callback.
struct WakeLoop(Option<WakeFn>);

impl Wake for WakeLoop {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        if let Some(w) = &self.0 {
            w();
        }
    }
}

/// What a request said, kept as owned data.
#[derive(Clone, Default)]
struct FetchState {
    ty: RfFetchEventType,
    status: u32,
    error: RfNetError,
    message: String,
    progress: Progress,
}

struct CFetch {
    fetch: Fetch,
    /// The answer came (the future gave it).
    answered: bool,
    /// The response: whole, or streamed (then its pieces are read from it).
    response: Option<Response>,
    done: bool,
    streaming: bool,
    state: FetchState,
    callback: RfFetchFn,
    user: usize,
    free: RfNetFreeFn,
    action: Option<Arc<str>>,
    /// Pieces of the body that came: the last one (with a callback), or
    /// all since the last rfFetchGetData (without).
    data: Vec<u8>,
    /// What rfFetchGetData handed out (without a callback).
    data_out: Vec<u8>,
    /// The value rfFetchGetHeader gave last.
    header: String,
}

/// One socket event, as owned data.
#[derive(Clone, Default)]
struct SockEvent {
    ty: RfSocketEventType,
    text: String,
    name: String,
    id: String,
    code: u32,
    clean: bool,
    error: RfNetError,
    data: Vec<u8>,
}

enum Sock {
    Ws(WebSocket),
    Sse(EventSource),
}

struct CSocket {
    sock: Sock,
    callback: RfSocketFn,
    user: usize,
    free: RfNetFreeFn,
    action: Option<Arc<str>>,
    /// Events for rfSocketNextEvent (no callback).
    queue: VecDeque<SockEvent>,
    /// The event given last (its texts and bytes stay valid).
    current: SockEvent,
    /// The CLOSE event was made.
    ended: bool,
}

/// The network state of one context.
struct Net {
    client: Client,
    fetches: HashMap<u64, CFetch>,
    sockets: HashMap<u64, CSocket>,
    next: u64,
    storage: Option<Storage>,
    /// What the last rfStorageGetItem and the last rfStorageGetKey gave.
    text: String,
    key_text: String,
}

thread_local! {
    static NETS: RefCell<HashMap<usize, Net>> = RefCell::new(HashMap::new());
}

fn with_net<R>(context: RfContext, f: impl FnOnce(&mut Net) -> R) -> R {
    NETS.with(|n| {
        let mut n = n.borrow_mut();
        let net = n.entry(context as usize).or_insert_with(|| Net { client: Client::new(), fetches: HashMap::new(), sockets: HashMap::new(), next: 1, storage: None, text: String::new(), key_text: String::new() });
        f(net)
    })
}

fn error_code(e: &Error) -> RfNetError {
    match e {
        Error::InvalidUrl(_) => RF_NET_ERROR_INVALID_URL,
        Error::InvalidRequest(_) | Error::Json(_) => RF_NET_ERROR_INVALID_REQUEST,
        Error::Io(_) | Error::Status(_) => RF_NET_ERROR_IO,
        Error::Tls(_) => RF_NET_ERROR_TLS,
        Error::Timeout => RF_NET_ERROR_TIMEOUT,
        Error::Cancelled => RF_NET_ERROR_CANCELLED,
        Error::TooLarge => RF_NET_ERROR_TOO_LARGE,
        Error::TooManyRedirects => RF_NET_ERROR_TOO_MANY_REDIRECTS,
        Error::Protocol(_) => RF_NET_ERROR_PROTOCOL,
        Error::Blocked(_) => RF_NET_ERROR_BLOCKED,
        Error::Unsupported(_) => RF_NET_ERROR_UNSUPPORTED,
        Error::Closed => RF_NET_ERROR_CLOSED,
    }
}

fn fetch_event(s: &FetchState) -> RfFetchEvent {
    let p = &s.progress;
    RfFetchEvent {
        sType: RF_STRUCTURE_TYPE_FETCH_EVENT,
        pNext: std::ptr::null(),
        r#type: s.ty,
        status: s.status,
        error: s.error,
        message: s.message.as_ptr() as *const c_char,
        messageLength: s.message.len(),
        bytesSent: p.sent,
        bytesToSend: p.send_total.unwrap_or(0),
        bytesReceived: p.received,
        bytesToReceive: p.receive_total.unwrap_or(0),
    }
}

fn socket_event(e: &SockEvent) -> RfSocketEvent {
    RfSocketEvent {
        sType: RF_STRUCTURE_TYPE_SOCKET_EVENT,
        pNext: std::ptr::null(),
        r#type: e.ty,
        text: e.text.as_ptr() as *const c_char,
        textLength: e.text.len(),
        name: e.name.as_ptr() as *const c_char,
        nameLength: e.name.len(),
        id: e.id.as_ptr() as *const c_char,
        idLength: e.id.len(),
        code: e.code,
        clean: e.clean as RfBool32,
        error: e.error,
    }
}

impl CFetch {
    /// New events since the last poll.
    fn poll(&mut self, cx: &mut Context, out: &mut Vec<(FetchState, Vec<u8>)>) {
        if self.done {
            return;
        }
        let p = self.fetch.progress();
        if p != self.state.progress {
            self.state.progress = p;
            self.state.ty = RF_FETCH_EVENT_PROGRESS;
            out.push((self.state.clone(), Vec::new()));
        }
        if !self.answered {
            match Pin::new(&mut self.fetch).poll(cx) {
                Poll::Pending => return,
                Poll::Ready(Ok(resp)) => {
                    self.answered = true;
                    self.state.status = resp.status as u32;
                    self.state.ty = RF_FETCH_EVENT_HEAD;
                    out.push((self.state.clone(), Vec::new()));
                    self.response = Some(resp);
                    if !self.streaming {
                        self.finish(None, out);
                        return;
                    }
                }
                Poll::Ready(Err(e)) => {
                    self.answered = true;
                    self.finish(Some(e), out);
                    return;
                }
            }
        }
        let Some(mut resp) = self.response.take() else { return };
        let end = loop {
            match Pin::new(&mut resp.chunk()).poll(cx) {
                Poll::Pending => break None,
                Poll::Ready(Ok(Some(bytes))) => {
                    self.state.progress = self.fetch.progress();
                    self.state.ty = RF_FETCH_EVENT_DATA;
                    out.push((self.state.clone(), bytes));
                }
                Poll::Ready(Ok(None)) => break Some(None),
                Poll::Ready(Err(e)) => break Some(Some(e)),
            }
        };
        self.response = Some(resp);
        if let Some(e) = end {
            self.finish(e, out);
        }
    }

    fn finish(&mut self, e: Option<Error>, out: &mut Vec<(FetchState, Vec<u8>)>) {
        self.done = true;
        self.state.ty = RF_FETCH_EVENT_DONE;
        self.state.progress = self.fetch.progress();
        if let Some(e) = e {
            self.state.error = error_code(&e);
            self.state.message = e.to_string();
        }
        out.push((self.state.clone(), Vec::new()));
    }
}

fn ws_event(e: WsEvent) -> SockEvent {
    let mut s = SockEvent::default();
    match e {
        WsEvent::Open { protocol } => {
            s.ty = RF_SOCKET_EVENT_OPEN;
            s.text = protocol;
        }
        WsEvent::Text(t) => {
            s.ty = RF_SOCKET_EVENT_TEXT;
            s.text = t;
        }
        WsEvent::Binary(b) => {
            s.ty = RF_SOCKET_EVENT_BINARY;
            s.data = b;
        }
        WsEvent::Pong(b) => {
            s.ty = RF_SOCKET_EVENT_PONG;
            s.data = b;
        }
        WsEvent::Close { code, reason, clean } => {
            s.ty = RF_SOCKET_EVENT_CLOSE;
            s.code = code as u32;
            s.text = reason;
            s.clean = clean;
        }
        WsEvent::Error(e) => {
            s.ty = RF_SOCKET_EVENT_ERROR;
            s.error = error_code(&e);
            s.text = e.to_string();
        }
    }
    s
}

fn sse_event(e: SseEvent) -> SockEvent {
    let mut s = SockEvent::default();
    match e {
        SseEvent::Open => s.ty = RF_SOCKET_EVENT_OPEN,
        SseEvent::Message { event, data, id } => {
            s.ty = RF_SOCKET_EVENT_MESSAGE;
            s.name = event;
            s.text = data;
            s.id = id;
        }
        SseEvent::Error(e) => {
            s.ty = RF_SOCKET_EVENT_ERROR;
            s.error = error_code(&e);
            s.text = e.to_string();
        }
    }
    s
}

impl CSocket {
    fn poll(&mut self, out: &mut Vec<SockEvent>) {
        if self.ended {
            return;
        }
        match &mut self.sock {
            Sock::Ws(ws) => {
                while let Some(e) = ws.try_next() {
                    let closed = matches!(e, WsEvent::Close { .. });
                    out.push(ws_event(e));
                    if closed {
                        self.ended = true;
                        return;
                    }
                }
            }
            Sock::Sse(es) => {
                while let Some(e) = es.try_next() {
                    out.push(sse_event(e));
                }
                if es.is_closed() {
                    // every socket ends with a CLOSE
                    self.ended = true;
                    out.push(SockEvent { ty: RF_SOCKET_EVENT_CLOSE, code: 1000, clean: true, ..SockEvent::default() });
                }
            }
        }
    }
}

/// rfUpdate: the news of the context's requests and sockets go to their
/// callbacks and into `queue`.
pub(crate) fn update(context: RfContext, ui: &mut Ui, queue: &mut VecDeque<Action>) {
    let wake = ui.wake_callback();
    let waker = Waker::from(Arc::new(WakeLoop(wake)));
    let mut cx = Context::from_waker(&waker);
    let mut fetch_news = Vec::new();
    let mut socket_news = Vec::new();
    let found = NETS.with(|n| {
        let mut n = n.borrow_mut();
        let Some(net) = n.get_mut(&(context as usize)) else { return false };
        for (&id, f) in net.fetches.iter_mut() {
            let mut out = Vec::new();
            f.poll(&mut cx, &mut out);
            for (state, data) in out {
                fetch_news.push((id, f.callback, f.user, f.action.clone(), state, data));
            }
        }
        for (&id, s) in net.sockets.iter_mut() {
            let mut out = Vec::new();
            s.poll(&mut out);
            for e in out {
                if s.callback.is_none() {
                    s.queue.push_back(e.clone());
                }
                socket_news.push((id, s.callback, s.user, s.action.clone(), e));
            }
        }
        true
    });
    if !found {
        return;
    }
    // callbacks run with no borrow held: they may call the rfFetch functions
    for (id, callback, user, action, state, data) in fetch_news {
        if let Some(name) = action {
            queue.push_back(Action { name, event: "net", payload: Value::Int(id as i64), ..Default::default() });
        }
        if state.ty == RF_FETCH_EVENT_DATA {
            let kept = with_net(context, |net| {
                net.fetches.get_mut(&id).map(|f| {
                    if f.callback.is_some() {
                        f.data = data;
                    } else {
                        f.data.extend_from_slice(&data);
                    }
                })
            });
            if kept.is_none() {
                continue; // released by an earlier callback
            }
        }
        if let Some(cb) = callback {
            let ev = fetch_event(&state);
            // SAFETY: the app's callback with its user data; `ev` and its
            // text live through the call.
            unsafe { cb(user as *mut c_void, id, &ev) };
        }
    }
    for (id, callback, user, action, e) in socket_news {
        if let Some(name) = action {
            queue.push_back(Action { name, event: "net", payload: Value::Int(id as i64), ..Default::default() });
        }
        if let Some(cb) = callback {
            let alive = with_net(context, |net| net.sockets.get_mut(&id).map(|s| s.current = e.clone())).is_some();
            if alive {
                let ev = socket_event(&e);
                // SAFETY: as above.
                unsafe { cb(user as *mut c_void, id, &ev) };
            }
        }
    }
}

/// rfDestroyContext: everything stops; the free callbacks run.
pub(crate) fn forget(context: RfContext) {
    let gone = NETS.with(|n| n.borrow_mut().remove(&(context as usize)));
    if let Some(net) = gone {
        let frees: Vec<(RfNetFreeFn, usize)> = net.fetches.values().map(|f| (f.free, f.user)).chain(net.sockets.values().map(|s| (s.free, s.user))).collect();
        drop(net);
        for (free, user) in frees {
            if let Some(free) = free {
                // SAFETY: the app's free callback, once.
                unsafe { free(user as *mut c_void) };
            }
        }
    }
}

/// The text of a pointer and a length, or the name of the bad field.
unsafe fn text<'a>(p: *const c_char, len: usize, what: &str) -> Result<&'a str, RfResult> {
    unsafe { str_arg(p, len) }.ok_or_else(|| fail(RF_ERROR_INVALID_ARGUMENT, format!("{what} is not UTF-8")))
}

/// Present text, or None for NULL.
unsafe fn opt_text<'a>(p: *const c_char, len: usize, what: &str) -> Result<Option<&'a str>, RfResult> {
    if p.is_null() { Ok(None) } else { unsafe { text(p, len, what) }.map(Some) }
}

unsafe fn slice<'a, T>(p: *const T, n: usize) -> &'a [T] {
    if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
}

unsafe fn headers_of(p: *const RfHttpHeader, n: u32) -> Result<Vec<(String, String)>, RfResult> {
    let mut out = Vec::new();
    for h in unsafe { slice(p, n as usize) } {
        let name = unsafe { text(h.name, h.nameLength, "a header name") }?;
        let value = unsafe { text(h.value, h.valueLength, "a header value") }?;
        out.push((name.to_string(), value.to_string()));
    }
    Ok(out)
}

/// The rf-net request of an RfFetchInfo.
unsafe fn request_of(info: &RfFetchInfo, ui: &Ui) -> Result<Request, RfResult> {
    unsafe {
        let url = text(info.url, info.urlLength, "url")?;
        let method = match info.method {
            RF_HTTP_METHOD_GET => Method::Get,
            RF_HTTP_METHOD_HEAD => Method::Head,
            RF_HTTP_METHOD_POST => Method::Post,
            RF_HTTP_METHOD_PUT => Method::Put,
            RF_HTTP_METHOD_PATCH => Method::Patch,
            RF_HTTP_METHOD_DELETE => Method::Delete,
            RF_HTTP_METHOD_OPTIONS => Method::Options,
            RF_HTTP_METHOD_CUSTOM => Method::parse(text(info.customMethod, info.customMethodLength, "customMethod")?),
            _ => return Err(fail(RF_ERROR_INVALID_ARGUMENT, "rfFetch: unknown method")),
        };
        let mut req = Request::new(method, url);
        for (n, v) in headers_of(info.pHeaders, info.headerCount)? {
            req.headers.append(n, v);
        }
        let body = slice(info.pBody, info.bodyLength);
        let fields = slice(info.pFields, info.fieldCount as usize);
        req = match info.bodyKind {
            RF_FETCH_BODY_NONE => req,
            RF_FETCH_BODY_BYTES => req.body(body.to_vec()),
            RF_FETCH_BODY_TEXT => req.text(std::str::from_utf8(body).map_err(|_| fail(RF_ERROR_INVALID_ARGUMENT, "rfFetch: the text body is not UTF-8"))?),
            RF_FETCH_BODY_JSON => {
                let t = std::str::from_utf8(body).map_err(|_| fail(RF_ERROR_INVALID_ARGUMENT, "rfFetch: the JSON body is not UTF-8"))?;
                req.body(t.as_bytes().to_vec()).header("Content-Type", "application/json")
            }
            RF_FETCH_BODY_FORM => {
                let mut pairs = Vec::new();
                for f in fields {
                    pairs.push((text(f.name, f.nameLength, "a field name")?.to_string(), text(f.value, f.valueLength, "a field value")?.to_string()));
                }
                req.form(&pairs)
            }
            RF_FETCH_BODY_MULTIPART => {
                let mut form = Multipart::new();
                for f in fields {
                    let name = text(f.name, f.nameLength, "a field name")?;
                    match opt_text(f.fileName, f.fileNameLength, "fileName")? {
                        Some(file) => {
                            let ct = opt_text(f.contentType, f.contentTypeLength, "contentType")?.unwrap_or("");
                            form = form.file(name, file, ct, slice(f.value as *const u8, f.valueLength).to_vec());
                        }
                        None => form = form.text(name, text(f.value, f.valueLength, "a field value")?),
                    }
                }
                req.multipart(form)
            }
            _ => return Err(fail(RF_ERROR_INVALID_ARGUMENT, "rfFetch: unknown body kind")),
        };
        if let Some(ct) = opt_text(info.contentType, info.contentTypeLength, "contentType")? {
            req.headers.set("Content-Type", ct);
        }
        if let Some(t) = opt_text(info.bearerToken, info.bearerTokenLength, "bearerToken")? {
            req = req.bearer(t);
        }
        if let Some(u) = opt_text(info.userName, info.userNameLength, "userName")? {
            req = req.basic_auth(u, opt_text(info.password, info.passwordLength, "password")?.unwrap_or(""));
        }
        req.timeout = match info.timeoutMs {
            0 => None,
            u32::MAX => Some(Duration::ZERO),
            ms => Some(Duration::from_millis(ms as u64)),
        };
        if info.flags & RF_FETCH_NO_REDIRECTS_BIT != 0 {
            req.redirect = Redirect::Manual;
        } else if info.maxRedirects != 0 {
            req.redirect = Redirect::Follow(info.maxRedirects);
        }
        if info.maxBytes != 0 {
            req.max_bytes = usize::try_from(info.maxBytes).unwrap_or(usize::MAX);
        }
        req.streaming = info.flags & RF_FETCH_STREAM_BIT != 0;
        req.cookies = info.flags & RF_FETCH_NO_COOKIES_BIT == 0;
        req.danger_accept_invalid_certs = info.flags & RF_FETCH_ACCEPT_INVALID_CERTS_BIT != 0;
        if info.node != 0
            && let Some(check) = ui.network_check(NodeId(info.node))
        {
            req.check = Some(check);
        }
        Ok(req)
    }
}

fn action_of(p: *const c_char, len: usize) -> Result<Option<Arc<str>>, RfResult> {
    Ok(unsafe { opt_text(p, len, "actionName") }?.filter(|a| !a.is_empty()).map(Arc::from))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFetch(context: RfContext, pInfo: *const RfFetchInfo, callback: RfFetchFn, userData: *mut c_void, freeData: RfNetFreeFn, pFetch: *mut RfFetch) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(info), Some(out)) = (unsafe { pInfo.as_ref() }, unsafe { pFetch.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_FETCH_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfFetch: sType is not RF_STRUCTURE_TYPE_FETCH_INFO");
        }
        let mut req = match unsafe { request_of(info, ui) } {
            Ok(r) => r,
            Err(r) => return r,
        };
        if info.cancelGroup != 0 {
            match crate::cancel::token(context, info.cancelGroup) {
                Some(t) => req = req.signal(&t),
                None => return fail(RF_ERROR_INVALID_HANDLE, format!("rfFetch: the cancel group {} does not exist", info.cancelGroup)),
            }
        }
        let action = match action_of(info.actionName, info.actionNameLength) {
            Ok(a) => a,
            Err(r) => return r,
        };
        // progress wakes the loop too
        if let Some(wake) = ui.wake_callback() {
            req.on_progress = Some(Arc::new(move |_| wake()));
        }
        let streaming = req.streaming;
        with_net(context, |net| {
            let fetch = net.client.fetch(req);
            let id = net.next;
            net.next += 1;
            let state = FetchState { ty: RF_FETCH_EVENT_PROGRESS, ..FetchState::default() };
            net.fetches.insert(id, CFetch { fetch, answered: false, response: None, done: false, streaming, state, callback, user: userData as usize, free: freeData, action, data: Vec::new(), data_out: Vec::new(), header: String::new() });
            *out = id;
        });
        // the first poll happens at the next rfUpdate
        if let Some(wake) = ui.wake_callback() {
            wake();
        }
        RF_SUCCESS
    })
}

/// Runs `f` on a request of the context; RF_ERROR_INVALID_HANDLE when there
/// is no such request.
fn on_fetch(context: RfContext, fetch: RfFetch, f: impl FnOnce(&mut CFetch) -> RfResult) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        with_net(context, |net| match net.fetches.get_mut(&fetch) {
            Some(cf) => f(cf),
            None => RF_ERROR_INVALID_HANDLE,
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFetchGetState(context: RfContext, fetch: RfFetch, pState: *mut RfFetchEvent) -> RfResult {
    guard(|| {
        on_fetch(context, fetch, |f| match unsafe { pState.as_mut() } {
            Some(out) => {
                *out = fetch_event(&f.state);
                RF_SUCCESS
            }
            None => RF_ERROR_INVALID_ARGUMENT,
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFetchGetHeader(context: RfContext, fetch: RfFetch, name: *const c_char, nameLength: usize, pValue: *mut *const c_char, pValueLength: *mut usize) -> RfResult {
    guard(|| {
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        on_fetch(context, fetch, |f| {
            if pValue.is_null() || pValueLength.is_null() {
                return RF_ERROR_INVALID_ARGUMENT;
            }
            let Some(v) = f.response.as_ref().and_then(|r| r.header(name)) else { return RF_EMPTY };
            f.header = v.to_string();
            unsafe {
                *pValue = f.header.as_ptr() as *const c_char;
                *pValueLength = f.header.len();
            }
            RF_SUCCESS
        })
    })
}

fn give_bytes(bytes: &[u8], pp: *mut *const u8, n: *mut usize) -> RfResult {
    if pp.is_null() || n.is_null() {
        return RF_ERROR_INVALID_ARGUMENT;
    }
    unsafe {
        *pp = bytes.as_ptr();
        *n = bytes.len();
    }
    RF_SUCCESS
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFetchGetBody(context: RfContext, fetch: RfFetch, ppData: *mut *const u8, pSize: *mut usize) -> RfResult {
    guard(|| {
        on_fetch(context, fetch, |f| {
            let body: &[u8] = match &f.response {
                Some(r) if f.done && !f.streaming => &r.body,
                _ => &[],
            };
            give_bytes(body, ppData, pSize)
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFetchGetData(context: RfContext, fetch: RfFetch, ppData: *mut *const u8, pSize: *mut usize) -> RfResult {
    guard(|| {
        on_fetch(context, fetch, |f| {
            if f.callback.is_some() {
                return give_bytes(&f.data, ppData, pSize);
            }
            f.data_out = std::mem::take(&mut f.data);
            give_bytes(&f.data_out, ppData, pSize)
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFetchCancel(context: RfContext, fetch: RfFetch) -> RfResult {
    guard(|| {
        on_fetch(context, fetch, |f| {
            f.fetch.abort();
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFetchRelease(context: RfContext, fetch: RfFetch) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let Some(f) = with_net(context, |net| net.fetches.remove(&fetch)) else { return RF_ERROR_INVALID_HANDLE };
        let (free, user) = (f.free, f.user);
        drop(f); // cancels a running request
        if let Some(free) = free {
            // SAFETY: the app's free callback, once.
            unsafe { free(user as *mut c_void) };
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketOpen(context: RfContext, pInfo: *const RfSocketInfo, callback: RfSocketFn, userData: *mut c_void, freeData: RfNetFreeFn, pSocket: *mut RfSocket) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(info), Some(out)) = (unsafe { pInfo.as_ref() }, unsafe { pSocket.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_SOCKET_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSocketOpen: sType is not RF_STRUCTURE_TYPE_SOCKET_INFO");
        }
        let parts = (|| unsafe {
            let url = text(info.url, info.urlLength, "url")?;
            let headers = headers_of(info.pHeaders, info.headerCount)?;
            let bearer = opt_text(info.bearerToken, info.bearerTokenLength, "bearerToken")?;
            let protocols = opt_text(info.protocols, info.protocolsLength, "protocols")?.unwrap_or("");
            let action = action_of(info.actionName, info.actionNameLength)?;
            Ok::<_, RfResult>((url, headers, bearer, protocols, action))
        })();
        let (url, headers, bearer, protocols, action) = match parts {
            Ok(p) => p,
            Err(r) => return r,
        };
        let check = if info.node != 0 { ui.network_check(NodeId(info.node)) } else { None };
        let insecure = info.flags & RF_FETCH_ACCEPT_INVALID_CERTS_BIT != 0;
        let cookies = info.flags & RF_FETCH_NO_COOKIES_BIT == 0;
        let wake = ui.wake_callback();
        with_net(context, |net| {
            let sock = match info.kind {
                RF_SOCKET_WEBSOCKET => {
                    let mut req = WsRequest::new(url);
                    req.protocols = protocols.split(',').map(str::trim).filter(|p| !p.is_empty()).map(String::from).collect();
                    for (n, v) in &headers {
                        req.headers.append(n.clone(), v.clone());
                    }
                    if let Some(t) = bearer {
                        req = req.bearer(t);
                    }
                    if info.timeoutMs != 0 {
                        req.timeout = Duration::from_millis(info.timeoutMs as u64);
                    }
                    req.danger_accept_invalid_certs = insecure;
                    req.cookies = cookies;
                    req.check = check;
                    let ws = net.client.websocket(req);
                    if let Some(w) = wake.clone() {
                        ws.set_notify(move || w());
                    }
                    Sock::Ws(ws)
                }
                _ => {
                    let mut req = Request::get(url);
                    for (n, v) in &headers {
                        req.headers.append(n.clone(), v.clone());
                    }
                    if let Some(t) = bearer {
                        req = req.bearer(t);
                    }
                    req.danger_accept_invalid_certs = insecure;
                    req.cookies = cookies;
                    req.check = check;
                    let es = net.client.event_source(req);
                    if let Some(w) = wake.clone() {
                        es.set_notify(move || w());
                    }
                    Sock::Sse(es)
                }
            };
            let id = net.next;
            net.next += 1;
            net.sockets.insert(id, CSocket { sock, callback, user: userData as usize, free: freeData, action, queue: VecDeque::new(), current: SockEvent::default(), ended: false });
            *out = id;
        });
        if let Some(w) = wake {
            w();
        }
        RF_SUCCESS
    })
}

fn on_socket(context: RfContext, socket: RfSocket, f: impl FnOnce(&mut CSocket) -> RfResult) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        with_net(context, |net| match net.sockets.get_mut(&socket) {
            Some(s) => f(s),
            None => RF_ERROR_INVALID_HANDLE,
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketNextEvent(context: RfContext, socket: RfSocket, pEvent: *mut RfSocketEvent) -> RfResult {
    guard(|| {
        on_socket(context, socket, |s| {
            let Some(out) = (unsafe { pEvent.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
            let Some(e) = s.queue.pop_front() else { return RF_EMPTY };
            s.current = e;
            *out = socket_event(&s.current);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketGetData(context: RfContext, socket: RfSocket, ppData: *mut *const u8, pSize: *mut usize) -> RfResult {
    guard(|| {
        on_socket(context, socket, |s| give_bytes(&s.current.data, ppData, pSize))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketGetState(context: RfContext, socket: RfSocket, pState: *mut RfSocketState) -> RfResult {
    guard(|| {
        on_socket(context, socket, |s| {
            let Some(out) = (unsafe { pState.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
            *out = match &s.sock {
                Sock::Ws(ws) => match ws.state() {
                    WsState::Connecting => RF_SOCKET_CONNECTING,
                    WsState::Open => RF_SOCKET_OPEN,
                    WsState::Closing => RF_SOCKET_CLOSING,
                    WsState::Closed => RF_SOCKET_CLOSED,
                },
                Sock::Sse(es) if es.is_closed() => RF_SOCKET_CLOSED,
                Sock::Sse(es) if es.is_open() => RF_SOCKET_OPEN,
                Sock::Sse(_) => RF_SOCKET_CONNECTING,
            };
            RF_SUCCESS
        })
    })
}

/// The result of a send.
fn sent(r: Result<(), Error>) -> RfResult {
    match r {
        Ok(()) => RF_SUCCESS,
        Err(Error::Closed) => RF_EMPTY,
        Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.to_string()),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketSend(context: RfContext, socket: RfSocket, pData: *const u8, dataLength: usize, binary: RfBool32) -> RfResult {
    guard(|| {
        let data = unsafe { slice(pData, dataLength) };
        on_socket(context, socket, |s| match &s.sock {
            Sock::Ws(ws) if binary != 0 => sent(ws.send_binary(data)),
            Sock::Ws(ws) => match std::str::from_utf8(data) {
                Ok(t) => sent(ws.send_text(t)),
                Err(_) => fail(RF_ERROR_INVALID_ARGUMENT, "rfSocketSend: the text is not UTF-8"),
            },
            Sock::Sse(_) => fail(RF_ERROR_INVALID_ARGUMENT, "rfSocketSend: an event source cannot send"),
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketPing(context: RfContext, socket: RfSocket, pData: *const u8, dataLength: usize) -> RfResult {
    guard(|| {
        let data = unsafe { slice(pData, dataLength) };
        on_socket(context, socket, |s| match &s.sock {
            Sock::Ws(ws) => sent(ws.ping(data)),
            Sock::Sse(_) => fail(RF_ERROR_INVALID_ARGUMENT, "rfSocketPing: an event source has no pings"),
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketClose(context: RfContext, socket: RfSocket, code: u32, reason: *const c_char, reasonLength: usize) -> RfResult {
    guard(|| {
        let Some(reason) = (unsafe { str_arg(reason, reasonLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        on_socket(context, socket, |s| match &s.sock {
            Sock::Ws(ws) => match u16::try_from(code).map_err(|_| Error::InvalidRequest(format!("close code {code}"))).and_then(|c| ws.close(c, reason)) {
                Ok(()) => RF_SUCCESS,
                Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.to_string()),
            },
            Sock::Sse(es) => {
                es.close();
                RF_SUCCESS
            }
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSocketRelease(context: RfContext, socket: RfSocket) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let Some(s) = with_net(context, |net| net.sockets.remove(&socket)) else { return RF_ERROR_INVALID_HANDLE };
        let (free, user) = (s.free, s.user);
        drop(s); // closes it
        if let Some(free) = free {
            // SAFETY: the app's free callback, once.
            unsafe { free(user as *mut c_void) };
        }
        RF_SUCCESS
    })
}

/// Runs `f` with the context's store; RF_ERROR_INVALID_ARGUMENT before
/// rfStorageOpen.
fn on_storage(context: RfContext, f: impl FnOnce(&mut Storage, &mut String, &mut String) -> RfResult) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        with_net(context, |net| match &mut net.storage {
            Some(s) => f(s, &mut net.text, &mut net.key_text),
            None => fail(RF_ERROR_INVALID_ARGUMENT, "call rfStorageOpen first"),
        })
    })
}

fn storage_result(r: Result<(), Error>) -> RfResult {
    match r {
        Ok(()) => RF_SUCCESS,
        Err(e) => fail(RF_ERROR_IO, e.to_string()),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStorageOpen(context: RfContext, appName: *const c_char, appNameLength: usize) -> RfResult {
    guard(|| {
        let Some(app) = (unsafe { str_arg(appName, appNameLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        match Storage::open(app) {
            Ok(s) => {
                with_net(context, |net| net.storage = Some(s));
                RF_SUCCESS
            }
            Err(Error::InvalidRequest(e)) => fail(RF_ERROR_INVALID_ARGUMENT, e),
            Err(e) => fail(RF_ERROR_IO, e.to_string()),
        }
    })
}

/// Hands out `t` (kept in `keep`, a text of the context).
fn give_text(keep: &mut String, t: String, p: *mut *const c_char, n: *mut usize) -> RfResult {
    if p.is_null() || n.is_null() {
        return RF_ERROR_INVALID_ARGUMENT;
    }
    *keep = t;
    unsafe {
        *p = keep.as_ptr() as *const c_char;
        *n = keep.len();
    }
    RF_SUCCESS
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStorageGetItem(context: RfContext, key: *const c_char, keyLength: usize, pValue: *mut *const c_char, pValueLength: *mut usize) -> RfResult {
    guard(|| {
        let Some(key) = (unsafe { str_arg(key, keyLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        on_storage(context, |s, keep, _| match s.get_item(key) {
            Some(v) => give_text(keep, v, pValue, pValueLength),
            None => RF_EMPTY,
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStorageSetItem(context: RfContext, key: *const c_char, keyLength: usize, value: *const c_char, valueLength: usize) -> RfResult {
    guard(|| {
        let (Some(key), Some(value)) = (unsafe { str_arg(key, keyLength) }, unsafe { str_arg(value, valueLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        on_storage(context, |s, _, _| storage_result(s.set_item(key, value)))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStorageRemoveItem(context: RfContext, key: *const c_char, keyLength: usize) -> RfResult {
    guard(|| {
        let Some(key) = (unsafe { str_arg(key, keyLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        on_storage(context, |s, _, _| {
            if s.get_item(key).is_none() {
                return RF_EMPTY;
            }
            storage_result(s.remove_item(key))
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStorageClear(context: RfContext) -> RfResult {
    guard(|| {
        on_storage(context, |s, _, _| storage_result(s.clear()))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStorageGetKey(context: RfContext, index: u32, pKey: *mut *const c_char, pKeyLength: *mut usize) -> RfResult {
    guard(|| {
        on_storage(context, |s, _, keep| match s.key(index as usize) {
            Some(k) => give_text(keep, k, pKey, pKeyLength),
            None => RF_EMPTY,
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStorageGetCount(context: RfContext, pCount: *mut u32) -> RfResult {
    guard(|| {
        on_storage(context, |s, _, _| match unsafe { pCount.as_mut() } {
            Some(n) => {
                *n = s.len() as u32;
                RF_SUCCESS
            }
            None => RF_ERROR_INVALID_ARGUMENT,
        })
    })
}
