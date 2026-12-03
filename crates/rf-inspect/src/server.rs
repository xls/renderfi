//! The socket server of an app: clients connect, the UI thread answers.
//!
//! Threads: one accepts connections; each connection has a thread that
//! reads lines and one that writes them. They only move text. Every
//! request is answered on the UI thread by [`Server::serve`], which the
//! app's loop calls once per turn; a waiting request wakes the loop
//! ([`Server::set_waker`]). While no client talks, a turn costs one
//! atomic load ([`Server::has_work`]).
//!
//! A second listener is for tools on another computer (an app on a phone,
//! the tools on the desktop): [`ServerOptions::remote`]. It is TCP on one
//! address of the device, and a client attaches there with a proof of the
//! pairing code the app shows ([`crate::pair`]), never with the token of
//! the endpoint file. It is only in the program in debug builds and with
//! the feature `remote` ([`REMOTE_BUILT`]).
//!
//! The other way round, the app dials a desktop tool that listens
//! ([`ServerOptions::connect`], `RF_INSPECT=connect`): one thread dials,
//! and the connection is served as one of the remote listener's, with the
//! desktop tool's key in place of the pairing code. When it ends, the
//! thread dials again, with a wait that grows while the tries fail.

#[cfg(any(debug_assertions, feature = "remote"))]
#[path = "remote.rs"]
mod remote;

use crate::agent::{Agent, Error, Outcome, Versions, Wait};
use crate::endpoint::{self, Address, Endpoint, Stream};
use renderfi::Ui;
use rf_util::Json;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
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
    /// Also listen for tools on another computer, which attach with the
    /// pairing code. Nothing listens there when the build has no remote
    /// listener ([`REMOTE_BUILT`]).
    pub remote: Option<Remote>,
    /// Dial a desktop tool that listens (`rf-inspect-ui --listen`) and
    /// serve the protocol over that connection. Nothing is dialed when
    /// the build has no remote listener ([`REMOTE_BUILT`]).
    pub connect: Option<Connect>,
    /// No local socket and no endpoint file: only the remote listener (or
    /// the connection that the app dials).
    pub no_local: bool,
}

/// The desktop tool that the app dials ([`ServerOptions::connect`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connect {
    /// `host:port` of the desktop tool (`RF_INSPECT_HOST`). Without a port:
    /// [`crate::pair::LISTEN_PORT`]. Only an address of this device or of
    /// the local network is dialed.
    pub host: String,
    /// The key that the desktop tool printed (`RF_INSPECT_KEY`). It is
    /// never sent: both sides prove that they know it.
    pub key: String,
}

/// The connection that the app dials, as an app shows it
/// ([`Server::dialing`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialing {
    /// What it dials (`RF_INSPECT_HOST`).
    pub host: String,
    /// A desktop tool proved the key, and the connection is open.
    pub connected: bool,
    /// Why the last try failed, in plain words. The app dials again.
    pub error: Option<String>,
}

/// Where the remote listener listens: one address of this device, never
/// all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remote {
    /// `127.0.0.1`: only a port forwarded over USB (`adb forward`,
    /// `iproxy`) reaches it. An address of the Wi-Fi: the local network
    /// does ([`Remote::lan_address`]).
    pub bind: std::net::IpAddr,
    /// The TCP port ([`crate::pair::REMOTE_PORT`] by default; 0: a free one).
    pub port: u16,
}

impl Remote {
    /// For a forwarded USB port: the loopback address.
    pub fn usb(port: u16) -> Remote {
        Remote { bind: std::net::Ipv4Addr::LOCALHOST.into(), port }
    }

    /// The address of this device on the local network: the one its
    /// default route uses. No packet is sent to find it. `None`: the
    /// device has no network.
    pub fn lan_address() -> Option<std::net::IpAddr> {
        crate::pair::lan_address()
    }
}

/// True when this build has the remote listener: a debug build, or the
/// feature `remote` (rf-app: `remote-inspect`). In any other build
/// [`ServerOptions::remote`] opens nothing, whatever the environment and
/// the app's code say.
pub const REMOTE_BUILT: bool = cfg!(any(debug_assertions, feature = "remote"));

