//! The developer tools as add-ins, with the inspector and the inspection
//! protocol, on the headless backend: a client on another thread drives
//! the app through the app's own event path, the inspector's own window
//! comes and goes, and none of the inspector's work is on the app's lane.
//! The app's loop has no line for the tools: a frame clock and a renderer.

use renderfi::{Mode, Ui};
use rf_app::rf_inspect::{Client, Endpoint, Json};
use rf_app::tools::{Protocol, Tools, with_inspector};
use rf_app::{FrameClock, Renderer};
use rf_platform as pf;
use rf_trace::LaneKind;
use std::time::{Duration, Instant};

const W: u32 = 640;
const H: u32 = 400;

const MARKUP: &str = r##"<box id="app" style="flex-direction: column; gap: 8; padding: 10; background-color: #204060">
  <style>.btn { padding: 6 12; background-color: #335577 }</style>
  <box id="save" class="btn" role="button" label="Save" on-click="file.save"><text>Save</text></box>
  <input id="name" label="Name" style="width: 200"/>
</box>"##;

struct App {
    platform: pf::Platform,
    renderer: Renderer,
    window: pf::Window,
    ui: Ui,
    clock: FrameClock,
    /// The actions the app's own event handling got.
    actions: Vec<String>,
}

impl App {
    fn new() -> App {
        let mut platform = pf::Platform::headless();
        let window = platform.create_window(&pf::WindowDesc { width: W, height: H, ..Default::default() }).unwrap();
        let renderer = Renderer::new(&window);
        let mut ui = Ui::with_threads(1);
        ui.set_mode(Mode::Debug);
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        ui.update(W as f32, H as f32);
        // (the tests run as a release build: there the app has to say yes)
        rf_app::tools::install_with(&mut ui, Tools { protocol: Protocol::LocalOnlyInRelease, ..Tools::default() });
        rf_app::tools::set_app_name(&mut ui, "host-test");
        App { platform, renderer, window, ui, clock: FrameClock::unpaced(), actions: Vec::new() }
    }

    /// One turn of an app's loop, as the guide writes it: no line for
    /// the tools.
    fn turn(&mut self) {
        let timeout = self.clock.timeout().unwrap_or(Duration::from_millis(2)).min(Duration::from_millis(2));
        for event in self.platform.wait_events(Some(timeout)) {
            if self.clock.event(self.window.id(), &event) {
                continue;
            }
            assert_eq!(event.window(), self.window.id(), "an event of a tool's window reached the app");
            if let Some(input) = rf_app::map_event(&event) {
                // (a real app looks at its shortcuts here)
                if matches!(event, pf::Event::Text { .. }) && self.ui.editing().is_none() {
                    continue;
                }
                self.actions.extend(self.ui.input(input).iter().map(|a| a.name.to_string()));
            }
        }
        if self.clock.begin(&mut self.window, &mut self.renderer, &mut self.ui) {
            let drew = self.ui.needs_render(W as f32, H as f32);
            if drew {
                self.renderer.draw(&mut self.ui, &mut self.window, W, H, 1.0).unwrap();
            }
            self.clock.end(&mut self.window, &mut self.renderer, &self.ui, drew);
        }
    }

    /// Run the app's loop while `script` talks to it from another thread.
    fn run_while<T: Send>(&mut self, script: impl FnOnce(Endpoint) -> T + Send) -> T {
        self.turn(); // (the first frame starts the server)
        let endpoint = rf_app::tools::endpoint(&mut self.ui).expect("the protocol is on");
        std::thread::scope(|s| {
            let client = s.spawn(move || script(endpoint));
            let started = Instant::now();
            while !client.is_finished() {
                assert!(started.elapsed() < Duration::from_secs(60), "the client script hangs");
                self.turn();
            }
            client.join().expect("the client script")
        })
    }
}

fn obj(pairs: &[(&str, Json)]) -> Json {
    Json::obj(pairs.iter().cloned())
}

/// The environment is the process's: the protocol is asked for here, in a
/// folder of this test. (One test in this file, so nothing else reads it.)
fn ask_for_the_protocol() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-tool-host-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // SAFETY: no other thread of this test binary runs yet.
    unsafe {
        std::env::set_var("RF_INSPECT", "1");
        std::env::set_var("RF_INSPECT_DIR", &dir);
    }
    dir
}

