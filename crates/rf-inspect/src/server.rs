//! The socket server of an app: clients connect, the UI thread answers.
//!
//! Threads: one accepts connections; each connection has a thread that
//! reads lines and one that writes them. They only move text. Every
//! request is answered on the UI thread by [`Server::serve`], which the
//! app's loop calls once per turn; a waiting request wakes the loop
//! ([`Server::set_waker`]). While no client talks, a turn costs one
//! atomic load ([`Server::has_work`]).

use crate::agent::{Agent, Error, Outcome, Versions, Wait};
use crate::endpoint::{self, Address, Endpoint, Stream};
use renderfi::Ui;
use rf_util::Json;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How a server starts.
#[derive(Clone, Debug, Default)]
pub struct ServerOptions {
    /// The app's name in the endpoint file (default: the binary's name).
    pub app: String,
    /// The mode's name in the endpoint file.
    pub mode: String,
    /// The inspection folder (default: [`endpoint::dir`]).
    pub dir: Option<PathBuf>,
    /// Listen on TCP (127.0.0.1, a free port) instead of a Unix socket.
    /// Always so on Windows.
    pub tcp: bool,
}

/// The longest request line. A longer one ends the connection: a client
/// must not make the app hold as much memory as it likes to send.
const MAX_LINE: usize = 8 << 20;
/// The longest first line: `Inspector.attach` with the token is short.
const MAX_FIRST_LINE: usize = 4096;
/// How long a new connection has to show the token.
const ATTACH_TIME: Duration = Duration::from_secs(5);
/// The most lines a connection may send before the app saw its token. A
/// good client sends one (`Inspector.attach`) and a few requests right
/// behind it. More than this ends the connection: a client without the
/// token must not fill the app's queue.
const MAX_LINES_BEFORE_ATTACH: usize = 16;
/// The most connections at one time (each has two threads).
const MAX_CONNECTIONS: usize = 16;

/// True when two strings are equal. The time it takes does not tell how
/// many characters at the start are the same (a client that guesses the
/// token cannot find it piece by piece).
fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// What the socket threads hand to the UI thread.
enum Incoming {
    /// A new connection, and the flag its reader looks at: set once the
    /// client showed the token.
    Open(u64, Sender<String>, Arc<AtomicBool>),
    Line(u64, String),
    Closed(u64),
}

struct Shared {
    queue: Mutex<VecDeque<Incoming>>,
    /// Something is in the queue.
    pending: AtomicBool,
    waker: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    stop: AtomicBool,
    next_conn: AtomicU64,
    /// Connections that are open now.
    open: AtomicU64,
}

impl Shared {
    fn push(&self, item: Incoming) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(item);
        self.pending.store(true, Ordering::Release);
        if let Some(wake) = &*self.waker.lock().unwrap_or_else(|e| e.into_inner()) {
            wake();
        }
    }
}

/// One client.
struct Conn {
    out: Sender<String>,
    attached: bool,
    /// Tells the reader thread that the client is attached.
    attached_flag: Arc<AtomicBool>,
    dom: bool,
    css: bool,
    /// Log.entryAdded events.
    log: bool,
    /// The versions this client was last told about.
    seen: Versions,
}

/// The inspection server of one app. Dropping it closes the socket and
/// removes the endpoint file.
pub struct Server {
    shared: Arc<Shared>,
    endpoint: Endpoint,
    conns: HashMap<u64, Conn>,
    /// Waits of `Renderfi.waitFor`: (connection, request id, wait).
    waits: Vec<(u64, Json, Wait)>,
    /// An answer held back until the queued input went through the app.
    held: Option<(u64, Json, Json)>,
}

/// 128 random bits as hex. The standard library's hash keys come from the
/// system's random source; hashing with fresh keys gives numbers nobody
/// outside the process can guess.
fn token() -> String {
    let word = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt ^ std::process::id() as u64);
        h.finish()
    };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    format!("{:016x}{:016x}", word(nanos), word(nanos.rotate_left(32)))
}

enum Listener {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
    Tcp(std::net::TcpListener),
}