/// The remote listener as an app shows it: where it listens and the code
/// a new client needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pairing {
    pub address: std::net::SocketAddr,
    /// The pairing code now (six digits). It changes after each pairing
    /// and after five wrong tries.
    pub code: String,
    /// Remote clients that are attached now.
    pub clients: usize,
    /// Pairing is locked for this long (too many wrong codes).
    pub locked: Option<Duration>,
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
/// The profiler stream sends nothing more to a connection while this many
/// bytes wait for its socket: the packets wait in the subscriber's ring.
const HIGH_WATER: usize = 256 << 10;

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
    /// client showed the token. And the bytes that wait for its socket,
    /// and whether it came in on the remote listener.
    Open(u64, Sender<String>, Arc<AtomicBool>, Arc<AtomicUsize>, Kind),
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
        self.wake();
    }

    /// Make the app's loop turn.
    fn wake(&self) {
        if let Some(wake) = &*self.waker.lock().unwrap_or_else(|e| e.into_inner()) {
            wake();
        }
    }
}

/// Where a connection came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The local socket: the client shows the token of the endpoint file.
    Local,
    /// The remote listener: the client proves the pairing code.
    #[cfg_attr(not(any(debug_assertions, feature = "remote")), allow(dead_code))]
    Listener,
    /// The app dialed a desktop tool: it proves the key.
    #[cfg_attr(not(any(debug_assertions, feature = "remote")), allow(dead_code))]
    Dialed,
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
    /// Bytes handed to the writer thread that are not on the socket yet.
    queued: Arc<AtomicUsize>,
    /// The profiler stream of this client (`Profiler.enable`).
    profile: Option<Box<ProfileSub>>,
    /// It came in on the remote listener (it attaches with the pairing
    /// code) or the app dialed it (it attaches with the key).
    remote: bool,
    /// The app dialed it ([`ServerOptions::connect`]).
    dialed: bool,
    /// Its pairing, between `Inspector.pair` and the proof.
    #[cfg(any(debug_assertions, feature = "remote"))]
    pending: Option<crate::pair::Pending>,
}

impl Conn {
    /// Hand a line to the writer thread.
    fn send(&self, line: String) {
        self.queued.fetch_add(line.len(), Ordering::AcqRel);
        let _ = self.out.send(line);
    }
}

/// One subscriber of the profiler stream. It reads the trace rings with
/// cursors of its own and keeps tracing on while it lives.
struct ProfileSub {
    sender: rf_trace::stream::Sender,
    _hold: rf_trace::Hold,
    /// The shortest time between two events.
    interval: Duration,
    /// The most bytes of packets that wait in `ring`.
    buffer: usize,
    zones: bool,
    min_zone_micros: u64,
    /// The id of the first name this client does not have yet.
    next_name: u32,
    /// The packet that is being gathered, and its records.
    pending: Vec<u8>,
    pending_records: usize,
    /// Packets that wait for the connection, oldest first, with their records.
    ring: VecDeque<(Vec<u8>, usize)>,
    ring_bytes: usize,
    /// Records in packets that the ring dropped since the last event.
    dropped: u64,
    seq: u64,
    flushed: Option<renderfi::time::Instant>,
    /// The last poll found no new record.
    idle: bool,
}

impl ProfileSub {
    fn new(params: &Json) -> ProfileSub {
        let number = |key: &str, default: u64, min: u64, max: u64| params.get(key).as_u64().unwrap_or(default).clamp(min, max);
        let zones = params.get("zones").as_bool().unwrap_or(true);
        let min_zone_micros = number("minZoneMicros", 0, 0, 60_000_000);
        let mut sender = rf_trace::stream::Sender::new();
        sender.set_zones(zones);
        sender.set_min_zone_ns(min_zone_micros * 1000);
        ProfileSub {
            sender,
            _hold: rf_trace::hold(),
            interval: Duration::from_millis(number("interval", 100, 16, 5000)),
            buffer: number("buffer", 4 << 20, 64 << 10, 64 << 20) as usize,
            zones,
            min_zone_micros,
            next_name: 1,
            pending: Vec::new(),
            pending_records: 0,
            ring: VecDeque::new(),
            ring_bytes: 0,
            dropped: 0,
            seq: 0,
            flushed: None,
            idle: false,
        }
    }

