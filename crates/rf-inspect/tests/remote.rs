//! The remote listener: tools on another computer attach with the pairing
//! code the app shows (docs/guide/inspecting.md, "Remote devices"). Here
//! the "other computer" is a thread that connects to 127.0.0.1, as a port
//! forwarded over USB does.

use rf_inspect::{Agent, Auth, Client, Json, Pairing, Remote, Server, ServerOptions};
use rf_testkit::TestApp;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::Duration;
use renderfi::time::Instant;

// (the tests of this crate turn the feature `remote` on, so the listener is
// there in a release build of the tests too)
const _: () = assert!(rf_inspect::REMOTE_BUILT);

const MARKUP: &str = r##"<box id="root" style="padding: 10"><text id="label">Hello</text></box>"##;

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-inspect-remote-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The app serves on this thread while `script` runs as the tool on
/// another one. The script reads what the app shows (the address, the
/// code) from `shown`, as a person reads it from the phone.
fn serve_while<T: Send>(options: ServerOptions, script: impl FnOnce(&Mutex<Option<Pairing>>) -> T + Send) -> T {
    let mut app = TestApp::with_widgets(TestApp::widgets_ui(), MARKUP, (200.0, 120.0));
    let mut agent = Agent::new(&options.app);
    let mut server = Some(Server::start(options).expect("the server starts"));
    assert_eq!(server.as_ref().unwrap().remote_error(), None);
    let shown = Mutex::new(server.as_ref().unwrap().pairing());
    std::thread::scope(|s| {
        let client = s.spawn(|| script(&shown));
        let started = Instant::now();
        while !client.is_finished() {
            if started.elapsed() > Duration::from_secs(60) {
                server = None; // (ends the client's reads, so the scope can end)
                panic!("the client script hangs");
            }
            let server = server.as_mut().unwrap();
            server.serve(&mut agent, &mut app.ui);
            {
                rf_trace::zone!("remote test frame");
                app.frame();
            }
            rf_trace::frame_mark();
            *shown.lock().unwrap() = server.pairing();
            std::thread::sleep(Duration::from_millis(1));
        }
        client.join().expect("the client script")
    })
}

fn shown(pairing: &Mutex<Option<Pairing>>) -> Pairing {
    pairing.lock().unwrap().clone().expect("the remote listener is on")
}

/// Wait until the app shows something for which `ok` holds.
fn wait_for(pairing: &Mutex<Option<Pairing>>, ok: impl Fn(&Pairing) -> bool) -> Pairing {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let p = shown(pairing);
        if ok(&p) {
            return p;
        }
        assert!(Instant::now() < deadline, "the app never shows it: {p:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn options(name: &str) -> ServerOptions {
    ServerOptions { app: "remote-test".into(), mode: "debug".into(), dir: Some(temp_dir(name)), remote: Some(Remote::usb(0)), ..Default::default() }
}

/// Send raw lines and read the one answer; then the connection must be closed.
fn raw(address: SocketAddr, lines: &[&str]) -> (Json, bool) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    for line in lines {
        writeln!(stream, "{line}").unwrap();
    }
    let mut reader = BufReader::new(stream);
    let mut answers = Vec::new();
    let mut closed = false;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => {
                closed = true;
                break;
            }
            Ok(_) => answers.push(Json::parse(&line).unwrap()),
            Err(_) => break,
        }
    }
    (answers.pop().unwrap_or(Json::Null), closed)
}