impl Listener {
    fn accept(&self) -> io::Result<Stream> {
        match self {
            #[cfg(unix)]
            Listener::Unix(l) => l.accept().map(|(s, _)| Stream::Unix(s)),
            // only this computer: the listener is bound to 127.0.0.1, and
            // a peer from anywhere else is refused all the same
            Listener::Tcp(l) => l.accept().and_then(|(s, peer)| if peer.ip().is_loopback() { Ok(Stream::Tcp(s)) } else { Err(io::Error::other("not a local client")) }),
        }
    }
}

impl Server {
    /// Open the socket, write the endpoint file and start listening.
    pub fn start(options: ServerOptions) -> io::Result<Server> {
        let dir = options.dir.clone().unwrap_or_else(endpoint::dir);
        endpoint::make_dir(&dir)?;
        endpoint::check_dir(&dir)?;
        let pid = std::process::id();
        // a Unix socket in the folder; TCP on the loopback interface when
        // asked for, on Windows, or when the socket cannot be made (the
        // folder's path is longer than a socket address can hold)
        #[cfg(unix)]
        let unix = (!options.tcp)
            .then(|| {
                let path = dir.join(format!("{pid}.sock"));
                let _ = std::fs::remove_file(&path); // of a dead process with the same id
                std::os::unix::net::UnixListener::bind(&path).ok().map(|l| (Listener::Unix(l), Address::Unix(path)))
            })
            .flatten();
        #[cfg(not(unix))]
        let unix = None;
        let (listener, address) = match unix {
            Some(found) => found,
            None => {
                let l = std::net::TcpListener::bind("127.0.0.1:0")?;
                let a = l.local_addr()?;
                (Listener::Tcp(l), Address::Tcp(a))
            }
        };
        let app = if options.app.is_empty() { std::env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_else(|| "app".into()) } else { options.app.clone() };
        let endpoint = Endpoint { pid, app, mode: options.mode.clone(), address, token: token(), file: dir.join(format!("{pid}.json")) };
        endpoint.write()?;
        // the protocol is on: the app's log lines are kept for tools
        crate::logs::capture();
        let shared = Arc::new(Shared { queue: Mutex::default(), pending: AtomicBool::new(false), waker: Mutex::new(None), stop: AtomicBool::new(false), next_conn: AtomicU64::new(1), open: AtomicU64::new(0) });
        let for_thread = shared.clone();
        std::thread::Builder::new().name("rf-inspect".into()).spawn(move || accept_loop(listener, for_thread))?;
        Ok(Server { shared, endpoint, conns: HashMap::new(), waits: Vec::new(), held: None })
    }

