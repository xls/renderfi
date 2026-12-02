//! The inspector for an app in another process, headless: the app runs on
//! a thread of its own with the protocol's socket in a temp folder, the
//! remote inspector connects to it like `rf-inspect-ui` does.

use renderfi::{Input, Key, Mode, Modifiers, NodeId, PointerButton};
use rf_inspect::{Agent, Server, ServerOptions};
use rf_inspector::RemoteInspector;
use rf_testkit::TestApp;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; gap: 8; padding: 12; width: 100%; height: 100%; background-color: #202428">
  <style>
    .primary { padding: 6 14; background-color: #3366ff }
    .fade { width: 60; height: 16; background-color: #ff6633; transition: opacity 40s linear }
    .fade.out { opacity: 0 }
  </style>
  <button id="save" class="primary" on-click="file.save"><text>Save</text></button>
  <box id="fade" class="fade"/>
  <box id="spare" style="width: 80; height: 30; background-color: #445566"/>
</box>"##;

const APP_SIZE: (f32, f32) = (320.0, 240.0);
const WINDOW: (f32, f32) = (1000.0, 700.0);

/// The app: its own thread, its own UI, serving the protocol until `stop`.
/// The names of the actions it saw go to `actions`.
fn run_app(dir: std::path::PathBuf, stop: Arc<AtomicBool>, actions: Arc<Mutex<Vec<String>>>) {
    let mut ui = TestApp::widgets_ui();
    ui.set_mode(Mode::Debug);
    let mut app = TestApp::with_widgets(ui, MARKUP, APP_SIZE);
    let options = ServerOptions { app: "remote-test".into(), mode: "debug".into(), dir: Some(dir), tcp: false, ..Default::default() };
    let mut agent = Agent::new(&options.app);
    let mut server = Server::start(options).expect("the server starts");
    while !stop.load(Ordering::Acquire) {
        server.serve(&mut agent, &mut app.ui);
        // as an app's loop does: inspect mode takes the pointer first
        for input in agent.take_inputs() {
            if !agent.pick_event(&mut app.ui, &input) {
                app.send(input);
            }
        }
        actions.lock().unwrap().extend(app.take_log().into_iter().map(|a| a.name.to_string()));
        app.frame();
        std::thread::sleep(Duration::from_millis(1));
    }
}

struct Remote {
    ins: RemoteInspector,
}

impl Remote {
    /// Turns of the tool's loop until `done` holds (at most 5 seconds).
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut RemoteInspector) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.ins.frame(WINDOW.0, WINDOW.1);
            if done(&mut self.ins) {
                return;
            }
            assert!(Instant::now() < deadline, "timeout: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn texts(&self, class: &str) -> Vec<String> {
        let ui = self.ins.ui();
        ui.find_by_class(class).into_iter().map(|n| ui.text_content(n).trim().to_string()).collect()
    }

    fn part(&self, class: &str, text: Option<&str>) -> NodeId {
        let ui = self.ins.ui();
        ui.find_by_class(class).into_iter().find(|&n| text.is_none_or(|t| ui.text_content(n).trim() == t)).unwrap_or_else(|| panic!("no .{class} {text:?}: {:?}", self.texts(class)))
    }

    fn click_xy(&mut self, x: f32, y: f32) {
        for input in [Input::PointerMove { x, y }, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, Input::PointerUp { x, y, button: PointerButton::Primary }] {
            self.ins.event(&input);
            self.ins.frame(WINDOW.0, WINDOW.1);
        }
    }

    fn click(&mut self, class: &str, text: Option<&str>) {
        let r = self.ins.ui().screen_rect(self.part(class, text)).expect("on screen");
        self.click_xy(r.x + r.width / 2.0, r.y + r.height / 2.0);
    }

    /// The window point of an app point (the picture is scaled).
    fn on_picture(&self, x: f32, y: f32) -> (f32, f32) {
        let r = self.ins.ui().screen_rect(self.ins.node("picture").unwrap()).unwrap();
        let scale = r.width / APP_SIZE.0;
        (r.x + x * scale, r.y + y * scale)
    }

    fn call(&mut self, method: &str, params: rf_inspect::Json) -> rf_inspect::Json {
        self.ins.link().client().call(method, params).unwrap()
    }
}

#[test]
fn the_inspector_inspects_an_app_over_the_socket() {
    let dir = std::env::temp_dir().join(format!("rf-inspector-remote-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let stop = Arc::new(AtomicBool::new(false));
    let actions = Arc::new(Mutex::new(Vec::new()));
    let app = {
        let (dir, stop, actions) = (dir.clone(), stop.clone(), actions.clone());
        std::thread::spawn(move || run_app(dir, stop, actions))
    };
    // the app writes its endpoint file
    let deadline = Instant::now() + Duration::from_secs(10);
    let endpoint = loop {
        if let Some(e) = rf_inspect::list(&dir).into_iter().next() {
            break e;
        }
        assert!(Instant::now() < deadline, "the app does not serve");
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut r = Remote { ins: RemoteInspector::connect(&endpoint).expect("connect") };
    assert_eq!(r.ins.info().get("app").as_str(), Some("remote-test"));

    // the tree shows the app's nodes, the picture the app's pixels
    r.until("the tree", |ins| ins.ui().find_by_class("ins-row").len() >= 2);
    assert!(r.texts("ins-tag").iter().any(|t| t == "box"), "{:?}", r.texts("ins-tag"));
    r.until("the picture", |ins| ins.picture().width > 0);
    let (pw, ph) = (r.ins.picture().width, r.ins.picture().height);
    assert_eq!((pw, ph), (APP_SIZE.0 as u32, APP_SIZE.1 as u32), "the app fits at scale 1");
    assert!(r.ins.picture().pixels.contains(&0xFF20_2428), "the app's background is in the picture");
    let first_frame = r.ins.picture().frame;

    // a click on the picture is a click in the app
    let save = r.call("DOM.querySelector", rf_inspect::Json::obj([("selector", "#save".into())])).get("nodeId").as_u64().unwrap();
    let b = r.call("DOM.getBoxModel", rf_inspect::Json::obj([("nodeId", save.into())]));
    let q: Vec<f32> = b.get("model").get("border").items().iter().map(|v| v.as_f64().unwrap() as f32).collect();
    let (cx, cy) = ((q[0] + q[2]) / 2.0, (q[1] + q[5]) / 2.0);
    let (x, y) = r.on_picture(cx, cy);
    r.click_xy(x, y);
    let seen = actions.clone();
    r.until("the app saw the click", |_| seen.lock().unwrap().iter().any(|a| a == "file.save"));

    // Pick, then a click on the picture: the panel selects that node
    r.click("ins-pick", None);
    r.until("pick mode", |ins| ins.link().client().call("Inspector.getVersions", rf_inspect::Json::Null).unwrap().get("pickMode").as_bool() == Some(true));
    let before = actions.lock().unwrap().len();
    r.click_xy(x, y);
    r.until("the pick selects the button", |ins| ins.selected().is_some_and(|n| n.0 == save || ins.link().client().call("Renderfi.getAncestors", rf_inspect::Json::obj([("nodeId", n.0.into())])).unwrap().get("nodes").items().iter().any(|a| a.get("nodeId").as_u64() == Some(save))));
    assert_eq!(actions.lock().unwrap().len(), before, "the pick's click did not reach the app");
    r.until("the styles of the picked node", |ins| {
        let ui = ins.ui();
        ui.find_by_class("ins-selector").into_iter().any(|n| ui.text_content(n).contains("primary") || ui.text_content(n).contains("element.style"))
    });

    // a live edit from the panel's console changes the app; only the box that changed comes again
    r.click("ins-tab", Some("Console"));
    let field = r.ins.ui().find_by_class("ins-eval").first().copied().unwrap();
    let input = r.ins.ui().context().node(field).unwrap().children.iter().copied().find(|&c| r.ins.ui().has_class(c, "ins-field")).unwrap();
    let fr = r.ins.ui().screen_rect(input).unwrap();
    r.click_xy(fr.x + 10.0, fr.y + fr.height / 2.0);
    r.ins.event(&Input::Text(format!("CSS.setProperty {{\"styleId\": \"node:{save}\", \"name\": \"background-color\", \"value\": \"#00ff00\"}}")));
    r.ins.event(&Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    r.until("the green button in the picture", |ins| ins.picture().pixels.contains(&0xFF00_FF00));
    assert!(r.ins.picture().frame > first_frame);
    let part = r.call("Page.captureFrame", rf_inspect::Json::obj([("scale", 1.0.into()), ("since", r.ins.picture().frame.into())]));
    assert_eq!(part.get("unchanged").as_bool(), Some(true), "nothing changed since the frame the tool has: {part}");
    assert!(r.texts("ins-log-text").iter().any(|t| t.contains("editId")), "the call's result: {:?}", r.texts("ins-log-text"));

    // the app's log lines and its animations reach the remote panel
    let fade = r.call("DOM.querySelector", rf_inspect::Json::obj([("selector", "#fade".into())])).get("nodeId").clone();
    r.call("DOM.setAttributeValue", rf_inspect::Json::obj([("nodeId", fade), ("name", "class".into()), ("value", "fade out".into())]));
    r.click("ins-tab", Some("Animations"));
    r.until("the transition", |ins| ins.ui().find_by_class("ins-anim").len() == 1);
    r.click("ins-btn", Some("0.25x"));
    let clock = r.call("Animation.getPlaybackState", rf_inspect::Json::Null);
    assert_eq!(clock.get("playbackRate").as_f64(), Some(0.25));

    stop.store(true, Ordering::Release);
    app.join().unwrap();
    // the app is gone: the tool says so
    r.until("the broken connection", |ins| ins.broken().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