    /// The settings in use (the answer of `Profiler.enable`).
    fn settings(&self) -> Json {
        Json::obj([("enabled", true.into()), ("interval", (self.interval.as_millis() as u64).into()), ("zones", self.zones.into()), ("minZoneMicros", self.min_zone_micros.into()), ("buffer", (self.buffer as u64).into())])
    }

    /// Gather the new records. When the interval is over, the packet goes
    /// into the ring; a full ring drops its oldest packets.
    fn gather(&mut self, now: renderfi::time::Instant) {
        let records = self.sender.poll(&mut self.pending);
        self.pending_records += records;
        self.idle = records == 0;
        if self.pending.is_empty() || self.flushed.is_some_and(|t| now.duration_since(t) < self.interval) {
            return;
        }
        self.flushed = Some(now);
        let packet = std::mem::take(&mut self.pending);
        while self.ring_bytes + packet.len() > self.buffer
            && let Some((old, records)) = self.ring.pop_front()
        {
            self.ring_bytes -= old.len();
            self.dropped += records as u64;
        }
        self.ring_bytes += packet.len();
        self.ring.push_back((packet, std::mem::take(&mut self.pending_records)));
    }

    /// The oldest packet as a `Profiler.data` event, with the names the
    /// client does not have yet.
    fn next_event(&mut self) -> Option<Json> {
        let (packet, records) = self.ring.pop_front()?;
        self.ring_bytes -= packet.len();
        self.seq += 1;
        let names = rf_trace::stream::names_from(self.next_name);
        let first = self.next_name;
        self.next_name += names.len() as u32;
        let params = Json::obj([
            ("seq", self.seq.into()),
            ("firstName", u64::from(first).into()),
            ("names", Json::arr(names)),
            ("records", (records as u64).into()),
            ("dropped", std::mem::take(&mut self.dropped).into()),
            ("data", crate::base64(&packet).into()),
        ]);
        Some(Json::obj([("method", "Profiler.data".into()), ("params", params)]))
    }

    /// Something waits to be sent, or records still come.
    fn busy(&self) -> bool {
        !self.idle || !self.pending.is_empty() || !self.ring.is_empty()
    }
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
    /// How many connections have a profiler stream.
    profiling: usize,
    /// How often the trace rings were polled for subscribers.
    profile_polls: u64,
    /// The remote listener, when it is on.
    #[cfg(any(debug_assertions, feature = "remote"))]
    remote: Option<remote::Side>,
    /// The connection that the app dials, when it is on.
    #[cfg(any(debug_assertions, feature = "remote"))]
    dial: Option<remote::Dial>,
    /// Why the remote listener (or the dialing) that was asked for is not there.
    remote_error: Option<String>,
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
    let nanos = rf_util::time::unix_time().as_nanos() as u64;
    format!("{:016x}{:016x}", word(nanos), word(nanos.rotate_left(32)))
}

enum Listener {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
    Tcp(std::net::TcpListener),
    /// The remote listener, and whether it is on the local network (not
    /// on the loopback address).
    #[cfg(any(debug_assertions, feature = "remote"))]
    Remote(std::net::TcpListener, bool),
}

impl Listener {
    fn accept(&self) -> io::Result<Stream> {
        match self {
            #[cfg(unix)]
            Listener::Unix(l) => l.accept().map(|(s, _)| Stream::Unix(s)),
            // only this computer: the listener is bound to 127.0.0.1, and
            // a peer from anywhere else is refused all the same
            Listener::Tcp(l) => l.accept().and_then(|(s, peer)| if peer.ip().is_loopback() { Ok(Stream::Tcp(s)) } else { Err(io::Error::other("not a local client")) }),
            #[cfg(any(debug_assertions, feature = "remote"))]
            Listener::Remote(l, lan) => remote::accept(l, *lan),
        }
    }

