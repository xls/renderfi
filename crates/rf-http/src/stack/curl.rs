//! Linux and other Unix systems: libcurl, opened at run time (or linked
//! statically with the `curl-static` feature).
//!
//! - One multi handle for the process, driven by one thread
//!   (`rf-http-curl`). It owns the connection pool: connections are kept
//!   and used again, at most 6 to one host; many requests to an HTTP/2
//!   host share one connection as streams; the DNS answers and the TLS
//!   sessions are shared too. The thread sleeps in `curl_multi_poll`
//!   while transfers run and in a channel while there are none: an idle
//!   app does no work.
//! - A transfer's callbacks run on that thread. They send what they get
//!   (the head, body pieces, the upload count) over a channel to the
//!   thread that called [`Stack::exchange`], which gives it to its
//!   [`Io`].
//! - A long exchange ([`Wire::long`]) and an upload from a stream run with
//!   the easy interface on the calling thread, on a connection of their
//!   own: their `Io` may block, and that must not stop the shared thread.
//!   So does every exchange when libcurl is older than 7.68 (no
//!   `curl_multi_poll`).
//! - libcurl decodes gzip and deflate, and brotli and zstd when it was
//!   built with them, when the caller set no `Accept-Encoding`.
//! - With a check, the address of the connection is given to
//!   [`Io::check_addr`] before each request is sent (libcurl 7.80 or
//!   newer), also on a connection that is used again.

use super::{Head, Io, POLL, Stack, Wire, WireBody, time_left};
use crate::curl_sys::{self as sys, *};
use crate::{Error, Headers};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_void};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Connections to one host at the same time, as in browsers.
const HOST_CONNECTIONS: c_long = 6;
/// Idle connections that are kept for the next request.
const KEPT_CONNECTIONS: c_long = 32;

struct CurlStack {
    lib: &'static sys::Curl,
    name: String,
    /// `None`: this libcurl has no multi interface we can use.
    multi: Option<Multi>,
}

pub(crate) fn stack() -> Result<&'static dyn Stack, String> {
    static STACK: OnceLock<Result<CurlStack, String>> = OnceLock::new();
    STACK
        .get_or_init(|| {
            let lib = sys::lib().map_err(|e| format!("{e}. Install libcurl (the package is usually called libcurl4 or curl)"))?;
            Ok(CurlStack { lib, name: sys::name()?.to_string(), multi: Multi::start(lib) })
        })
        .as_ref()
        .map(|s| s as &dyn Stack)
        .map_err(Clone::clone)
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

/// What the callbacks of one transfer see.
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
        let mut version: c_long = 0;
        // SAFETY: HTTP_VERSION takes a long pointer (libcurl 7.50; an
        // older one leaves the zero).
        unsafe { (self.lib.curl_easy_getinfo)(self.easy, CURLINFO_HTTP_VERSION, &raw mut version) };
        let version = match version {
            1 => 10,
            2 => 11,
            3 => 20,
            30 => 30,
            _ => 0,
        };
        self.head_sent = true;
        if let Err(e) = self.io.head(Head { status, status_text: text, headers, decoded: self.decoded, version }) {
            self.fail(e);
        }
    }

    /// The result of the transfer after curl ended it with `rc`.
    fn finish(&mut self, rc: c_int, errbuf: &[c_char], url: &str) -> Result<(), Error> {
        if let Some(e) = self.error.take() {
            return Err(e);
        }
        if rc != CURLE_OK {
            return Err(error_of(self.lib, rc, errbuf, url));
        }
        if !self.head_sent {
            // a response without a body: the head was never given
            self.head_done();
            if let Some(e) = self.error.take() {
                return Err(e);
            }
            if !self.head_sent {
                return Err(Error::Protocol("the server sent no response".into()));
            }
        }
        Ok(())
    }
}

/// SAFETY for every callback: `user` is the `Sink` given with the
/// matching DATA option, alive while the transfer runs; `data` holds
/// `size * n` bytes.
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

