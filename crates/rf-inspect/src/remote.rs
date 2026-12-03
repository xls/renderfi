//! The remote side of the server: the listener on one address of the
//! device and the pairing of its clients, and the connection that the app
//! dials to a desktop tool that listens (`RF_INSPECT=connect`). A child
//! module of `server`, compiled only in debug builds and with the feature
//! `remote`.

use super::*;
use crate::pair;
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};

/// The remote listener's state on the UI thread.
pub(super) struct Side {
    pub address: SocketAddr,
    pair: pair::State,
    /// The clock of the pairing's locks.
    started: renderfi::time::Instant,
}

impl Side {
    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn pairing(&self, clients: usize) -> Pairing {
        Pairing { address: self.address, code: self.pair.code().to_string(), clients, locked: self.pair.locked(self.now()) }
    }
}

/// Bind the listener to the one address that was asked for.
pub(super) fn listen(remote: &Remote) -> io::Result<(Side, Listener)> {
    if remote.bind.is_unspecified() {
        return Err(io::Error::other("the remote listener binds one address, never all of them"));
    }
    let listener = TcpListener::bind(SocketAddr::new(remote.bind, remote.port))?;
    let address = listener.local_addr()?;
    let side = Side { address, pair: pair::State::new(), started: renderfi::time::Instant::now() };
    Ok((side, Listener::Remote(listener, !remote.bind.is_loopback())))
}

/// Take a client. On the loopback address only this device's own programs
/// come (a forwarded USB port ends there); on the local network a peer
/// from the internet is refused.
pub(super) fn accept(listener: &TcpListener, lan: bool) -> io::Result<Stream> {
    let (stream, peer) = listener.accept()?;
    let allowed = if lan { pair::is_local_network(peer.ip()) } else { peer.ip().is_loopback() };
    if !allowed {
        return Err(io::Error::other("not a client of the local network"));
    }
    // (requests and answers are short lines: send them at once)
    let _ = stream.set_nodelay(true);
    Ok(Stream::Tcp(stream))
}

// ---- the app dials the desktop tool -------------------------------------------

/// The first wait before the app dials again; it doubles after each
/// failure, up to [`LONGEST_WAIT`].
const FIRST_WAIT: Duration = Duration::from_millis(500);
const LONGEST_WAIT: Duration = Duration::from_secs(30);
/// How long one try to connect may take.
const CONNECT_TIME: Duration = Duration::from_secs(3);

/// What the dialing thread and the UI thread share.
#[derive(Default)]
pub(super) struct DialState {
    /// A desktop tool proved the key, and the connection is still open.
    pub connected: bool,
    /// Why the last try failed (in plain words).
    pub error: Option<String>,
}

/// The connection that the app dials ([`ServerOptions::connect`]).
pub(super) struct Dial {
    pub host: String,
    key: Vec<u8>,
    pub state: Arc<Mutex<DialState>>,
}

impl Dial {
    pub fn dialing(&self) -> Dialing {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Dialing { host: self.host.clone(), connected: s.connected, error: s.error.clone() }
    }

    fn set(&self, f: impl FnOnce(&mut DialState)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }
}

/// Check what [`ServerOptions::connect`] asks for and start the thread
/// that dials. Errors are for a person: what to change.
pub(super) fn start_dial(connect: &Connect, shared: &Arc<Shared>) -> Result<Dial, String> {
    let host = connect.host.trim().to_string();
    let key = connect.key.trim();
    if host.is_empty() {
        return Err("RF_INSPECT=connect needs RF_INSPECT_HOST=<the computer's address>:<port>, as rf-inspect-ui --listen prints it".into());
    }
    if key.len() < pair::MIN_KEY_LEN {
        let what = if key.is_empty() { "RF_INSPECT=connect needs RF_INSPECT_KEY" } else { "RF_INSPECT_KEY is too short" };
        return Err(format!("{what}: use the key that rf-inspect-ui --listen prints"));
    }
    let dial = Dial { host: host.clone(), key: key.as_bytes().to_vec(), state: Arc::default() };
    let (state, shared) = (dial.state.clone(), shared.clone());
    std::thread::Builder::new().name("rf-inspect-dial".into()).spawn(move || dial_loop(&host, &state, &shared)).map_err(|e| e.to_string())?;
    Ok(dial)
}

/// Dial the desktop tool, serve the connection until it ends, and dial
/// again, with a wait that grows while the tries fail. Ends when the
/// server stops.
fn dial_loop(host: &str, state: &Mutex<DialState>, shared: &Arc<Shared>) {
    let mut wait = FIRST_WAIT;
    let set_error = |why: Option<String>| {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if s.error != why {
            s.error = why;
            drop(s);
            shared.wake();
        }
    };
    while !shared.stop.load(Ordering::Acquire) {
        match dial(host) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                if let Some((attached, reader)) = open_conn(Stream::Tcp(stream), shared, Kind::Dialed) {
                    let _ = reader.join();
                    if attached.load(Ordering::Acquire) {
                        // it worked: the desktop tool went away (it restarts, the network dropped)
                        wait = FIRST_WAIT;
                        set_error(Some(format!("the connection to {host} ended: dialing again")));
                    }
                }
            }
            Err(why) => set_error(Some(why)),
        }
        // (in small steps: a server that stops ends the thread soon)
        let until = renderfi::time::Instant::now() + wait;
        while renderfi::time::Instant::now() < until && !shared.stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(50));
        }
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