#[test]
fn a_client_drives_the_app_and_the_inspector_keeps_to_its_lane() {
    let dir = ask_for_the_protocol();
    rf_trace::set_thread_name("app-main");
    let mut app = App::new();

    // ---- a remote client: find, click and type through the app's event path ----
    let list_dir = dir.clone();
    let name = app.run_while(move |endpoint| {
        let found = rf_app::rf_inspect::list(&list_dir);
        assert_eq!((found.len(), found[0].app.as_str(), found[0].mode.as_str()), (1, "host-test", "debug"));
        let (mut c, info) = Client::connect(&endpoint).unwrap();
        assert_eq!(info.get("app").as_str(), Some("host-test"));
        c.call("Renderfi.click", obj(&[("role", "button".into()), ("name", "Save".into())])).unwrap();
        c.call("Renderfi.type", obj(&[("role", "textbox".into()), ("name", "Name".into()), ("text", "Ada".into())])).unwrap();
        // the answer came after the app handled the input: the text is there
        let node = c.call("DOM.querySelector", obj(&[("selector", "#name".into())])).unwrap();
        let props = c.call("Renderfi.getProperties", obj(&[("nodeId", node.get("nodeId").clone())])).unwrap();
        let text = props.get("properties").items().iter().find(|p| p.get("name").as_str() == Some("text")).unwrap().get("value").clone();
        // a remote pick opens the inspector with the picked node
        c.call("Overlay.setInspectMode", obj(&[("mode", "searchForNode".into())])).unwrap();
        c.call("Renderfi.click", obj(&[("selector", "#save".into())])).unwrap();
        text.as_str().unwrap().to_string()
    });
    assert_eq!(name, "Ada");
    assert_eq!(app.actions, ["file.save"], "the click went through the app's own handling, the pick did not");
    for _ in 0..3 {
        app.turn();
    }
    let save = app.ui.find("save").unwrap();
    let (open, picked) = with_inspector(&mut app.ui, |i, _| (i.tool.tool.is_open(), i.tool.tool.selected())).unwrap();
    assert!(open, "the pick opened the inspector");
    let picked = picked.expect("a node is selected");
    assert!(picked == save || app.ui.context().tree().is_ancestor(save, picked));

    // ---- the inspector in its own window: its work is on its own lane ----
    let mut collector = rf_trace::Collector::new(10.0);
    rf_trace::set_enabled(true);
    with_inspector(&mut app.ui, |i, ui| i.tool.tool.set_mode(ui, rf_app::rf_tool::Mode::Window)).unwrap().unwrap();
    for i in 0..10 {
        // the app changes: the inspector follows
        app.ui.set(save, "label", format!("Save {i}")).unwrap();
        app.ui.set_time(app.ui.now() + 0.2);
        app.turn();
        std::thread::sleep(Duration::from_millis(17));
    }
    let id = with_inspector(&mut app.ui, |i, _| i.window().map(|w| w.id())).unwrap().expect("the inspector's window");
    assert!(rf_app::tools::with_profiler(&mut app.ui, |p, _| p.window().is_none()).unwrap(), "the profiler has no window");
    collector.collect();
    let capture = collector.capture();
    let main = capture.threads.iter().find(|t| t.name == "app-main").expect("the app's lane");
    let tool = capture.threads.iter().find(|t| t.kind == LaneKind::Tool && t.name == "inspector").expect("the inspector's lane");
    let names = |t: &rf_trace::Thread| t.rows.iter().flatten().map(|z| capture.name(z.name).to_string()).collect::<Vec<_>>();
    let (on_main, on_tool) = (names(main), names(tool));
    assert!(on_tool.iter().any(|n| n == "inspector.frame") && on_tool.iter().any(|n| n == "tool.window"), "{on_tool:?}");
    assert!(on_tool.iter().any(|n| n == "ui.update"), "the panel's own layout is on its lane");
    assert!(on_main.iter().all(|n| !n.starts_with("inspector") && n != "tool.window"), "inspector zones on the app's lane: {on_main:?}");
    rf_trace::set_enabled(false);

    // closing the window closes the inspector; the app never sees the window's events
    app.platform.inject(pf::Event::CloseRequested { window: id });
    app.turn();
    assert!(with_inspector(&mut app.ui, |i, _| !i.tool.tool.is_open() && i.window().is_none()).unwrap());
    assert!(app.ui.highlight().is_none());
    drop(app);
    assert!(rf_app::rf_inspect::list(&dir).is_empty(), "the endpoint file went with the app");
    let _ = std::fs::remove_dir_all(&dir);
}
