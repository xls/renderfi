//! `rf-inspect --connect HOST:PORT` and `rf-inspect profile` against a
//! headless app with the remote listener (on 127.0.0.1, as a port
//! forwarded over USB gives it).

use renderfi::{Mode, Ui};
use rf_inspect::{Agent, Json, Remote, Server, ServerOptions};
use std::process::Command;
use std::time::Duration;
use renderfi::time::Instant;

#[test]
fn the_tool_pairs_with_a_code_and_profiles_the_app() {
    let dir = std::env::temp_dir().join(format!("rf-inspect-cli-remote-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Debug);
    let root = ui.load_markup("<box id=\"page\" style=\"width: 300; height: 200\"><text id=\"n\">0</text></box>").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let text = ui.find("n").unwrap();
    let mut agent = Agent::new("cli-phone");
    let options = ServerOptions { app: "cli-phone".into(), mode: "debug".into(), dir: Some(dir.join("app")), remote: Some(Remote::usb(0)), ..Default::default() };
    let mut server = Server::start(options).unwrap();
    let address = server.pairing().expect("the remote listener").address.to_string();
    let mut frame = 0u32;
    // the tool, while the app serves and draws frames; `Err` has what it wrote to stderr
    let mut tool = |ui: &mut Ui, server: &mut Server, args: &[&str]| -> Result<String, String> {
        // (the tool's own folder: its sessions; the app's endpoint file is in another one)
        let mut child = Command::new(env!("CARGO_BIN_EXE_rf-inspect"))
            .env("RF_INSPECT_DIR", dir.join("tool"))
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("the tool starts");
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(40), "rf-inspect {args:?} hangs");
            server.serve(&mut agent, ui);
            {
                rf_trace::zone!("cli.frame");
                frame += 1;
                ui.set(text, "text", frame.to_string().as_str()).unwrap();
                ui.update(300.0, 200.0);
                rf_trace::counter!("cli.frame number", frame);
            }
            rf_trace::frame_mark();
            std::thread::sleep(Duration::from_millis(1));
        }
        let out = child.wait_with_output().unwrap();
        if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    };

    // no code, and nobody at a terminal to ask: the tool says what it needs
    let err = tool(&mut ui, &mut server, &["--connect", &address, "info"]).unwrap_err();
    assert!(err.contains("pairing code") && err.contains("--code"), "{err}");
    // a wrong code
    let code = server.pairing().unwrap().code;
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let err = tool(&mut ui, &mut server, &["--connect", &address, "--code", wrong, "info"]).unwrap_err();
    assert!(err.contains("wrong pairing code"), "{err}");
    // the code the app shows
    let info = tool(&mut ui, &mut server, &["--connect", &address, "--code", &code, "--json", "info"]).unwrap();
    assert_eq!(Json::parse(&info).unwrap().get("app").as_str(), Some("cli-phone"), "{info}");
    // from now on the kept session is enough: no code
    let tree = tool(&mut ui, &mut server, &["--connect", &address, "tree", "2"]).unwrap();
    assert!(tree.contains("#page"), "{tree}");

    // ---- profile: frame times and zones over the remote connection ----
    let profile = tool(&mut ui, &mut server, &["--connect", &address, "profile", "--frames", "20"]).unwrap();
    assert!(profile.starts_with("20 frames: mean "), "{profile}");
    assert!(profile.contains("cli.frame") && profile.contains("counter cli.frame number"), "{profile}");
    assert!(!rf_trace::enabled(), "the tool ended: nobody is subscribed, tracing is off");
    assert_eq!(server.profile_subscribers(), 0);
    let capture_file = dir.join("phone.rftrace");
    let json = tool(&mut ui, &mut server, &["--connect", &address, "--json", "profile", "--frames", "10", "--save", capture_file.to_str().unwrap()]).unwrap();
    let json = Json::parse(&json).unwrap();
    assert_eq!(json.get("frames").items().len(), 10, "{json}");
    assert!(json.get("frames").items().iter().all(|ms| ms.as_f64() > Some(0.0)));
    let zone = json.get("zones").items().iter().find(|z| z.get("name").as_str() == Some("cli.frame")).expect("the zone");
    assert!(zone.get("count").as_u64() >= Some(10) && zone.get("totalMs").as_f64() > Some(0.0), "{zone}");
    // the saved capture is one the profiler loads
    let capture = rf_trace::Capture::load(&capture_file).expect("a capture file");
    assert!(capture.frames.len() >= 10 && capture.zone_count() >= 10);
    // frames and counters only
    let slim = tool(&mut ui, &mut server, &["--connect", &address, "--json", "profile", "--frames", "5", "--no-zones"]).unwrap();
    assert!(Json::parse(&slim).unwrap().get("zones").items().is_empty(), "{slim}");

    // ---- the same command on the local socket (the app's endpoint file) ----
    let mut local = |ui: &mut Ui, server: &mut Server, args: &[&str]| {
        let mut all = vec!["--app", "cli-phone"];
        all.extend(args);
        let mut child = Command::new(env!("CARGO_BIN_EXE_rf-inspect")).env("RF_INSPECT_DIR", dir.join("app")).args(&all).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().expect("the tool starts");
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(40), "rf-inspect {all:?} hangs");
            server.serve(&mut agent, ui);
            {
                rf_trace::zone!("cli.local frame");
                ui.update(300.0, 200.0);
            }
            rf_trace::frame_mark();
            std::thread::sleep(Duration::from_millis(1));
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let profile = local(&mut ui, &mut server, &["profile", "--frames", "8"]);
    assert!(profile.starts_with("8 frames: mean ") && profile.contains("cli.local frame"), "{profile}");
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