    /// Where its connections come from.
    fn kind(&self) -> Kind {
        match self {
            #[cfg(any(debug_assertions, feature = "remote"))]
            Listener::Remote(..) => Kind::Listener,
            _ => Kind::Local,
        }
    }
}

impl Server {
    /// Open the socket, write the endpoint file and start listening.
    ///
    /// With [`ServerOptions::remote`] the remote listener starts too
    /// ([`Server::pairing`]). When it cannot (the port is taken), the
    /// server still starts with its local socket, and
    /// [`Server::remote_error`] says why. When the local socket cannot be
    /// made (a phone has no folder for it) or is not wanted
    /// ([`ServerOptions::no_local`]), the remote listener alone is enough.
    pub fn start(options: ServerOptions) -> io::Result<Server> {
        let pid = std::process::id();
        let app = if options.app.is_empty() { std::env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_else(|| "app".into()) } else { options.app.clone() };
        let mut listeners = Vec::new();
        let mut remote_error = None;
        #[cfg(any(debug_assertions, feature = "remote"))]
        let remote = match options.remote.as_ref().map(remote::listen) {
            Some(Ok((side, listener))) => {
                listeners.push(listener);
                Some(side)
            }
            Some(Err(e)) => {
                remote_error = Some(e.to_string());
                None
            }
            None => None,
        };
        #[cfg(any(debug_assertions, feature = "remote"))]
        let remote_address = remote.as_ref().map(|r| r.address);
        #[cfg(not(any(debug_assertions, feature = "remote")))]
        let remote_address: Option<std::net::SocketAddr> = None;
        if (options.remote.is_some() || options.connect.is_some()) && !REMOTE_BUILT {
            remote_error = Some("this build has no remote inspection (a release build without the feature remote-inspect)".into());
        }
        let shared = Arc::new(Shared { queue: Mutex::default(), pending: AtomicBool::new(false), waker: Mutex::new(None), stop: AtomicBool::new(false), next_conn: AtomicU64::new(1), open: AtomicU64::new(0) });
        #[cfg(any(debug_assertions, feature = "remote"))]
        let dial = match options.connect.as_ref().map(|c| remote::start_dial(c, &shared)) {
            Some(Ok(dial)) => Some(dial),
            Some(Err(why)) => {
                remote_error = Some(why);
                None
            }
            None => None,
        };
        #[cfg(any(debug_assertions, feature = "remote"))]
        let dials = dial.is_some();
        #[cfg(not(any(debug_assertions, feature = "remote")))]
        let dials = false;
        let local = if options.no_local { Err(io::Error::other("no local socket was asked for, and the remote listener is not on")) } else { Server::local(&options, pid, &app) };
        let endpoint = match (local, remote_address) {
            (Ok((listener, endpoint)), _) => {
                listeners.push(listener);
                endpoint
            }
            // only the remote listener: no file, and nothing to find on this device
            (Err(_), Some(address)) => Endpoint { pid, app, mode: options.mode.clone(), address: Address::Tcp(address), token: token(), file: PathBuf::new() },
            // only the connection that the app dials: no address of its own
            (Err(_), None) if dials => Endpoint { pid, app, mode: options.mode.clone(), address: Address::Tcp(SocketAddr::from(([127, 0, 0, 1], 0))), token: token(), file: PathBuf::new() },
            (Err(e), None) => {
                shared.stop.store(true, Ordering::Release);
                return Err(match remote_error {
                    Some(why) => io::Error::other(format!("{e}; no remote inspection: {why}")),
                    None => e,
                });
            }
        };
        // the protocol is on: the app's log lines are kept for tools
        crate::logs::capture();
        for listener in listeners {
            let for_thread = shared.clone();
            std::thread::Builder::new().name("rf-inspect".into()).spawn(move || accept_loop(listener, for_thread))?;
        }
        Ok(Server {
            shared,
            endpoint,
            conns: HashMap::new(),
            waits: Vec::new(),
            held: None,
            profiling: 0,
            profile_polls: 0,
            #[cfg(any(debug_assertions, feature = "remote"))]
            remote,
            #[cfg(any(debug_assertions, feature = "remote"))]
            dial,
            remote_error,
        })
    }