    /// Where the server listens (what the endpoint file says).
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Call `wake` (from a socket thread) when a request waits: it should
    /// make the app's loop turn, as a platform waker does.
    pub fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(wake));
    }

    /// True when [`Server::serve`] has something to do. One atomic load
    /// while no client talks.
    pub fn has_work(&self) -> bool {
        self.shared.pending.load(Ordering::Acquire) || self.held.is_some() || !self.waits.is_empty()
    }

    /// How long the app's loop may sleep for the server: a short time
    /// while a client waits for something, `None` otherwise (a new request
    /// wakes the loop).
    pub fn timeout(&self) -> Option<Duration> {
        (self.held.is_some() || !self.waits.is_empty()).then_some(Duration::from_millis(8))
    }

    /// How many clients are attached.
    pub fn clients(&self) -> usize {
        self.conns.values().filter(|c| c.attached).count()
    }

    fn send(&self, conn: u64, message: Json) {
        if let Some(c) = self.conns.get(&conn) {
            let _ = c.out.send(message.to_string());
        }
    }

    fn answer(&self, conn: u64, id: Json, result: Result<Json, Error>) {
        let message = match result {
            Ok(r) => Json::obj([("id", id), ("result", r)]),
            Err(e) => Json::obj([("id", id), ("error", Json::obj([("code", (e.code as i64).into()), ("message", e.message.into())]))]),
        };
        self.send(conn, message);
    }

    /// Answer what the clients asked, on the UI thread. Call it once per
    /// turn of the app's loop, after the app handled its input. Requests
    /// are answered in order. When one queues input for the app
    /// ([`Agent::take_inputs`]), serving stops there: feed the input
    /// through the app, and the next call goes on (so a client's next
    /// request sees what its click did). Returns true when the UI may have
    /// changed (the loop should look at `needs_render`).
    pub fn serve(&mut self, agent: &mut Agent, ui: &mut Ui) -> bool {
        if !self.has_work() && self.conns.is_empty() {
            return false;
        }
        let mut worked = false;
        // the answer that waited for the app to take the input
        if !agent.has_inputs()
            && let Some((conn, id, result)) = self.held.take()
        {
            self.answer(conn, id, Ok(result));
            worked = true;
        }
        // waits that hold now, or ran out of time
        let waits = std::mem::take(&mut self.waits);
        for (conn, id, wait) in waits {
            match agent.check_wait(ui, &wait) {
                Some(result) => self.answer(conn, id, result),
                None => self.waits.push((conn, id, wait)),
            }
        }
        while self.held.is_none() {
            let item = {
                let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                let item = q.pop_front();
                if q.is_empty() {
                    self.shared.pending.store(false, Ordering::Release);
                }
                item
            };
            let Some(item) = item else { break };
            worked = true;
            match item {
                Incoming::Open(conn, out, attached_flag) => {
                    self.conns.insert(conn, Conn { out, attached: false, attached_flag, dom: false, css: false, log: false, seen: agent.versions(ui) });
                }
                Incoming::Closed(conn) => {
                    self.conns.remove(&conn);
                    self.waits.retain(|w| w.0 != conn);
                }
                Incoming::Line(conn, line) => self.request(agent, ui, conn, &line),
            }
        }
        self.events(agent, ui);
        worked
    }

    /// One request line of a client.
    fn request(&mut self, agent: &mut Agent, ui: &mut Ui, conn: u64, line: &str) {
        let parsed = Json::parse(line);
        let Some(c) = self.conns.get_mut(&conn) else { return };
        if !c.attached {
            // Nothing is answered before the token was shown: the first
            // line must be `Inspector.attach` with the right token. Anything
            // else (a wrong token, another method, text that is no JSON,
            // such as a request a web page sends to this port) gets one
            // error and the connection ends.
            let shown = parsed.as_ref().ok().filter(|m| m.get("method").as_str() == Some("Inspector.attach")).and_then(|m| m.get("params").get("token").as_str());
            if !shown.is_some_and(|t| same_secret(t, &self.endpoint.token)) {
                let id = parsed.as_ref().map_or(Json::Null, |m| m.get("id").clone());
                self.answer(conn, id, Err(Error { code: -32001, message: "not attached: call Inspector.attach with the token of the endpoint file first".into() }));
                self.conns.remove(&conn); // (dropping the sender ends the writer, which closes the socket)
                return;
            }
            c.attached = true;
            c.attached_flag.store(true, Ordering::Release);
        }
        let message = match parsed {
            Ok(m) => m,
            Err(e) => return self.answer(conn, Json::Null, Err(Error { code: -32700, message: e })),
        };
        let id = message.get("id").clone();
        let Some(method) = message.get("method").as_str() else {
            return self.answer(conn, id, Err(Error { code: -32600, message: "a request needs a \"method\"".into() }));
        };
        let params = message.get("params");
        let Some(c) = self.conns.get_mut(&conn) else { return };
        match method {
            "DOM.enable" => c.dom = true,
            "DOM.disable" => c.dom = false,
            "CSS.enable" => c.css = true,
            "CSS.disable" => c.css = false,
            "Log.enable" => c.log = true,
            "Log.disable" => c.log = false,
            _ => {}
        }
        match agent.dispatch(ui, method, params) {
            Ok(Outcome::Done(result)) => self.answer(conn, id, Ok(result)),
            Ok(Outcome::AfterInput(result)) => self.held = Some((conn, id, result)),
            Ok(Outcome::Wait(wait)) => self.waits.push((conn, id, wait)),
            Err(e) => self.answer(conn, id, Err(e)),
        }
    }

    /// Tell the clients what changed since they were last told.
    fn events(&mut self, agent: &Agent, ui: &Ui) {
        let now = agent.versions(ui);
        let mut out = Vec::new();
        for (&conn, c) in self.conns.iter_mut().filter(|(_, c)| c.attached && c.seen != now) {
            let event = |name: &str, params: Json| Json::obj([("method", name.into()), ("params", params)]);
            if c.dom && c.seen.tree != now.tree {
                out.push((conn, event("DOM.documentUpdated", Json::obj::<&str>([]))));
            } else if c.dom && c.seen.props != now.props {
                out.push((conn, event("DOM.attributesChanged", Json::obj::<&str>([]))));
            }
            if c.css && c.seen.style != now.style {
                out.push((conn, event("CSS.styleSheetChanged", Json::obj::<&str>([]))));
            }
            if c.log && c.seen.log != now.log {
                // (at most 200 lines per turn: a client that is far behind asks Log.getEntries)
                let new = crate::logs::entries(c.seen.log, rf_util::log::Level::Debug, "");
                for e in new.iter().skip(new.len().saturating_sub(200)) {
                    out.push((conn, event("Log.entryAdded", crate::logs::entry_json(e))));
                }
            }
            if c.seen.pick != now.pick {
                let mut picked = Json::obj([("nodeId", Json::Int(agent.picked().map_or(0, |n| n.0 as i64)))]);
                if let Some(part) = agent.picked_part() {
                    picked.set("partId", part);
                }
                out.push((conn, event("Overlay.inspectNodeRequested", picked)));
            }
            c.seen = now;
        }
        for (conn, message) in out {
            self.send(conn, message);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        // wake the accepting thread so that it sees the stop
        let _ = self.endpoint.open();
        let _ = std::fs::remove_file(&self.endpoint.file);
        if let Address::Unix(path) = &self.endpoint.address {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Accept clients until the server stops.
fn accept_loop(listener: Listener, shared: Arc<Shared>) {
    loop {
        let stream = listener.accept();
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        let Ok(stream) = stream else {
            std::thread::sleep(Duration::from_millis(50)); // (out of file handles: try again later)
            continue;
        };
        if shared.open.load(Ordering::Acquire) >= MAX_CONNECTIONS as u64 {
            stream.shutdown(); // too many at once: this one has to come back later
            continue;
        }
        let Ok(read_half) = stream.try_clone() else { continue };
        let conn = shared.next_conn.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel::<String>();
        let attached = Arc::new(AtomicBool::new(false));
        shared.open.fetch_add(1, Ordering::AcqRel);
        shared.push(Incoming::Open(conn, tx, attached.clone()));
        // the writer: ends when the server drops the connection's sender
        let mut write_half = stream;
        let _ = std::thread::Builder::new().name("rf-inspect-write".into()).spawn(move || {
            for line in rx {
                if writeln!(write_half, "{line}").and_then(|_| write_half.flush()).is_err() {
                    break;
                }
            }
            write_half.shutdown();
        });
        let for_reader = shared.clone();
        let _ = std::thread::Builder::new().name("rf-inspect-read".into()).spawn(move || {
            read_lines(read_half, conn, &attached, &for_reader);
            for_reader.open.fetch_sub(1, Ordering::AcqRel);
            for_reader.push(Incoming::Closed(conn));
        });
    }
}

/// Read the request lines of one connection until it ends. A line that is
/// too long ends it, and so does a client that does not show the token in
/// time.
fn read_lines(stream: Stream, conn: u64, attached: &AtomicBool, shared: &Shared) {
    let started = std::time::Instant::now();
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let closer = stream.try_clone();
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    let mut before_attach = 0;
    loop {
        let is_attached = attached.load(Ordering::Acquire);
        let max = if is_attached { MAX_LINE } else { MAX_FIRST_LINE };
        // (one byte more than allowed tells a full line from a long one)
        let mut limited = io::Read::take(&mut reader, (max + 1 - line.len().min(max)) as u64);
        match limited.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) if line.ends_with(b"\n") => {
                let text = String::from_utf8_lossy(&line);
                if !text.trim().is_empty() {
                    if !is_attached {
                        before_attach += 1;
                        if before_attach > MAX_LINES_BEFORE_ATTACH {
                            break;
                        }
                    }
                    shared.push(Incoming::Line(conn, text.trim_end().to_string()));
                }
                line.clear();
            }
            Ok(_) if line.len() > max => break, // a line without end
            Ok(_) => {}                           // a part of a line: read on
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
            Err(_) => break,
        }
        if !attached.load(Ordering::Acquire) && started.elapsed() > ATTACH_TIME {
            break; // connected, but never showed the token
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
    }
    if let Ok(s) = closer {
        s.shutdown();
    }
}
