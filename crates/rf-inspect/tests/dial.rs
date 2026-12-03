//! `RF_INSPECT=connect`: the app dials a desktop tool that listens, and
//! both prove the key (docs/guide/inspecting.md, "Wi-Fi: the app dials
//! the desktop tool"). Here the "desktop tool" is an `AppListener` on
//! 127.0.0.1 and the "phones" are apps on threads of this process.

use rf_inspect::{Agent, AppListener, Arrival, Connect, Dialing, Json, Server, ServerOptions};
use rf_testkit::TestApp;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use renderfi::time::Instant;

const _: () = assert!(rf_inspect::REMOTE_BUILT);

const MARKUP: &str = r##"<box id="root" style="padding: 10"><text id="label">Hello</text></box>"##;
const KEY: &str = "0123456789abcdef0123456789abcdef";

/// An app on a thread of its own that dials `host` with `key`.
struct Phone {
    stop: Arc<AtomicBool>,
    dialing: Arc<Mutex<Option<Dialing>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Phone {
    fn start(name: &str, host: &str, key: &str) -> Phone {
        let stop = Arc::new(AtomicBool::new(false));
        let dialing = Arc::new(Mutex::new(None));
        let (s, d) = (stop.clone(), dialing.clone());
        let options = ServerOptions { app: name.into(), mode: "debug".into(), connect: Some(Connect { host: host.into(), key: key.into() }), no_local: true, ..Default::default() };
        let thread = std::thread::spawn(move || {
            let mut app = TestApp::with_widgets(TestApp::widgets_ui(), MARKUP, (200.0, 120.0));
            let mut agent = Agent::new(&options.app);
            let mut server = Server::start(options).expect("the server starts with the dialing alone");
            assert!(!server.has_local() && server.pairing().is_none());
            while !s.load(Ordering::Acquire) {
                server.serve(&mut agent, &mut app.ui);
                app.frame();
                *d.lock().unwrap() = server.dialing();
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        Phone { stop, dialing, thread: Some(thread) }
    }

    fn dialing(&self) -> Option<Dialing> {
        self.dialing.lock().unwrap().clone()
    }

    /// Wait until what the app shows holds `ok`.
    fn wait_for(&self, what: &str, ok: impl Fn(&Dialing) -> bool) -> Dialing {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(d) = self.dialing().filter(|d| ok(d)) {
                return d;
            }
            assert!(Instant::now() < deadline, "the app never shows {what}: {:?}", self.dialing());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn listener(key: &str) -> AppListener {
    AppListener::bind("127.0.0.1:0".parse().unwrap(), Some(key.into())).expect("the listener starts")
}

/// The next arrival, within 30 seconds.
fn arrival(l: &AppListener) -> Arrival {
    l.next(Duration::from_secs(30)).expect("an app dials in")
}

fn app(l: &AppListener) -> (rf_inspect::Client, Json) {
    match arrival(l) {
        Arrival::App { client, info, peer } => {
            assert!(peer.ip().is_loopback());
            (client, info)
        }
        Arrival::Refused { why, .. } => panic!("refused: {why}"),
    }
}

#[test]
fn the_right_key_attaches_and_the_protocol_works() {
    let l = listener(KEY);
    assert_eq!(l.key(), KEY);
    let phone = Phone::start("dial-app", &l.address().to_string(), KEY);
    let (mut client, info) = app(&l);
    assert_eq!(info.get("app").as_str(), Some("dial-app"));
    // a session token is for the pairing code only
    assert!(info.get("session").is_null());
    let found = client.call("DOM.querySelector", Json::obj([("selector", "#label".into())])).expect("a call over the dialed connection");
    assert!(found.get("nodeId").as_u64().unwrap_or(0) > 0);
    let d = phone.wait_for("connected", |d| d.connected);
    assert_eq!(d.error, None);
}

#[test]
fn a_wrong_key_attaches_nowhere_and_both_sides_say_why() {
    let l = listener(KEY);
    let phone = Phone::start("wrong-key-app", &l.address().to_string(), "ffffffffffffffffffffffffffffffff");
    match arrival(&l) {
        Arrival::App { .. } => panic!("a wrong key must not attach"),
        Arrival::Refused { app, why, .. } => {
            assert_eq!(app.as_deref(), Some("wrong-key-app"));
            assert!(why.starts_with("wrong key"), "{why}");
        }
    }
    let d = phone.wait_for("the error", |d| d.error.is_some());
    assert!(!d.connected);
    assert!(d.error.unwrap().contains("another key"));
}

#[test]
fn the_app_says_when_nothing_listens_and_a_short_key_is_refused() {
    // a port where nothing listens: bind one and let it go
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let phone = Phone::start("lonely-app", &format!("127.0.0.1:{port}"), KEY);
    let d = phone.wait_for("the error", |d| d.error.is_some());
    assert!(d.error.as_deref().unwrap().contains("nothing listens"), "{d:?}");
    drop(phone);

    let options = ServerOptions { connect: Some(Connect { host: "127.0.0.1:1".into(), key: "short".into() }), no_local: true, ..Default::default() };
    let err = Server::start(options).err().expect("no server: nothing to serve").to_string();
    assert!(err.contains("RF_INSPECT_KEY is too short"), "{err}");
}

#[test]
fn the_app_dials_again_when_the_desktop_tool_restarts() {
    let l = listener(KEY);
    let address = l.address();
    let phone = Phone::start("again-app", &address.to_string(), KEY);
    let (client, _) = app(&l);
    phone.wait_for("connected", |d| d.connected);
    // the desktop tool ends
    drop(client);
    drop(l);
    phone.wait_for("the lost connection", |d| !d.connected);
    // and starts again on the same port, with the same key (as the scripts pass it)
    let deadline = Instant::now() + Duration::from_secs(10);
    let l = loop {
        match AppListener::bind(address, Some(KEY.into())) {
            Ok(l) => break l,
            Err(e) => {
                assert!(Instant::now() < deadline, "the port does not come free: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    let (mut client, info) = app(&l);
    assert_eq!(info.get("app").as_str(), Some("again-app"));
    assert!(client.call("Inspector.getVersions", Json::Null).is_ok());
    phone.wait_for("connected again", |d| d.connected && d.error.is_none());
}

#[test]
fn several_apps_dial_one_desktop_tool() {
    let l = listener(KEY);
    let host = l.address().to_string();
    let phones: Vec<Phone> = (0..3).map(|i| Phone::start(&format!("app-{i}"), &host, KEY)).collect();
    let mut names: Vec<String> = (0..3).map(|_| app(&l).1.get("app").as_str().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(names, ["app-0", "app-1", "app-2"]);
    for p in &phones {
        p.wait_for("connected", |d| d.connected);
    }
}

/// A relay between the app and the desktop tool that keeps every byte in
/// both directions.
fn relay(to: SocketAddr, seen: Arc<Mutex<Vec<u8>>>) -> SocketAddr {
    let front = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = front.local_addr().unwrap();
    std::thread::spawn(move || {
        for incoming in front.incoming() {
            let Ok(a) = incoming else { return };
            let Ok(b) = TcpStream::connect(to) else { return };
            for (mut from, mut into) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                let seen = seen.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = from.read(&mut buf) {
                        if n == 0 || into.write_all(&buf[..n]).is_err() {
                            break;
                        }
                        seen.lock().unwrap().extend_from_slice(&buf[..n]);
                    }
                    let _ = into.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    address
}

#[test]
fn the_key_is_never_on_the_wire() {
    let l = listener(KEY);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let through = relay(l.address(), seen.clone());
    let _phone = Phone::start("wire-app", &through.to_string(), KEY);
    let (mut client, _) = app(&l);
    assert!(client.call("Inspector.getVersions", Json::Null).is_ok());
    let bytes = seen.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&bytes);
    // the exchange went through the relay ...
    assert!(text.contains("Inspector.pair") && text.contains("serverProof"), "{text}");
    // ... and neither the key's text nor its bytes (as hex) nor a part of it were in it
    let key_bytes = rf_inspect::pair::unhex(KEY).unwrap();
    for needle in [KEY.as_bytes(), &key_bytes[..], &KEY.as_bytes()[..12], &KEY.as_bytes()[20..]] {
        assert!(!bytes.windows(needle.len()).any(|w| w == needle), "a part of the key went over the wire");
    }
}