    /// The local socket and its endpoint file.
    fn local(options: &ServerOptions, pid: u32, app: &str) -> io::Result<(Listener, Endpoint)> {
        let dir = options.dir.clone().unwrap_or_else(endpoint::dir);
        endpoint::make_dir(&dir)?;
        endpoint::check_dir(&dir)?;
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
        let endpoint = Endpoint { pid, app: app.to_string(), mode: options.mode.clone(), address, token: token(), file: dir.join(format!("{pid}.json")) };
        endpoint.write()?;
        Ok((listener, endpoint))
    }

    /// True when the server has a local socket with an endpoint file.
    pub fn has_local(&self) -> bool {
        !self.endpoint.file.as_os_str().is_empty()
    }

    /// The remote listener: where it listens, the pairing code to show,
    /// and how many remote clients are attached. `None`: there is none.
    pub fn pairing(&self) -> Option<Pairing> {
        #[cfg(any(debug_assertions, feature = "remote"))]
        return self.remote.as_ref().map(|side| side.pairing(self.conns.values().filter(|c| c.remote && !c.dialed && c.attached).count()));
        #[cfg(not(any(debug_assertions, feature = "remote")))]
        None
    }

    /// The connection that the app dials ([`ServerOptions::connect`]):
    /// what it dials, whether a desktop tool is attached, and why the last
    /// try failed. `None`: it does not dial.
    pub fn dialing(&self) -> Option<Dialing> {
        #[cfg(any(debug_assertions, feature = "remote"))]
        return self.dial.as_ref().map(remote::Dial::dialing);
        #[cfg(not(any(debug_assertions, feature = "remote")))]
        None
    }

    /// Why the remote listener that [`ServerOptions::remote`] asked for
    /// is not there (the port is taken, or the build has none), or why the
    /// app does not dial what [`ServerOptions::connect`] names.
    pub fn remote_error(&self) -> Option<&str> {
        self.remote_error.as_deref()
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
        let waits = (self.held.is_some() || !self.waits.is_empty()).then_some(Duration::from_millis(8));
        if self.profiling == 0 {
            return waits;
        }
        // the profiler stream: the next look at the trace rings
        let stream = self.conns.values().filter_map(|c| c.profile.as_ref()).filter(|p| p.busy()).map(|p| p.interval).min();
        [waits, stream].into_iter().flatten().min()
    }

    /// How many connections get the profiler stream (`Profiler.enable`).
    pub fn profile_subscribers(&self) -> usize {
        self.profiling
    }

    /// How often the trace rings were read for the profiler stream. It
    /// stays where it is while nobody is subscribed: no subscriber, no work.
    pub fn profile_polls(&self) -> u64 {
        self.profile_polls
    }

    /// How many clients are attached.
    pub fn clients(&self) -> usize {
        self.conns.values().filter(|c| c.attached).count()
    }