/// One try: the first address of `host` (default port
/// [`pair::LISTEN_PORT`]) that takes the connection. Only addresses of
/// this device and of the local network are dialed: the lines are not
/// encrypted.
fn dial(host: &str) -> Result<TcpStream, String> {
    let with_port = if host.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok()) { host.to_string() } else { format!("{host}:{}", pair::LISTEN_PORT) };
    let addrs: Vec<SocketAddr> = with_port.to_socket_addrs().map_err(|e| format!("RF_INSPECT_HOST={host}: the name does not resolve ({e})"))?.collect();
    let local: Vec<SocketAddr> = addrs.iter().copied().filter(|a| pair::is_local_network(a.ip())).collect();
    if local.is_empty() {
        return Err(format!("RF_INSPECT_HOST={host} is not an address of this device or of the local network: the connection is not encrypted, so the app dials no address on the internet"));
    }
    let mut failed = String::new();
    for a in local {
        match TcpStream::connect_timeout(&a, CONNECT_TIME) {
            Ok(s) => return Ok(s),
            Err(e) => failed = cannot_connect(a, &e),
        }
    }
    Err(failed)
}

/// Why a try to reach the desktop tool at `a` failed, in plain words.
pub(super) fn cannot_connect(a: SocketAddr, e: &io::Error) -> String {
    let local_network = if cfg!(target_os = "ios") { " On iOS the app must be allowed to use the local network (Settings > Privacy & Security > Local Network)." } else { "" };
    match e.kind() {
        io::ErrorKind::ConnectionRefused if a.ip().is_loopback() => format!(
            "nothing listens on {a}: start rf-inspect-ui --listen {port} on the computer, and forward the port to it (adb reverse tcp:{port} tcp:{port}; scripts/remote_android.sh --reverse does both)",
            port = a.port()
        ),
        io::ErrorKind::ConnectionRefused => format!("nothing listens on {a}: start rf-inspect-ui --listen on the computer (scripts/remote_ios.sh --wifi, scripts/remote_android.sh --wifi), and check the address and the port"),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => format!(
            "{a} does not answer: is the computer on the same Wi-Fi, and does its firewall let rf-inspect-ui take connections on port {}? (macOS asks once: allow it){local_network}",
            a.port()
        ),
        io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => format!("there is no way to {a} from this device: is it on the computer's network?{local_network} ({e})"),
        io::ErrorKind::PermissionDenied => format!("the system does not let the app connect to {a}.{local_network} ({e})"),
        _ => format!("cannot connect to {a}: {e}"),
    }
}

impl Server {
    /// Refuse a line of a remote client that is not attached: one error,
    /// and the connection ends.
    fn refuse(&mut self, conn: u64, id: Json, message: String) {
        self.answer(conn, id, Err(Error { code: -32001, message }));
        self.conns.remove(&conn); // (dropping the sender ends the writer, which closes the socket)
    }

    /// The answer of `Inspector.attach` after a good proof.
    fn attach_info(agent: &mut Agent, ui: &mut Ui, server_proof: String) -> Json {
        let mut info = match agent.dispatch(ui, "Inspector.attach", &Json::Null) {
            Ok(Outcome::Done(info)) => info,
            _ => Json::obj::<&str>([]),
        };
        info.set("serverProof", server_proof);
        info
    }

    /// A line of a remote client that is not attached yet: `Inspector.pair`,
    /// then `Inspector.attach` with the proof. Anything else, a wrong
    /// proof, and a pairing while pairing is locked get one error, and
    /// the connection ends.
    pub(super) fn pair_request(&mut self, agent: &mut Agent, ui: &mut Ui, conn: u64, parsed: Result<Json, String>) {
        let Ok(message) = parsed else {
            return self.refuse(conn, Json::Null, "not attached: this is the remote listener, call Inspector.pair first".into());
        };
        if self.conns.get(&conn).is_some_and(|c| c.dialed) {
            return self.dialed_request(agent, ui, conn, &message);
        }
        let id = message.get("id").clone();
        let params = message.get("params");
        let (Some(side), Some(c)) = (self.remote.as_mut(), self.conns.get_mut(&conn)) else { return };
        let now = side.now();
        match message.get("method").as_str() {
            Some("Inspector.pair") => match side.pair.begin(now, params.get("clientNonce").as_str().unwrap_or(""), params.get("sessionId").as_str()) {
                Ok((pending, server_nonce)) => {
                    c.pending = Some(pending);
                    let result = Json::obj([("serverNonce", server_nonce.into()), ("app", agent.app.as_str().into()), ("protocolVersion", crate::PROTOCOL_VERSION.into())]);
                    self.answer(conn, id, Ok(result));
                }
                Err(why) => self.refuse(conn, id, why),
            },
            Some("Inspector.attach") => {
                let Some(pending) = c.pending.take() else {
                    return self.refuse(conn, id, "not attached: call Inspector.pair first (this is the remote listener: it wants a proof of the pairing code, not a token)".into());
                };
                match side.pair.finish(now, &pending, params.get("proof").as_str().unwrap_or("")) {
                    Ok((server_proof, session)) => {
                        c.attached = true;
                        c.attached_flag.store(true, Ordering::Release);
                        let mut info = Server::attach_info(agent, ui, server_proof);
                        if let Some(session) = session {
                            info.set("session", session);
                        }
                        self.answer(conn, id, Ok(info));
                    }
                    Err(why) => self.refuse(conn, id, why),
                }
            }
            _ => self.refuse(conn, id, "not attached: this is the remote listener, call Inspector.pair first".into()),
        }
    }