/// A connection is there (a new one, or one that is used again) and
/// nothing is sent yet: the address goes to the check.
extern "C" fn on_prereq(user: *mut c_void, primary_ip: *const c_char, _: *const c_char, _: c_int, _: c_int) -> c_int {
    let sink = unsafe { &mut *user.cast::<Sink>() };
    if !sink.check_addr {
        return 0;
    }
    let text = unsafe { CStr::from_ptr(primary_ip) }.to_string_lossy();
    // "fe80::1%eth0": the part after % names the interface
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

/// What an easy handle points to while its transfer runs.
struct Keep {
    _url: CString,
    _method: CString,
    _list: List,
    errbuf: Box<[c_char; CURL_ERROR_SIZE]>,
}

/// Sets every option of one exchange on `h`.
///
/// # Safety
/// `h` is a live easy handle. `sink` points to the transfer's `Sink` and
/// stays valid, as the returned `Keep`, until the transfer is over.
unsafe fn prepare(lib: &'static sys::Curl, h: *mut c_void, req: &Wire, sink: *mut c_void) -> Result<Keep, Error> {
    let url = CString::new(req.url).map_err(|_| Error::InvalidUrl(req.url.into()))?;
    let mut errbuf = Box::new([0 as c_char; CURL_ERROR_SIZE]);
    // SAFETY: url and errbuf live in `Keep`.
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

    // SAFETY: each option gets the type curl.h names; the list and the
    // method live in `Keep`, the body bytes are copied by curl.
    unsafe {
        let set = |opt: c_int, v: c_long| (lib.curl_easy_setopt)(h, opt, v);
        let mut rcs = vec![
            (lib.curl_easy_setopt)(h, CURLOPT_HTTPHEADER, list.p),
            (lib.curl_easy_setopt)(h, CURLOPT_HEADERFUNCTION, on_header as WriteFn),
            (lib.curl_easy_setopt)(h, CURLOPT_HEADERDATA, sink),
            (lib.curl_easy_setopt)(h, CURLOPT_WRITEFUNCTION, on_write as WriteFn),
            (lib.curl_easy_setopt)(h, CURLOPT_WRITEDATA, sink),
            (lib.curl_easy_setopt)(h, CURLOPT_XFERINFOFUNCTION, on_progress as XferInfoFn),
            (lib.curl_easy_setopt)(h, CURLOPT_XFERINFODATA, sink),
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
                // the size first: curl then copies that many bytes
                rcs.push((lib.curl_easy_setopt)(h, CURLOPT_POSTFIELDSIZE_LARGE, b.len() as i64));
                rcs.push((lib.curl_easy_setopt)(h, CURLOPT_COPYPOSTFIELDS, b.as_ptr()));
                if m != "POST" {
                    rcs.push((lib.curl_easy_setopt)(h, CURLOPT_CUSTOMREQUEST, method.as_ptr()));
                }
            }
            (m, WireBody::Stream(len)) => {
                rcs.push(set(CURLOPT_UPLOAD, 1));
                rcs.push((lib.curl_easy_setopt)(h, CURLOPT_READFUNCTION, on_read as ReadFn));
                rcs.push((lib.curl_easy_setopt)(h, CURLOPT_READDATA, sink));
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
            // the check must see the address: without this option (libcurl
            // before 7.80) the request is not made at all
            let rc = [(lib.curl_easy_setopt)(h, CURLOPT_PREREQFUNCTION, on_prereq as PrereqFn), (lib.curl_easy_setopt)(h, CURLOPT_PREREQDATA, sink)];
            if rc != [CURLE_OK; 2] {
                return Err(Error::Unsupported("this libcurl is too old to check addresses (7.80 or newer is needed)".into()));
            }
        }
    }
    Ok(Keep { _url: url, _method: method, _list: list, errbuf })
}

impl Stack for CurlStack {
    fn name(&self) -> &str {
        &self.name
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        match &self.multi {
            Some(multi) if !req.long && !matches!(req.body, WireBody::Stream(_)) && reuse() => multi.exchange(self.lib, req, io),
            _ => alone(self.lib, req, io),
        }
    }
}

/// False with the environment variable `RF_HTTP_REUSE=0`: every exchange
/// runs on its own, on a new connection (to measure, and to find bugs).
fn reuse() -> bool {
    static REUSE: OnceLock<bool> = OnceLock::new();
    *REUSE.get_or_init(|| rf_util::env::flag("RF_HTTP_REUSE") != Some(false))
}

/// One exchange with the easy interface, on this thread and on a
/// connection of its own.
fn alone(lib: &'static sys::Curl, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
    let easy = Easy::new(lib)?;
    let mut sink = Sink { io, easy: easy.h, lib, lines: Vec::new(), head_sent: false, decoded: req.decode, sent: 0, error: None, check_addr: req.check_addr };
    // SAFETY: the sink and `keep` outlive the perform call.
    let (rc, keep) = unsafe {
        let keep = prepare(lib, easy.h, req, (&raw mut sink).cast())?;
        ((lib.curl_easy_perform)(easy.h), keep)
    };
    let r = sink.finish(rc, &keep.errbuf[..], req.url);
    // the handle goes before what it points to
    drop(easy);
    drop(keep);
    r
}

/// What a transfer on the shared thread tells the thread that waits for
/// it.
enum Ev {
    Head(Head),
    Data(Vec<u8>),
    Sent(u64),
    /// The address of the connection: answer true to go on.
    Addr(IpAddr, Sender<bool>),
    Done(Result<(), Error>),
}

/// The `Io` of a transfer on the shared thread: everything goes over the
/// channel to the thread that waits.
struct QueueIo {
    tx: Sender<Ev>,
    cancel: Arc<AtomicBool>,
}

impl QueueIo {
    fn send(&self, e: Ev) -> Result<(), Error> {
        // nobody waits any more: stop the transfer
        self.tx.send(e).map_err(|_| Error::Cancelled)
    }
}

impl Io for QueueIo {
    fn read_body(&mut self, _: &mut [u8]) -> Result<usize, Error> {
        Ok(0) // a stream never comes here
    }
    fn sent(&mut self, bytes: u64) {
        let _ = self.send(Ev::Sent(bytes));
    }
    fn head(&mut self, head: Head) -> Result<(), Error> {
        self.send(Ev::Head(head))
    }
    fn data(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.send(Ev::Data(bytes.to_vec()))
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    fn check_addr(&mut self, ip: IpAddr) -> Result<(), Error> {
        // The check runs on the waiting thread (it is the caller's code).
        // That thread answers at once: it does nothing else.
        let (tx, rx) = channel();
        self.send(Ev::Addr(ip, tx))?;
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(true) => Ok(()),
            _ => Err(Error::Blocked(format!("{ip} was refused"))),
        }
    }
}

/// The `QueueIo` that a transfer's sink points to, freed on drop.
struct IoBox(*mut QueueIo);

impl Drop for IoBox {
    fn drop(&mut self) {
        // SAFETY: the pointer came from Box::into_raw in `Transfer::new`
        // and is freed only here, after the handle and the sink are gone.
        unsafe { drop(Box::from_raw(self.0)) };
    }
}

/// One transfer of the multi handle. It owns all that curl points to.
/// The order of the fields is the order they are dropped in: the handle
/// goes first, then what it points to.
struct Transfer {
    id: u64,
    url: String,
    done: Sender<Ev>,
    easy: Easy,
    keep: Option<Keep>,
    sink: Sink<'static>,
    _io: IoBox,
}

// SAFETY: a transfer moves to the shared thread once and stays there; the
// easy handle and the pointers are used by one thread at a time.
unsafe impl Send for Transfer {}

impl Transfer {
    fn new(lib: &'static sys::Curl, req: &Wire, id: u64, tx: Sender<Ev>, cancel: Arc<AtomicBool>) -> Result<Box<Transfer>, Error> {
        let easy = Easy::new(lib)?;
        let io = IoBox(Box::into_raw(Box::new(QueueIo { tx: tx.clone(), cancel })));
        // SAFETY: the `QueueIo` lives until the transfer is dropped.
        let sink = Sink { io: unsafe { &mut *io.0 }, easy: easy.h, lib, lines: Vec::new(), head_sent: false, decoded: req.decode, sent: 0, error: None, check_addr: req.check_addr };
        let mut t = Box::new(Transfer { id, url: req.url.to_string(), done: tx, easy, keep: None, sink, _io: io });
        // SAFETY: the sink is in the box, which does not move; the id goes
        // into the handle as a pointer-sized number.
        unsafe {
            t.keep = Some(prepare(lib, t.easy.h, req, (&raw mut t.sink).cast())?);
            (lib.curl_easy_setopt)(t.easy.h, CURLOPT_PRIVATE, id as usize as *mut c_void);
        }
        Ok(t)
    }

    /// Tells the waiting thread how the transfer ended.
    fn end(mut self: Box<Self>, rc: c_int) {
        let errbuf = self.keep.as_ref().map(|k| k.errbuf.to_vec()).unwrap_or_else(|| vec![0]);
        let url = std::mem::take(&mut self.url);
        let r = self.sink.finish(rc, &errbuf, &url);
        let _ = self.done.send(Ev::Done(r));
    }
}

enum Cmd {
    Add(Box<Transfer>),
    /// Stop a transfer; nobody waits for it any more.
    Cancel(u64),
}

/// The multi handle and the thread that drives it.
struct Multi {
    m: &'static sys::CurlMulti,
    /// The `CURLM*`. Only `curl_multi_wakeup` may be called with it from
    /// other threads.
    handle: usize,
    tx: Mutex<Sender<Cmd>>,
    next_id: AtomicU64,
}

impl Multi {
    /// The multi handle and its thread, or None when this libcurl has no
    /// multi interface we can use (or no thread can start).
    fn start(lib: &'static sys::Curl) -> Option<Multi> {
        let m = sys::CurlMulti::get().ok()?;
        // SAFETY: curl is initialized (`sys::lib`); each option is a long.
        let handle = unsafe {
            let h = (m.curl_multi_init)();
            if h.is_null() {
                return None;
            }
            (m.curl_multi_setopt)(h, CURLMOPT_PIPELINING, CURLPIPE_MULTIPLEX);
            (m.curl_multi_setopt)(h, CURLMOPT_MAX_HOST_CONNECTIONS, HOST_CONNECTIONS);
            (m.curl_multi_setopt)(h, CURLMOPT_MAXCONNECTS, KEPT_CONNECTIONS);
            h as usize
        };
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name("rf-http-curl".into()).spawn(move || drive(lib, m, handle as *mut c_void, &rx));
        if spawned.is_err() {
            // SAFETY: the handle is ours and has no transfers.
            unsafe { (m.curl_multi_cleanup)(handle as *mut c_void) };
            return None;
        }
        Some(Multi { m, handle, tx: Mutex::new(tx), next_id: AtomicU64::new(1) })
    }

    fn send(&self, cmd: Cmd) -> Result<(), Error> {
        let sent = self.tx.lock().unwrap_or_else(|e| e.into_inner()).send(cmd);
        // SAFETY: curl_multi_wakeup may be called from any thread; the
        // handle lives as long as the process.
        unsafe { (self.m.curl_multi_wakeup)(self.handle as *mut c_void) };
        sent.map_err(|_| Error::Io("the transfer thread ended".into()))
    }

    fn exchange(&self, lib: &'static sys::Curl, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        if io.cancelled() {
            return Err(Error::Cancelled);
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.send(Cmd::Add(Transfer::new(lib, req, id, tx, cancel.clone())?))?;
        let mut stop = Stop { multi: self, id, cancel: &cancel, over: false };
        let r = wait(req, io, &rx);
        // an error of ours (cancel, a time limit, the caller's `Io`): the
        // transfer still runs and must stop
        stop.over = matches!(r, Wait::Done(_));
        match r {
            Wait::Done(r) | Wait::Left(r) => r,
        }
    }
}

/// How the wait for a transfer ended.
enum Wait {
    /// The transfer ended.
    Done(Result<(), Error>),
    /// The waiting thread leaves early; the transfer may still run.
    Left(Result<(), Error>),
}

/// Hands what the transfer sends to `io` until the transfer ends.
fn wait(req: &Wire, io: &mut dyn Io, rx: &Receiver<Ev>) -> Wait {
    /// One piece: `Some` with the result when the transfer ended.
    fn step(io: &mut dyn Io, ev: Ev) -> Result<Option<Result<(), Error>>, Error> {
        match ev {
            Ev::Head(h) => io.head(h)?,
            Ev::Data(d) => io.data(&d)?,
            Ev::Sent(n) => io.sent(n),
            Ev::Addr(ip, answer) => {
                let r = io.check_addr(ip);
                let _ = answer.send(r.is_ok());
                r?;
            }
            Ev::Done(r) => return Ok(Some(r)),
        }
        Ok(None)
    }
    loop {
        if io.cancelled() {
            return Wait::Left(Err(Error::Cancelled));
        }
        if let Err(e) = time_left(req.deadline) {
            return Wait::Left(Err(e));
        }
        match rx.recv_timeout(POLL) {
            Ok(ev) => match step(io, ev) {
                Ok(Some(r)) => return Wait::Done(r),
                Ok(None) => {}
                Err(e) => return Wait::Left(Err(e)),
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Wait::Done(Err(Error::Io("the transfer thread ended".into()))),
        }
    }
}

/// Stops the transfer when the waiting thread leaves before its end.
struct Stop<'a> {
    multi: &'a Multi,
    id: u64,
    cancel: &'a AtomicBool,
    over: bool,
}

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        if !self.over {
            self.cancel.store(true, Ordering::Relaxed);
            let _ = self.multi.send(Cmd::Cancel(self.id));
        }
    }
}