    fn send(&self, conn: u64, message: Json) {
        if let Some(c) = self.conns.get(&conn) {
            c.send(message.to_string());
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
                Incoming::Open(conn, out, attached_flag, queued, kind) => {
                    self.conns.insert(
                        conn,
                        Conn {
                            out,
                            attached: false,
                            attached_flag,
                            dom: false,
                            css: false,
                            log: false,
                            seen: agent.versions(ui),
                            queued,
                            profile: None,
                            remote: kind != Kind::Local,
                            dialed: kind == Kind::Dialed,
                            #[cfg(any(debug_assertions, feature = "remote"))]
                            pending: None,
                        },
                    );
                }
                Incoming::Closed(conn) => {
                    let dialed = self.conns.remove(&conn).is_some_and(|c| c.dialed);
                    #[cfg(any(debug_assertions, feature = "remote"))]
                    if dialed {
                        self.dialed_closed();
                    }
                    #[cfg(not(any(debug_assertions, feature = "remote")))]
                    let _ = dialed;
                    self.waits.retain(|w| w.0 != conn);
                    self.count_subscribers();
                }
                Incoming::Line(conn, line) => self.request(agent, ui, conn, &line),
            }
        }
        self.events(agent, ui);
        if self.profiling > 0 {
            self.stream();
        }
        worked
    }

    fn count_subscribers(&mut self) {
        self.profiling = self.conns.values().filter(|c| c.profile.is_some()).count();
    }

    /// The profiler stream: read the trace rings for each subscriber and
    /// send what its connection can take now.
    fn stream(&mut self) {
        self.profile_polls += 1;
        let now = renderfi::time::Instant::now();
        for c in self.conns.values_mut() {
            let Some(mut sub) = c.profile.take() else { continue };
            sub.gather(now);
            while c.queued.load(Ordering::Acquire) <= HIGH_WATER
                && let Some(event) = sub.next_event()
            {
                c.send(event.to_string());
            }
            c.profile = Some(sub);
        }
    }

    /// The methods of the profiler stream: they are about a connection,
    /// so the server answers them, not the agent.
    fn profiler_call(&mut self, conn: u64, method: &str, params: &Json) -> Option<Json> {
        let c = self.conns.get_mut(&conn)?;
        let result = match method {
            "Profiler.enable" => {
                // (asking again starts a new stream with the new settings)
                c.profile = None;
                let sub = Box::new(ProfileSub::new(params));
                let settings = sub.settings();
                c.profile = Some(sub);
                settings
            }
            "Profiler.disable" => {
                c.profile = None;
                Json::obj([("enabled", false.into())])
            }
            "Profiler.getState" => Json::Null,
            _ => return None,
        };
        self.count_subscribers();
        Some(match method {
            "Profiler.getState" => Json::obj([("tracing", rf_trace::enabled().into()), ("subscribers", (self.profiling as u64).into()), ("polls", self.profile_polls.into())]),
            _ => result,
        })
    }

    /// One request line of a client.
    fn request(&mut self, agent: &mut Agent, ui: &mut Ui, conn: u64, line: &str) {
        let parsed = Json::parse(line);
        let Some(c) = self.conns.get_mut(&conn) else { return };
        // a client of the remote listener attaches with the pairing code
        #[cfg(any(debug_assertions, feature = "remote"))]
        if !c.attached && c.remote {
            return self.pair_request(agent, ui, conn, parsed);
        }
        if !c.attached {
            // Nothing is answered before the token was shown: the first
            // line must be `Inspector.attach` with the right token. Anything
            // else (a wrong token, another method, text that is no JSON,
            // such as a request a web page sends to this port) gets one
            // error and the connection ends.
            let shown = parsed.as_ref().ok().filter(|m| m.get("method").as_str() == Some("Inspector.attach")).and_then(|m| m.get("params").get("token").as_str());
            if c.remote || !shown.is_some_and(|t| same_secret(t, &self.endpoint.token)) {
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
        if let Some(result) = self.profiler_call(conn, method, params) {
            return self.answer(conn, id, Ok(result));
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
        // wake the accepting threads so that they see the stop
        let _ = self.endpoint.open();
        #[cfg(any(debug_assertions, feature = "remote"))]
        if let Some(side) = &self.remote {
            let _ = std::net::TcpStream::connect_timeout(&side.address, Duration::from_millis(500));
        }
        if self.has_local() {
            let _ = std::fs::remove_file(&self.endpoint.file);
            if let Address::Unix(path) = &self.endpoint.address {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Accept clients until the server stops.
fn accept_loop(listener: Listener, shared: Arc<Shared>) {
    let kind = listener.kind();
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
        open_conn(stream, &shared, kind);
    }
}

/// Serve a new connection: a thread reads its lines, one writes them.
/// Returns the flag that says the client attached, and the reader thread
/// (it ends with the connection). `None`: no threads could be made.
fn open_conn(stream: Stream, shared: &Arc<Shared>, kind: Kind) -> Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)> {
    let read_half = stream.try_clone().ok()?;
    let conn = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = channel::<String>();
    let attached = Arc::new(AtomicBool::new(false));
    let queued = Arc::new(AtomicUsize::new(0));
    shared.open.fetch_add(1, Ordering::AcqRel);
    shared.push(Incoming::Open(conn, tx, attached.clone(), queued.clone(), kind));
    // the writer: ends when the server drops the connection's sender
    let mut write_half = stream;
    let _ = std::thread::Builder::new().name("rf-inspect-write".into()).spawn(move || {
        for line in rx {
            let sent = writeln!(write_half, "{line}").and_then(|_| write_half.flush());
            queued.fetch_sub(line.len(), Ordering::AcqRel);
            if sent.is_err() {
                break;
            }
        }
        write_half.shutdown();
    });
    let for_reader = shared.clone();
    let flag = attached.clone();
    let reader = std::thread::Builder::new().name("rf-inspect-read".into()).spawn(move || {
        read_lines(read_half, conn, &attached, &for_reader);
        for_reader.open.fetch_sub(1, Ordering::AcqRel);
        for_reader.push(Incoming::Closed(conn));
    });
    match reader {
        Ok(reader) => Some((flag, reader)),
        Err(_) => {
            // (no reader: end the connection here)
            shared.open.fetch_sub(1, Ordering::AcqRel);
            shared.push(Incoming::Closed(conn));
            None
        }
    }
}

/// Read the request lines of one connection until it ends. A line that is
/// too long ends it, and so does a client that does not show the token in
/// time.
fn read_lines(stream: Stream, conn: u64, attached: &AtomicBool, shared: &Shared) {
    let started = renderfi::time::Instant::now();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn work(zones: usize) {
        for _ in 0..zones {
            rf_trace::zone!("ring test zone");
        }
        rf_trace::frame_mark();
    }

    /// A connection that takes nothing: the subscriber's ring keeps its
    /// byte limit, the oldest packets go, and the next event says how
    /// many records went with them.
    #[test]
    fn the_ring_of_a_slow_subscriber_has_a_bound_and_counts_what_it_drops() {
        let mut sub = ProfileSub::new(&Json::obj([("interval", Json::Int(16)), ("buffer", Json::Int(1))]));
        assert_eq!(sub.buffer, 64 << 10, "the smallest ring");
        let start = renderfi::time::Instant::now();
        let mut made = 0u64;
        for turn in 0..400u32 {
            work(200);
            made += 201;
            // (each turn is a new interval: each one makes a packet)
            sub.gather(start + Duration::from_millis(20) * turn);
            assert!(sub.ring_bytes <= sub.buffer, "{} bytes in the ring", sub.ring_bytes);
            assert_eq!(sub.ring_bytes, sub.ring.iter().map(|p| p.0.len()).sum::<usize>());
        }
        assert!(sub.ring.len() > 1 && sub.dropped > 0, "{} packets, {} dropped", sub.ring.len(), sub.dropped);
        let kept: u64 = sub.ring.iter().map(|p| p.1 as u64).sum();
        // (other threads of the test run may add records: at least ours)
        assert!(kept + sub.dropped >= made, "{kept} kept + {} dropped, {made} made", sub.dropped);
        // the connection takes packets again: the first event tells the loss
        let dropped = sub.dropped;
        let event = sub.next_event().expect("a packet waits");
        assert_eq!(event.get("params").get("dropped").as_u64(), Some(dropped));
        assert_eq!(event.get("params").get("seq").as_u64(), Some(1));
        assert!(event.get("params").get("names").items().iter().any(|n| n.as_str() == Some("ring test zone")));
        let next = sub.next_event().expect("one more");
        assert_eq!(next.get("params").get("dropped").as_u64(), Some(0), "told once");
        assert!(!next.get("params").get("names").items().iter().any(|n| n.as_str() == Some("ring test zone")), "a name is sent once");
    }
}