    /// A line of the desktop tool on the connection the app dialed, before
    /// it proved the key: the same two steps as with the pairing code, with
    /// the key of `RF_INSPECT_KEY`.
    fn dialed_request(&mut self, agent: &mut Agent, ui: &mut Ui, conn: u64, message: &Json) {
        let id = message.get("id").clone();
        let params = message.get("params");
        let (Some(dial), Some(c)) = (self.dial.as_ref(), self.conns.get_mut(&conn)) else { return };
        match message.get("method").as_str() {
            Some("Inspector.pair") => match pair::Pending::keyed(params.get("clientNonce").as_str().unwrap_or(""), &dial.key) {
                Ok((pending, server_nonce)) => {
                    c.pending = Some(pending);
                    let result = Json::obj([("serverNonce", server_nonce.into()), ("app", agent.app.as_str().into()), ("protocolVersion", crate::PROTOCOL_VERSION.into())]);
                    self.answer(conn, id, Ok(result));
                }
                Err(why) => self.refuse(conn, id, why),
            },
            Some("Inspector.attach") => {
                let Some(pending) = c.pending.take() else {
                    return self.refuse(conn, id, "not attached: call Inspector.pair first (the app dialed this desktop tool: it wants a proof of the key)".into());
                };
                match pending.check_keyed(params.get("proof").as_str().unwrap_or("")) {
                    Ok(server_proof) => {
                        c.attached = true;
                        c.attached_flag.store(true, Ordering::Release);
                        dial.set(|s| {
                            s.connected = true;
                            s.error = None;
                        });
                        let info = Server::attach_info(agent, ui, server_proof);
                        self.answer(conn, id, Ok(info));
                    }
                    Err(why) => {
                        let host = dial.host.clone();
                        dial.set(|s| s.error = Some(format!("the desktop tool at {host} has another key: RF_INSPECT_KEY must be the key that rf-inspect-ui --listen printed")));
                        self.refuse(conn, id, why);
                    }
                }
            }
            _ => self.refuse(conn, id, "not attached: call Inspector.pair first (the app dialed this desktop tool: it wants a proof of the key)".into()),
        }
    }

    /// A connection that the app dialed has ended.
    pub(super) fn dialed_closed(&mut self) {
        if let Some(dial) = &self.dial {
            dial.set(|s| s.connected = false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_the_local_network_pass() {
        let ok = ["127.0.0.1", "10.1.2.3", "192.168.1.20", "172.16.0.9", "169.254.3.4", "::1", "fe80::1", "fd12:3456::1", "::ffff:192.168.1.5"];
        let no = ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:4860:4860::8888", "::ffff:8.8.8.8", "0.0.0.0"];
        for a in ok {
            assert!(pair::is_local_network(a.parse().unwrap()), "{a}");
        }
        for a in no {
            assert!(!pair::is_local_network(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn the_listener_never_binds_all_addresses() {
        assert!(listen(&Remote { bind: "0.0.0.0".parse().unwrap(), port: 0 }).is_err());
        assert!(listen(&Remote { bind: "::".parse().unwrap(), port: 0 }).is_err());
        let (side, _listener) = listen(&Remote::usb(0)).expect("the loopback address");
        assert!(side.address.ip().is_loopback() && side.address.port() != 0);
    }

    #[test]
    fn the_app_dials_no_address_on_the_internet() {
        let err = dial("8.8.8.8:47816").unwrap_err();
        assert!(err.contains("not an address of this device or of the local network"), "{err}");
    }

    #[test]
    fn errors_say_what_to_do() {
        let a: SocketAddr = "192.168.1.20:47816".parse().unwrap();
        let refused = cannot_connect(a, &io::Error::from(io::ErrorKind::ConnectionRefused));
        assert!(refused.contains("rf-inspect-ui --listen"), "{refused}");
        let silent = cannot_connect(a, &io::Error::from(io::ErrorKind::TimedOut));
        assert!(silent.contains("firewall") && silent.contains("same Wi-Fi"), "{silent}");
        let usb = cannot_connect("127.0.0.1:47816".parse().unwrap(), &io::Error::from(io::ErrorKind::ConnectionRefused));
        assert!(usb.contains("adb reverse tcp:47816 tcp:47816"), "{usb}");
    }
}