#[test]
fn the_right_code_gives_a_session_and_a_wrong_one_nothing() {
    let options = options("pair");
    let dir = options.dir.clone().unwrap();
    serve_while(options, |pairing| {
        let first = shown(pairing);
        let address = first.address.to_string();
        assert!(first.address.ip().is_loopback() && first.address.port() != 0);
        assert_eq!((first.code.len(), first.clients, first.locked), (6, 0, None));
        assert!(first.code.bytes().all(|b| b.is_ascii_digit()));

        // ---- a wrong code: one error, no session, the connection ends ----
        let wrong = if first.code == "123456" { "654321" } else { "123456" };
        let err = Client::connect_remote(&address, &Auth::Code(wrong)).err().expect("a wrong code does not attach");
        assert_eq!(err, "wrong pairing code");
        assert_eq!(shown(pairing).clients, 0);

        // ---- the token of the endpoint file opens nothing here ----
        let token = rf_inspect::list(&dir).first().expect("the local endpoint").token.clone();
        let (answer, closed) = raw(first.address, &[&format!(r#"{{"id":1,"method":"Inspector.attach","params":{{"token":"{token}"}}}}"#), r#"{"id":2,"method":"DOM.getDocument"}"#]);
        assert!(closed, "the connection ends");
        assert_eq!(answer.get("error").get("code").as_i64(), Some(-32001), "{answer}");
        assert!(answer.get("result").is_null());
        // nor does any other method, or text that is no JSON
        for line in [r#"{"id":1,"method":"DOM.getDocument"}"#, "GET / HTTP/1.1", r#"{"id":1,"method":"Inspector.attach","params":{"proof":"00"}}"#] {
            let (answer, closed) = raw(first.address, &[line]);
            assert!(closed && !answer.get("error").is_null() && answer.get("result").is_null(), "{line}: {answer}");
        }
        // a pairing with a nonce that is none
        let (answer, closed) = raw(first.address, &[r#"{"id":1,"method":"Inspector.pair","params":{"clientNonce":"abc"}}"#]);
        assert!(closed && answer.get("error").get("message").as_str().unwrap().contains("clientNonce"), "{answer}");

        // ---- the right code, typed as the app shows it: attached, with a session ----
        let code = shown(pairing).code;
        assert_eq!(code, first.code, "one wrong try does not change the code");
        let typed = rf_inspect::pair::code_text(&code); // "418 207"
        let (mut c, info, session) = Client::connect_remote(&address, &Auth::Code(&typed)).expect("the right code attaches");
        assert_eq!(info.get("app").as_str(), Some("remote-test"));
        let session = session.expect("a session token");
        assert_eq!(session.len(), 16);
        // the whole protocol is there
        let node = c.call("DOM.querySelector", Json::obj([("selector", "#label".into())])).unwrap();
        assert!(node.get("nodeId").as_u64() > Some(0));
        let p = wait_for(pairing, |p| p.clients == 1);
        assert_ne!(p.code, code, "a code works once");
        // the old code pairs nobody any more
        assert_eq!(Client::connect_remote(&address, &Auth::Code(&code)).err().unwrap(), "wrong pairing code");

        // ---- the profiler stream comes over the paired connection ----
        c.call("Profiler.enable", Json::obj([("interval", Json::Int(20))])).unwrap();
        let mut viewer = rf_trace::Collector::remote(60.0);
        let deadline = Instant::now() + Duration::from_secs(20);
        while viewer.capture().frames.len() < 5 {
            assert!(Instant::now() < deadline, "no frames over the remote connection");
            let Some(e) = c.next_event(Duration::from_millis(50)).unwrap() else { continue };
            let p = e.get("params");
            let names: Vec<&str> = p.get("names").items().iter().filter_map(Json::as_str).collect();
            viewer.feed(p.get("firstName").as_u64().unwrap() as u32, &names, &rf_inspect::base64_decode(p.get("data").as_str().unwrap()).unwrap()).unwrap();
        }
        assert!(viewer.capture().threads.iter().flat_map(|t| &t.rows).flatten().any(|z| viewer.capture().name(z.name) == "remote test frame"));
        c.call("Profiler.disable", Json::Null).unwrap();
        drop(c);
        wait_for(pairing, |p| p.clients == 0);

        // ---- the session token attaches the next time, with no code ----
        let (mut again, info, new_session) = Client::connect_remote(&address, &Auth::Session(&session)).expect("the session attaches");
        assert_eq!(info.get("app").as_str(), Some("remote-test"));
        assert!(new_session.is_none(), "a session makes no new session");
        assert!(again.call("Inspector.getInfo", Json::Null).is_ok());
        // a token the app never gave is not known (and is no wrong try)
        let err = Client::connect_remote(&address, &Auth::Session(&[7; 16])).err().unwrap();
        assert!(err.starts_with("unknown session"), "{err}");
        assert_eq!(shown(pairing).locked, None);
    });
}

#[test]
fn wrong_codes_are_limited() {
    serve_while(options("limit"), |pairing| {
        let first = shown(pairing);
        let address = first.address.to_string();
        let wrong = if first.code == "123456" { "654321" } else { "123456" };
        for i in 0..5 {
            assert_eq!(shown(pairing).locked, None, "try {i}");
            assert_eq!(Client::connect_remote(&address, &Auth::Code(wrong)).err().unwrap(), "wrong pairing code");
        }
        // five wrong tries: a new code, and nobody pairs for a while
        let locked = wait_for(pairing, |p| p.locked.is_some());
        assert_ne!(locked.code, first.code);
        assert!(locked.locked.unwrap() > Duration::from_secs(20) && locked.locked.unwrap() <= Duration::from_secs(30), "{locked:?}");
        // not with the old code, and not with the new one either
        for code in [&first.code, &locked.code] {
            let err = Client::connect_remote(&address, &Auth::Code(code)).err().unwrap();
            assert!(err.starts_with("too many wrong pairing codes"), "{err}");
        }
        assert_eq!(shown(pairing).clients, 0);
    });
}

#[test]
fn the_remote_listener_alone_is_a_server_and_all_addresses_are_refused() {
    // no local socket and no endpoint file: what a phone has
    let dir = temp_dir("alone");
    let options = ServerOptions { app: "phone".into(), mode: "debug".into(), dir: Some(dir.clone()), remote: Some(Remote::usb(0)), no_local: true, ..Default::default() };
    serve_while(options, |pairing| {
        assert!(!dir.exists(), "no inspection folder was made");
        let p = shown(pairing);
        let (mut c, info, _) = Client::connect_remote(&p.address.to_string(), &Auth::Code(&p.code)).unwrap();
        assert_eq!(info.get("app").as_str(), Some("phone"));
        assert!(c.call("Renderfi.snapshot", Json::Null).unwrap().get("snapshot").as_str().unwrap().contains("Hello"));
    });
    // nothing to listen on is an error
    let nothing = ServerOptions { app: "phone".into(), dir: Some(dir.clone()), no_local: true, ..Default::default() };
    assert!(Server::start(nothing).is_err());
    // the listener binds one address: "all of them" is refused, and the
    // server then has its local socket only
    let all = ServerOptions { app: "desk".into(), dir: Some(dir.clone()), remote: Some(Remote { bind: "0.0.0.0".parse().unwrap(), port: 0 }), ..Default::default() };
    let server = Server::start(all).expect("the local socket");
    assert!(server.has_local() && server.pairing().is_none());
    assert!(server.remote_error().unwrap().contains("one address"), "{:?}", server.remote_error());
    // a port that is taken: the same, with the reason
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy = ServerOptions { app: "desk2".into(), dir: Some(temp_dir("busy")), remote: Some(Remote::usb(taken.local_addr().unwrap().port())), ..Default::default() };
    let server = Server::start(busy).expect("the local socket");
    assert!(server.pairing().is_none() && server.remote_error().is_some());
    // without `remote` in the options nothing listens on TCP at all
    let plain = Server::start(ServerOptions { app: "desk3".into(), dir: Some(temp_dir("plain")), ..Default::default() }).unwrap();
    assert!(plain.pairing().is_none() && plain.remote_error().is_none());
}

#[test]
fn a_tool_keeps_the_session_and_asks_for_the_code_once() {
    // (the tools keep sessions in the inspection folder: a folder of this test)
    let dir = temp_dir("sessions");
    rf_util::env::set("RF_INSPECT_DIR", dir.to_str());
    serve_while(options("tool"), |pairing| {
        let p = shown(pairing);
        let address = p.address.to_string();
        // no code given: the tool asks
        let mut asked = 0;
        let (c, _) = Client::connect_device(&address, None, &mut || {
            asked += 1;
            Some(shown(pairing).code)
        })
        .expect("paired");
        assert_eq!(asked, 1);
        drop(c);
        let file = dir.join("remote-sessions.json");
        let text = std::fs::read_to_string(&file).expect("the session is kept");
        assert!(text.contains(&address), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // the next connection needs no code
        let (mut c, info) = Client::connect_device(&address, None, &mut || panic!("the code is not asked for again")).expect("the session");
        assert_eq!(info.get("app").as_str(), Some("remote-test"));
        assert!(c.call("Inspector.getInfo", Json::Null).is_ok());
        drop(c);
        // the code of the first pairing again (a script that always gives
        // --code): it works no more, but the kept session comes first, so
        // this is no wrong try
        let (c, _) = Client::connect_device(&address, Some(&p.code), &mut || None).expect("the session, not the old code");
        drop(c);
        assert_eq!(shown(pairing).locked, None);
        // a session the app does not know (the app started again): the tool asks again and keeps the new one
        std::fs::write(&file, format!(r#"{{"{address}":"000102030405060708090a0b0c0d0e0f"}}"#)).unwrap();
        let mut asked = 0;
        let (c, _) = Client::connect_device(&address, None, &mut || {
            asked += 1;
            Some(shown(pairing).code)
        })
        .expect("paired again");
        assert_eq!(asked, 1);
        drop(c);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("000102030405"));
        // nobody to ask: an error that says what is needed
        std::fs::remove_file(&file).unwrap();
        let err = Client::connect_device(&address, None, &mut || None).err().unwrap();
        assert!(err.contains("pairing code"), "{err}");
    });
    rf_util::env::set("RF_INSPECT_DIR", None);
}

/// A forward with nothing behind it (iproxy or adb forward while the app
/// does not listen on the device: it is in the background, or started
/// without RF_INSPECT=remote) takes the connection and ends it at once.
/// The tool says what to check, not only "connection reset by peer".
#[test]
fn a_forward_with_no_app_behind_it_says_what_to_check() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let forward = std::thread::spawn(move || {
        // like iproxy: take the connection, find nothing on the device, end it
        let (stream, _) = listener.accept().unwrap();
        drop(stream);
    });
    let err = Client::connect_remote(&address.to_string(), &Auth::Code("123456")).err().expect("nothing answers");
    forward.join().unwrap();
    let port = address.port();
    assert!(err.starts_with(&format!("Nothing answered on the device's port {port}.")), "{err}");
    assert!(err.contains("foreground") && err.contains("RF_INSPECT=remote") && err.contains("pairing code"), "{err}");

    // nothing at all on the port (no forward runs): the same text
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let err = Client::connect_remote(&free.to_string(), &Auth::Code("123456")).err().expect("refused");
    assert!(err.starts_with(&format!("Nothing answered on the device's port {}.", free.port())), "{err}");
}
