//! The desktop tool's side of `RF_INSPECT=connect`: it listens, and apps
//! on phones dial it.
//!
//! ```text
//! rf-inspect-ui --listen          the desktop tool listens on port 47816 and prints a key
//! RF_INSPECT=connect              the app dials RF_INSPECT_HOST and proves RF_INSPECT_KEY
//! ```
//!
//! The tool takes a connection, proves the key to the app, and checks the
//! app's proof ([`crate::pair`]); then it is a [`Client`] as any other.
//! Each connection is checked on a thread of its own, so a slow or wrong
//! peer does not hold up the next app. Only peers of this computer and of
//! the local network are taken.

use crate::client::Client;
use crate::pair;
use rf_util::Json;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::Duration;

/// How long an app has for the pairing after it connected.
const PAIR_TIME: Duration = Duration::from_secs(5);
/// The most pairings at one time.
const MAX_PAIRING: usize = 8;

/// What came in on the listener ([`AppListener::next`]).
pub enum Arrival {
    /// An app that proved the key: the client, what the app says about
    /// itself (`Inspector.attach`), and where it dialed from.
    App { client: Client, info: Json, peer: SocketAddr },
    /// A connection that did not become an app: from where, the app's
    /// name when it said it, and why (in plain words).
    Refused { peer: SocketAddr, app: Option<String>, why: String },
}

/// The listener of a desktop tool for apps that dial it. Dropping it
/// stops it.
pub struct AppListener {
    address: SocketAddr,
    key: String,
    arrivals: std::sync::Mutex<Receiver<Arrival>>,
    stop: Arc<AtomicBool>,
}

impl AppListener {
    /// Listen on `address` (`0.0.0.0:47816` takes every IPv4 address of
    /// this computer; port 0: a free one). `key`: the key that the apps
    /// must prove; `None` makes a new one ([`pair::new_key`]).
    pub fn bind(address: SocketAddr, key: Option<String>) -> io::Result<AppListener> {
        let key = key.map(|k| k.trim().to_string()).unwrap_or_else(pair::new_key);
        if key.len() < pair::MIN_KEY_LEN {
            return Err(io::Error::other(format!("the key is too short: at least {} characters", pair::MIN_KEY_LEN)));
        }
        let listener = TcpListener::bind(address).map_err(|e| {
            if e.kind() == io::ErrorKind::AddrInUse {
                io::Error::new(e.kind(), format!("port {} is taken: is another rf-inspect-ui --listen running? Name another port (--listen PORT)", address.port()))
            } else {
                e
            }
        })?;
        let address = listener.local_addr()?;
        let (tx, arrivals) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (for_thread, key_for_thread) = (stop.clone(), key.clone());
        std::thread::Builder::new().name("rf-inspect-listen".into()).spawn(move || accept_loop(&listener, &key_for_thread, &tx, &for_thread))?;
        Ok(AppListener { address, key, arrivals: std::sync::Mutex::new(arrivals), stop })
    }

    /// Where it listens (the port is the one to give the apps).
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The key the apps must prove (`RF_INSPECT_KEY`).
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The addresses an app on the local network dials
    /// (`RF_INSPECT_HOST`): this computer's addresses there, with the
    /// port. Empty when the computer has no network, or when the listener
    /// is bound to one address that is not one of them (then use
    /// [`AppListener::address`]).
    pub fn lan_hosts(&self) -> Vec<SocketAddr> {
        if !self.address.ip().is_unspecified() {
            return vec![self.address];
        }
        pair::lan_address().into_iter().map(|ip| SocketAddr::new(ip, self.address.port())).collect()
    }

    /// What a tool prints when it starts to listen: the port, and how to
    /// start the app. One line starts with `RF_INSPECT=connect ` and has
    /// the variables for the app (the scripts read it). `tool` is the
    /// program's name (macOS asks once whether it may take connections).
    pub fn banner(&self, tool: &str) -> Vec<String> {
        let port = self.address.port();
        let mut out = vec![format!("{tool}: listening for apps on port {port}; start the app with:")];
        let hosts = self.lan_hosts();
        let host = hosts.first().map_or_else(|| format!("127.0.0.1:{port}"), |h| h.to_string());
        out.push(format!("RF_INSPECT=connect RF_INSPECT_HOST={host} RF_INSPECT_KEY={}", self.key));
        for other in hosts.iter().skip(1) {
            out.push(format!("  (or RF_INSPECT_HOST={other})"));
        }
        if hosts.is_empty() {
            out.push("  this computer has no address in a local network: only a phone on USB reaches it (Android: adb reverse)".into());
        }
        out.push(format!("  Android over USB: adb reverse tcp:{port} tcp:{port}, then RF_INSPECT_HOST=127.0.0.1:{port}"));
        out.push(format!("  scripts/remote_ios.sh --wifi and scripts/remote_android.sh --wifi start {tool} and the app with these variables"));
        if cfg!(target_os = "macos") {
            out.push(format!("  macOS asks once whether {tool} may take incoming connections: allow it, else no phone reaches it"));
        }
        out.push("  the connection is not encrypted: use it on a network you trust".into());
        out
    }

    /// The next app or refused connection, waiting at most `timeout`.
    pub fn next(&self, timeout: Duration) -> Option<Arrival> {
        self.arrivals.lock().unwrap_or_else(|e| e.into_inner()).recv_timeout(timeout).ok()
    }

    /// The next app or refused connection, when one is there now.
    pub fn try_next(&self) -> Option<Arrival> {
        self.arrivals.lock().unwrap_or_else(|e| e.into_inner()).try_recv().ok()
    }
}

impl Drop for AppListener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // wake the accepting thread so that it sees the stop
        let wake = if self.address.ip().is_unspecified() { SocketAddr::from(([127, 0, 0, 1], self.address.port())) } else { self.address };
        let _ = TcpStream::connect_timeout(&wake, Duration::from_millis(500));
    }
}

fn accept_loop(listener: &TcpListener, key: &str, tx: &Sender<Arrival>, stop: &Arc<AtomicBool>) {
    let pairing = Arc::new(AtomicUsize::new(0));
    loop {
        let accepted = listener.accept();
        if stop.load(Ordering::Acquire) {
            return;
        }
        let Ok((stream, peer)) = accepted else {
            std::thread::sleep(Duration::from_millis(50)); // (out of file handles: try again later)
            continue;
        };
        if !pair::is_local_network(peer.ip()) {
            let _ = tx.send(Arrival::Refused { peer, app: None, why: "not a peer of the local network".into() });
            continue;
        }
        if pairing.load(Ordering::Acquire) >= MAX_PAIRING {
            let _ = stream.shutdown(std::net::Shutdown::Both); // too many at once: the app dials again
            continue;
        }
        pairing.fetch_add(1, Ordering::AcqRel);
        let (key, tx, count) = (key.to_string(), tx.clone(), pairing.clone());
        let spawned = std::thread::Builder::new().name("rf-inspect-pair".into()).spawn(move || {
            let arrival = match Client::attach_dialed(stream, &key, PAIR_TIME) {
                Ok((client, info)) => Arrival::App { client, info, peer },
                Err((app, why)) => Arrival::Refused { peer, app, why },
            };
            count.fetch_sub(1, Ordering::AcqRel);
            let _ = tx.send(arrival);
        });
        if spawned.is_err() {
            pairing.fetch_sub(1, Ordering::AcqRel);
        }
    }
}