/// The shared thread: takes new transfers, lets curl work, and reports
/// the transfers that ended. It never returns while the process lives
/// (the sender is in a static).
fn drive(lib: &'static sys::Curl, m: &'static sys::CurlMulti, handle: *mut c_void, rx: &Receiver<Cmd>) {
    let mut live: HashMap<u64, Box<Transfer>> = HashMap::new();
    loop {
        // new work; with no transfer, sleep here until some comes
        loop {
            let cmd = if live.is_empty() {
                match rx.recv() {
                    Ok(cmd) => cmd,
                    Err(_) => return,
                }
            } else {
                match rx.try_recv() {
                    Ok(cmd) => cmd,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            };
            match cmd {
                Cmd::Add(t) => {
                    // SAFETY: a live easy handle that is in no multi handle.
                    let rc = unsafe { (m.curl_multi_add_handle)(handle, t.easy.h) };
                    if rc == CURLM_OK {
                        live.insert(t.id, t);
                    } else {
                        let _ = t.done.send(Ev::Done(Err(Error::Io(format!("curl_multi_add_handle failed ({rc})")))));
                    }
                }
                Cmd::Cancel(id) => {
                    if let Some(t) = live.remove(&id) {
                        // SAFETY: the handle is in this multi handle.
                        unsafe { (m.curl_multi_remove_handle)(handle, t.easy.h) };
                    }
                }
            }
        }
        let mut running: c_int = 0;
        // SAFETY: our multi handle, used only on this thread.
        unsafe { (m.curl_multi_perform)(handle, &raw mut running) };
        loop {
            let mut left: c_int = 0;
            // SAFETY: the message is valid until the next call into the
            // multi handle; we copy what we need at once.
            let (kind, easy, rc) = unsafe {
                let msg = (m.curl_multi_info_read)(handle, &raw mut left);
                if msg.is_null() {
                    break;
                }
                ((*msg).msg, (*msg).easy, (*msg).data.result)
            };
            if kind != CURLMSG_DONE {
                continue;
            }
            let mut id: *mut c_char = std::ptr::null_mut();
            // SAFETY: PRIVATE gives back the pointer-sized id we set.
            unsafe { (lib.curl_easy_getinfo)(easy, CURLINFO_PRIVATE, &raw mut id) };
            if let Some(t) = live.remove(&(id as usize as u64)) {
                // SAFETY: the handle is in this multi handle.
                unsafe { (m.curl_multi_remove_handle)(handle, easy) };
                t.end(rc);
            }
        }
        if !live.is_empty() {
            // SAFETY: our multi handle; no extra file descriptors. It
            // returns when a socket is ready, when a transfer's timer is
            // due, or on `curl_multi_wakeup`. The time limit is only a
            // net below these (and only while transfers run).
            unsafe { (m.curl_multi_poll)(handle, std::ptr::null_mut(), 0, 200, std::ptr::null_mut()) };
        }
    }
}
