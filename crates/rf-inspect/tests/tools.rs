//! The domains the inspector's extra tools use, over a real socket: the
//! animations and their clock, the log, the picture for a remote tool,
//! and what a remote inspector asks to follow the app.

use renderfi::Mode;
use rf_inspect::{Agent, Client, Endpoint, FrameBuffer, Json, Server, ServerOptions};
use rf_testkit::TestApp;
use std::path::PathBuf;
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; gap: 6; padding: 10; background-color: #202020">
  <style>
    @keyframes spin { from { opacity: 1 } to { opacity: 0.5 } }
    .spinner { width: 40; height: 40; background-color: #3366ff; animation: spin 4s linear infinite }
    .fade { width: 40; height: 20; background-color: #ff6633; opacity: 1; transition: opacity 50s ease-out }
    .fade.out { opacity: 0 }
  </style>
  <box id="spinner" class="spinner"/>
  <box id="fade" class="fade"/>
  <box id="holder"><text id="label">Hello</text></box>
</box>"##;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-inspect-tools-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The app serves the protocol on this thread while `script` runs as a
/// client on another one.
fn serve_while<T: Send>(app: &mut TestApp, dir: &std::path::Path, script: impl FnOnce(Endpoint) -> T + Send) -> T {
    let options = ServerOptions { app: "tools-test".into(), mode: "debug".into(), dir: Some(dir.to_path_buf()), tcp: false, ..Default::default() };
    let mut agent = Agent::new(&options.app);
    let mut server = Server::start(options).expect("the server starts");
    let endpoint = server.endpoint().clone();
    std::thread::scope(|s| {
        let client = s.spawn(move || script(endpoint));
        let started = Instant::now();
        while !client.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(60), "the client script hangs");
            server.serve(&mut agent, &mut app.ui);
            for input in agent.take_inputs() {
                if !agent.pick_event(&mut app.ui, &input) {
                    app.send(input);
                }
            }
            app.frame();
            std::thread::sleep(Duration::from_millis(1));
        }
        client.join().expect("the client script")
    })
}

fn obj(pairs: &[(&str, Json)]) -> Json {
    Json::obj(pairs.iter().cloned())
}

fn id_of(c: &mut Client, selector: &str) -> Json {
    c.call("DOM.querySelector", obj(&[("selector", selector.into())])).unwrap().get("nodeId").clone()
}

#[test]
fn animations_log_frames_and_versions_round_trip() {
    let dir = temp_dir("all");
    let mut ui = TestApp::widgets_ui();
    ui.set_mode(Mode::Debug);
    let mut app = TestApp::with_widgets(ui, MARKUP, (200.0, 160.0));
    serve_while(&mut app, &dir, |endpoint| {
        let (mut c, _) = Client::connect(&endpoint).unwrap();

        // ---- animations ----
        let fade = id_of(&mut c, "#fade");
        c.call("DOM.setAttributeValue", obj(&[("nodeId", fade.clone()), ("name", "class".into()), ("value", "fade out".into())])).unwrap();
        // (the transition starts in the app's next frame)
        let deadline = Instant::now() + Duration::from_secs(5);
        let list = loop {
            let list = c.call("Animation.getAnimations", Json::Null).unwrap();
            if list.get("animations").items().len() == 2 || Instant::now() > deadline {
                break list;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let all = list.get("animations").items();
        assert_eq!(all.len(), 2, "{list}");
        let spin = all.iter().find(|a| a.get("kind").as_str() == Some("animation")).unwrap();
        assert_eq!((spin.get("name").as_str(), spin.get("iterations"), spin.get("easing").as_str(), spin.get("playState").as_str()), (Some("spin"), &Json::Null, Some("linear"), Some("running")));
        assert_eq!(spin.get("source").get("selector").as_str(), Some(".spinner"), "the rule that gives it: {spin}");
        assert!(spin.get("source").get("line").as_u64().is_some(), "{spin}");
        assert_eq!(spin.get("keyframesLine").as_u64(), Some(3));
        let tr = all.iter().find(|a| a.get("kind").as_str() == Some("transition")).unwrap();
        assert_eq!((tr.get("name").as_str(), tr.get("from").as_str(), tr.get("to").as_str(), tr.get("nodeId")), (Some("opacity"), Some("1"), Some("0"), &fade));
        assert_eq!(tr.get("curve").get("points").items().len(), 4);
        // only one node's
        let one = c.call("Animation.getAnimations", obj(&[("nodeId", fade.clone())])).unwrap();
        assert_eq!(one.get("animations").items().len(), 1);
        // the clock: slow, paused, moved, replayed
        let state = c.call("Animation.setPlaybackRate", obj(&[("playbackRate", 0.25.into())])).unwrap();
        assert_eq!((state.get("playbackRate").as_f64(), state.get("paused").as_bool()), (Some(0.25), Some(false)));
        let state = c.call("Animation.pause", Json::Null).unwrap();
        assert_eq!(state.get("paused").as_bool(), Some(true));
        let t = state.get("time").as_f64().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(c.call("Animation.getPlaybackState", Json::Null).unwrap().get("time").as_f64(), Some(t), "a paused clock stands");
        let start = tr.get("startTime").as_f64().unwrap();
        let state = c.call("Animation.seek", obj(&[("time", (start + 25.0).into())])).unwrap();
        assert_eq!(state.get("time").as_f64(), Some(start + 25.0));
        let moved = c.call("Animation.getAnimations", obj(&[("nodeId", fade.clone())])).unwrap();
        let p = moved.get("animations").items()[0].get("progress").as_f64().unwrap();
        assert!((p - 0.5).abs() < 1e-3, "half of 50 s: {p}");
        c.call("Animation.replay", obj(&[("nodeId", fade.clone())])).unwrap();
        let replayed = c.call("Animation.getAnimations", obj(&[("nodeId", fade.clone())])).unwrap();
        assert_eq!(replayed.get("animations").items()[0].get("progress").as_f64(), Some(0.0));
        assert!(c.call("Animation.setPlaybackRate", obj(&[("playbackRate", 0.0.into())])).is_err());
        c.call("Animation.pause", obj(&[("paused", false.into())])).unwrap();

        // ---- the log ----
        c.call("Log.enable", Json::Null).unwrap();
        rf_util::log_info!("tools-test", "hello from the app {}", 7);
        rf_util::log_warn!("tools-test", "theme.css:12:5: unknown property 'colr'");
        let got = c.call("Log.getEntries", obj(&[("text", "tools-test".into())])).unwrap();
        let lines = got.get("entries").items();
        assert_eq!(lines.len(), 2, "{got}");
        assert_eq!((lines[0].get("level").as_str(), lines[0].get("text").as_str()), (Some("info"), Some("hello from the app 7")));
        assert_eq!((lines[1].get("file").as_str(), lines[1].get("line").as_u64(), lines[1].get("column").as_u64()), (Some("theme.css"), Some(12), Some(5)));
        let warnings = c.call("Log.getEntries", obj(&[("text", "tools-test".into()), ("level", "warn".into())])).unwrap();
        assert_eq!(warnings.get("entries").items().len(), 1);
        let since = lines[1].get("seq").as_u64().unwrap();
        assert!(c.call("Log.getEntries", obj(&[("since", since.into()), ("text", "tools-test".into())])).unwrap().get("entries").items().is_empty());
        // a warning of the UI comes as a line of the source "ui"; lines come as events
        let label = id_of(&mut c, "#label");
        c.call("CSS.setProperty", obj(&[("styleId", format!("node:{}", label.as_u64().unwrap()).into()), ("name", "animation".into()), ("value", "colr-tools-test 1s".into())])).unwrap();
        rf_util::log_error!("tools-test", "an event line");
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut event, mut warning) = (None, None);
        while (event.is_none() || warning.is_none()) && Instant::now() < deadline {
            let Some(e) = c.next_event(Duration::from_millis(50)).unwrap() else { continue };
            let p = e.get("params");
            if e.get("method").as_str() != Some("Log.entryAdded") {
                continue;
            }
            if p.get("text").as_str() == Some("an event line") {
                event = Some(p.clone());
            } else if p.get("text").as_str().is_some_and(|t| t.contains("colr-tools-test")) {
                warning = Some(p.clone());
            }
        }
        assert_eq!(event.expect("a Log.entryAdded event").get("level").as_str(), Some("error"));
        let warning = warning.expect("the UI's warning as a log line");
        assert_eq!((warning.get("level").as_str(), warning.get("source").as_str()), (Some("warn"), Some("ui")));

        // ---- what a remote inspector follows ----
        let v1 = c.call("Inspector.getVersions", Json::Null).unwrap();
        assert!(v1.get("root").as_u64().unwrap() > 0 && v1.get("pickMode").as_bool() == Some(false), "{v1}");
        let anc = c.call("Renderfi.getAncestors", obj(&[("nodeId", label.clone())])).unwrap();
        let ids: Vec<u64> = anc.get("nodes").items().iter().map(|n| n.get("nodeId").as_u64().unwrap()).collect();
        assert_eq!((ids.len(), ids[0], ids[2], anc.get("attached").as_bool()), (3, label.as_u64().unwrap(), v1.get("root").as_u64().unwrap(), Some(true)));

        // ---- the picture: all of it, then only what changed, then nothing ----
        let mut fb = FrameBuffer::default();
        let first = c.call("Page.captureFrame", obj(&[("scale", 0.5.into())])).unwrap();
        assert_eq!((first.get("full").as_bool(), first.get("width").as_u64(), first.get("height").as_u64()), (Some(true), Some(100), Some(80)));
        assert!(fb.apply(&first).unwrap());
        // the animations stand: the next frame of the same picture changes nothing
        c.call("Animation.pause", Json::Null).unwrap();
        let _ = c.call("Page.captureFrame", obj(&[("scale", 0.5.into()), ("since", fb.frame.into())])).map(|j| fb.apply(&j).unwrap()).unwrap();
        let same = c.call("Page.captureFrame", obj(&[("scale", 0.5.into()), ("since", fb.frame.into())])).unwrap();
        assert_eq!(same.get("unchanged").as_bool(), Some(true), "{same}");
        let holder = id_of(&mut c, "#holder");
        c.call("CSS.setProperty", obj(&[("styleId", format!("node:{}", holder.as_u64().unwrap()).into()), ("name", "background-color".into()), ("value", "#00ff00".into())])).unwrap();
        let part = c.call("Page.captureFrame", obj(&[("scale", 0.5.into()), ("since", fb.frame.into())])).unwrap();
        assert_eq!(part.get("full").as_bool(), Some(false), "{part}");
        let (w, h) = (part.get("w").as_u64().unwrap(), part.get("h").as_u64().unwrap());
        assert!(w < 100 && h < 40, "only the box that changed: {w} x {h}");
        assert!(fb.apply(&part).unwrap());
        // the copy is the picture the app draws
        let whole = c.call("Page.captureFrame", obj(&[("scale", 0.5.into())])).unwrap();
        let mut fresh = FrameBuffer::default();
        fresh.apply(&whole).unwrap();
        assert_eq!(fb.pixels, fresh.pixels);
        assert!(fb.pixels.contains(&0xFF00_FF00), "the green box is in it");
    });
    let _ = std::fs::remove_dir_all(&dir);
}
