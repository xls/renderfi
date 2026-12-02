//! The protocol over a real socket: a headless app serves it from a
//! folder in the temp directory, and a client on another thread talks to it.

use renderfi::{Mode, Ui, Value};
use rf_inspect::{Agent, Client, Endpoint, Json, METHODS, Server, ServerOptions};
use rf_testkit::TestApp;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; gap: 6; padding: 10">
  <style>
    .bar { flex-direction: row; gap: 6 }
    button { padding: 4 10; background-color: #334455 }
    #save { color: #ffffff }
    .hidden { display: none }
    #list { height: 60; overflow: scroll; flex-direction: column }
    .row { height: 30; flex-shrink: 0 }
  </style>
  <box class="bar">
    <button id="save" on-click="file.save"><text>Save</text></button>
    <button id="reveal" on-click="reveal"><text>Reveal</text></button>
    <button id="off" disabled on-click="never"><text>Off</text></button>
  </box>
  <input id="name" label="Name" text="" style="width: 160"/>
  <box id="panel" class="hidden"><text>Now you see me</text></box>
  <box id="list">
    <box class="row"><text>Row 1</text></box>
    <box class="row"><text>Row 2</text></box>
    <box class="row"><button id="deep" on-click="deep"><text>Deep</text></button></box>
  </box>
</box>"##;

/// A folder of its own for each test.
fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("rf-inspect-test-{}-{name}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn app() -> TestApp {
    let mut ui = TestApp::widgets_ui();
    ui.set_mode(Mode::Debug);
    let mut app = TestApp::with_widgets(ui, MARKUP, (400.0, 300.0));
    // signals for Renderfi.getSignals
    app.ui.set_data("probe.count", 3);
    app.ui.set_computed("probe.double", "probe.count * 2").unwrap();
    app
}

/// Run `script` as a client on another thread while this thread is the
/// app: it serves the protocol between frames and feeds queued input
/// through the app, as an app's loop does. Returns the names of the
/// actions the app saw, and the script's result.
fn serve_while<T: Send>(app: &mut TestApp, options: ServerOptions, script: impl FnOnce(Endpoint) -> T + Send) -> (Vec<String>, T) {
    let mut agent = Agent::new(&options.app);
    let mut server = Server::start(options).expect("the server starts");
    let endpoint = server.endpoint().clone();
    let mut actions = Vec::new();
    let mut reveal_at: Option<Instant> = None;
    let result = std::thread::scope(|s| {
        let client = s.spawn(move || script(endpoint));
        let started = Instant::now();
        while !client.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(60), "the client script hangs");
            server.serve(&mut agent, &mut app.ui);
            for input in agent.take_inputs() {
                // (inspect mode takes the pointer before the app, as in an app's loop)
                if !agent.pick_event(&mut app.ui, &input) {
                    app.send(input);
                }
            }
            for a in app.take_log() {
                if &*a.name == "reveal" {
                    reveal_at = Some(Instant::now() + Duration::from_millis(40));
                }
                actions.push(a.name.to_string());
            }
            // the app's own work: the panel shows a little after the click
            if reveal_at.is_some_and(|t| Instant::now() >= t) {
                reveal_at = None;
                let panel = app.ui.find("panel").unwrap();
                app.ui.set(panel, "class", "").unwrap();
            }
            app.frame();
            std::thread::sleep(server.timeout().unwrap_or(Duration::from_millis(1)).min(Duration::from_millis(2)));
        }
        client.join().expect("the client script")
    });
    (actions, result)
}

fn obj(pairs: &[(&str, Json)]) -> Json {
    Json::obj(pairs.iter().cloned())
}

fn node_of(client: &mut Client, selector: &str) -> Json {
    let id = client.call("DOM.querySelector", obj(&[("selector", selector.into())])).unwrap().get("nodeId").clone();
    assert_ne!(id.as_u64(), Some(0), "{selector} matches nothing");
    id
}

fn computed(client: &mut Client, node: &Json, name: &str) -> String {
    let style = client.call("CSS.getComputedStyleForNode", obj(&[("nodeId", node.clone())])).unwrap();
    let hit = style.get("computedStyle").items().iter().find(|p| p.get("name").as_str() == Some(name)).unwrap_or_else(|| panic!("no computed {name}"));
    hit.get("value").as_str().unwrap().to_string()
}

#[test]
fn round_trips_over_a_unix_socket() {
    let dir = temp_dir("unix");
    let mut app = app();
    let options = ServerOptions { app: "test-app".into(), mode: "debug".into(), dir: Some(dir.clone()), tcp: false, ..Default::default() };
    let list_dir = dir.clone();
    let (actions, ()) = serve_while(&mut app, options, move |endpoint| {
        // tools find the app in the folder
        let found = rf_inspect::list(&list_dir);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].pid, found[0].app.as_str(), found[0].mode.as_str()), (std::process::id(), "test-app", "debug"));
        assert_eq!(found[0], endpoint);
        #[cfg(unix)]
        assert!(matches!(endpoint.address, rf_inspect::Address::Unix(_)));

        // a wrong token gets nothing
        let wrong = Endpoint { token: "0".repeat(32), ..endpoint.clone() };
        let err = Client::connect(&wrong).err().expect("a wrong token is refused");
        assert!(err.contains("not attached") || err.contains("closed"), "{err}");

        let (mut c, info) = Client::connect(&endpoint).unwrap();
        assert_eq!((info.get("app").as_str(), info.get("mode").as_str(), info.get("sourcePositions").as_bool()), (Some("test-app"), Some("debug"), Some(true)));
        assert_eq!(info.get("viewport").items().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>(), [400.0, 300.0]);
        let methods = c.call("Inspector.getMethods", Json::Null).unwrap();
        assert_eq!(methods.get("methods").items().len(), METHODS.len());

        // ---- the tree ----
        let doc = c.call("DOM.getDocument", obj(&[("depth", (-1i64).into())])).unwrap();
        let root = doc.get("root");
        assert_eq!((root.get("nodeName").as_str(), root.get("childNodeCount").as_u64()), (Some("box"), Some(4)));
        let attrs: Vec<&str> = root.get("attributes").items().iter().filter_map(Json::as_str).collect();
        assert_eq!(attrs, ["id", "root"]);
        assert_eq!(root.get("source").get("line").as_u64(), Some(1));
        let save = node_of(&mut c, "#save");
        let node = c.call("DOM.describeNode", obj(&[("nodeId", save.clone())])).unwrap();
        assert_eq!(node.get("node").get("nodeName").as_str(), Some("button"));
        let all = c.call("DOM.querySelectorAll", obj(&[("selector", "button".into())])).unwrap();
        assert_eq!(all.get("nodeIds").items().len(), 4);
        let source = c.call("DOM.getSource", obj(&[("nodeId", save.clone())])).unwrap();
        assert_eq!((source.get("line").as_u64(), source.get("file").is_null()), (Some(11), true));
        let range = source.get("openTagRange");
        assert_eq!(&MARKUP[range.get("start").as_u64().unwrap() as usize..range.get("end").as_u64().unwrap() as usize], r#"<button id="save" on-click="file.save">"#);
        let model = c.call("DOM.getBoxModel", obj(&[("nodeId", save.clone())])).unwrap();
        let border: Vec<f64> = model.get("model").get("border").items().iter().map(|v| v.as_f64().unwrap()).collect();
        assert_eq!((border.len(), border[0], border[1]), (8, 10.0, 10.0));
        let at = c.call("DOM.getNodeForLocation", obj(&[("x", (border[0] + 1.0).into()), ("y", (border[1] + 1.0).into())])).unwrap();
        assert_eq!(at.get("nodeId"), &save);

        // ---- styles: matched rules, a live edit, the diff, revert ----
        let styles = c.call("CSS.getMatchedStylesForNode", obj(&[("nodeId", save.clone())])).unwrap();
        let rules: Vec<&Json> = styles.get("matchedCSSRules").items().iter().map(|r| r.get("rule")).collect();
        let own: Vec<&&Json> = rules.iter().filter(|r| r.get("styleSheetId").as_str().is_some_and(|s| s.starts_with("markup:"))).collect();
        assert_eq!(own.iter().map(|r| r.get("selectorList").get("text").as_str().unwrap()).collect::<Vec<_>>(), ["button", "#save"]);
        assert_eq!(own[1].get("line").as_u64(), Some(5));
        let style_id = own[1].get("styleId").as_str().unwrap().to_string();
        assert_eq!(computed(&mut c, &save, "color"), "#ffffffff");
        let edit = c.call("CSS.setProperty", obj(&[("styleId", style_id.as_str().into()), ("name", "color".into()), ("value", "#ff0000".into())])).unwrap();
        assert_eq!(computed(&mut c, &save, "color"), "#ff0000ff");
        c.call("CSS.toggleProperty", obj(&[("styleId", own[0].get("styleId").clone()), ("name", "padding".into()), ("disabled", true.into())])).unwrap();
        let edits = c.call("CSS.getEdits", Json::Null).unwrap();
        assert_eq!(edits.get("edits").items().len(), 2);
        assert_eq!(edits.get("edits").items()[0].get("editId"), edit.get("editId"));
        let diff = c.call("CSS.exportDiff", Json::Null).unwrap();
        let diff = diff.get("text").as_str().unwrap();
        assert!(diff.contains("#save {\n-  color: #ffffff;\n+  color: #ff0000;\n}") && diff.contains("-  padding: 4 10;"), "{diff}");
        let bad = c.call("CSS.setProperty", obj(&[("styleId", style_id.as_str().into()), ("name", "colour".into()), ("value", "red".into())]));
        assert!(bad.unwrap_err().contains("colour"));
        // the whole text of a style: what is left out is switched off
        c.call("CSS.setStyleText", obj(&[("styleId", style_id.as_str().into()), ("text", "opacity: 0.5".into())])).unwrap();
        assert_eq!((computed(&mut c, &save, "opacity"), computed(&mut c, &save, "color") == "#ff0000ff"), ("0.5".to_string(), false));
        c.call("CSS.revertAll", Json::Null).unwrap();
        assert_eq!(computed(&mut c, &save, "color"), "#ffffffff");
        assert!(c.call("CSS.getEdits", Json::Null).unwrap().get("edits").items().is_empty());

        // ---- highlight and screenshot ----
        c.call("Overlay.highlightNode", obj(&[("nodeId", save.clone())])).unwrap();
        let shot = c.call("Page.captureScreenshot", Json::Null).unwrap();
        let png = rf_util::json::base64_decode(shot.get("data").as_str().unwrap()).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((shot.get("width").as_u64(), shot.get("height").as_u64()), (Some(400), Some(300)));
        let part = c.call("Page.captureScreenshot", obj(&[("nodeId", save.clone()), ("scale", 2.0.into())])).unwrap();
        assert!((part.get("height").as_f64().unwrap() - model.get("model").get("height").as_f64().unwrap() * 2.0).abs() <= 2.0);
        c.call("Overlay.hideHighlight", Json::Null).unwrap();

        // ---- find, click, type, wait: what an agent does ----
        let found = c.call("Renderfi.find", obj(&[("role", "button".into()), ("name", "Save".into())])).unwrap();
        let nodes = found.get("nodes").items();
        assert_eq!((nodes.len(), nodes[0].get("nodeId") == &save, nodes[0].get("visible").as_bool()), (1, true, Some(true)));
        let snapshot = c.call("Renderfi.snapshot", Json::Null).unwrap();
        let snapshot = snapshot.get("snapshot").as_str().unwrap();
        assert!(snapshot.contains(&format!("- button \"Save\" [ref={}]", save.as_u64().unwrap())), "{snapshot}");
        assert!(snapshot.contains("- button \"Off\" [disabled]") && snapshot.contains("- textbox \"Name\""), "{snapshot}");
        c.call("Renderfi.click", obj(&[("role", "button".into()), ("name", "Save".into())])).unwrap();
        // a disabled button cannot be clicked, and the error says why
        let off = c.call("Renderfi.click", obj(&[("selector", "#off".into())])).unwrap_err();
        assert!(off.contains("disabled"), "{off}");
        assert!(c.call("Renderfi.click", obj(&[("selector", "#nothing".into())])).unwrap_err().contains("finds no element"));
        // an element scrolled out of view is scrolled in first
        c.call("Renderfi.click", obj(&[("text", "Deep".into())])).unwrap();
        // typing into a field found by its role and name
        c.call("Renderfi.type", obj(&[("role", "textbox".into()), ("name", "Name".into()), ("text", "Cube".into())])).unwrap();
        c.call("Renderfi.press", obj(&[("key", "Shift+Tab".into())])).unwrap();
        let name = node_of(&mut c, "#name");
        let attrs = c.call("DOM.getAttributes", obj(&[("nodeId", name.clone())])).unwrap();
        let attrs: Vec<&str> = attrs.get("attributes").items().iter().filter_map(Json::as_str).collect();
        assert!(attrs.windows(2).any(|w| w == ["text", "Cube"]), "{attrs:?}");
        // waiting: the panel shows some time after the click; the app runs on meanwhile
        let hidden = c.call("Renderfi.waitFor", obj(&[("selector", "#panel".into()), ("timeout", 30u32.into())])).unwrap_err();
        assert!(hidden.contains("timeout"), "{hidden}");
        c.call("Renderfi.click", obj(&[("selector", "#reveal".into())])).unwrap();
        let shown = c.call("Renderfi.waitFor", obj(&[("selector", "#panel".into()), ("timeout", 5000u32.into())])).unwrap();
        assert_eq!(shown.get("count").as_u64(), Some(1));
        c.call("Renderfi.waitFor", obj(&[("selector", "#panel.hidden".into()), ("state", "detached".into())])).unwrap();

        // ---- raw input ----
        let x = border[0] + 5.0;
        for kind in ["mousePressed", "mouseReleased"] {
            c.call("Input.dispatchMouseEvent", obj(&[("type", kind.into()), ("x", x.into()), ("y", (border[1] + 5.0).into()), ("button", "left".into())])).unwrap();
        }

        // ---- events, per domain ----
        c.events.clear();
        c.call("DOM.setAttributeValue", obj(&[("nodeId", name.clone()), ("name", "label".into()), ("value", "Title".into())])).unwrap();
        assert_eq!(c.next_event(Duration::from_millis(100)).unwrap(), None, "no events before DOM.enable");
        c.call("DOM.enable", Json::Null).unwrap();
        c.call("DOM.setAttributeValue", obj(&[("nodeId", name.clone()), ("name", "label".into()), ("value", "Name".into())])).unwrap();
        let event = c.next_event(Duration::from_secs(5)).unwrap().expect("an event");
        assert_eq!(event.get("method").as_str(), Some("DOM.attributesChanged"));
        c.call("CSS.enable", Json::Null).unwrap();
        c.call("CSS.addRule", obj(&[("selector", "#name".into())])).unwrap();
        let mut seen = Vec::new();
        while let Some(e) = c.next_event(Duration::from_millis(300)).unwrap() {
            seen.push(e.get("method").as_str().unwrap().to_string());
        }
        assert!(seen.contains(&"CSS.styleSheetChanged".to_string()), "{seen:?}");
        c.call("CSS.revertAll", Json::Null).unwrap();

        // ---- accessibility and reflection ----
        let ax = c.call("Accessibility.getFullAXTree", Json::Null).unwrap();
        let button = ax.get("nodes").items().iter().find(|n| n.get("name").as_str() == Some("Save")).expect("the Save button");
        assert_eq!((button.get("role").as_str(), button.get("backendDOMNodeId") == &save), (Some("button"), true));
        let part = c.call("Accessibility.getPartialAXTree", obj(&[("nodeId", name.clone())])).unwrap();
        assert_eq!(part.get("nodes").items()[0].get("value").as_str(), Some("Cube"));
        let types = c.call("Renderfi.getTypes", Json::Null).unwrap();
        assert!(types.get("types").items().iter().any(|t| t.get("name").as_str() == Some("button")));
        let ty = c.call("Renderfi.describeType", obj(&[("name", "node".into())])).unwrap();
        let width = ty.get("properties").items().iter().find(|p| p.get("name").as_str() == Some("width")).unwrap();
        assert_eq!((width.get("kind").as_str(), width.get("category").as_str()), (Some("length"), Some("Layout")));
        let props = c.call("Renderfi.getProperties", obj(&[("nodeId", name.clone())])).unwrap();
        let text = props.get("properties").items().iter().find(|p| p.get("name").as_str() == Some("text")).unwrap();
        assert_eq!((props.get("type").as_str(), text.get("value").as_str(), text.get("isSet").as_bool()), (Some("input"), Some("Cube"), Some(true)));
        c.call("Renderfi.setProperty", obj(&[("nodeId", name.clone()), ("name", "text".into()), ("value", "Sphere".into())])).unwrap();
        assert!(c.call("Renderfi.dumpTree", Json::Null).unwrap().get("text").as_str().unwrap().contains("Sphere"));

        // ---- signals: values and who reads them ----
        let signals = c.call("Renderfi.getSignals", Json::Null).unwrap();
        let list = signals.get("signals").items();
        let find = |path: &str| list.iter().find(|s| s.get("path").as_str() == Some(path)).unwrap_or_else(|| panic!("no signal {path}: {signals:?}"));
        let count = find("probe.count");
        assert_eq!((count.get("kind").as_str(), count.get("value").as_u64()), (Some("value"), Some(3)));
        let readers = count.get("readers").items();
        assert!(readers.iter().any(|r| r.get("kind").as_str() == Some("computed") && r.get("path").as_str() == Some("probe.double")), "{readers:?}");
        let double = find("probe.double");
        assert_eq!((double.get("kind").as_str(), double.get("expression").as_str()), (Some("computed"), Some("probe.count * 2")));
        let text = c.call("Renderfi.dumpSignals", Json::Null).unwrap();
        assert!(text.get("text").as_str().unwrap().contains("probe.count = 3\n  <- computed probe.double"), "{text:?}");

        // ---- errors name the problem ----
        assert!(c.call("DOM.noSuchThing", Json::Null).unwrap_err().contains("no method"));
        assert!(c.call("DOM.describeNode", obj(&[("nodeId", 12345u32.into())])).unwrap_err().contains("no node"));
        assert!(c.call("DOM.querySelector", obj(&[("selector", "..x".into())])).unwrap_err().contains("selector"));
        assert!(c.call("DOM.describeNode", Json::Null).unwrap_err().contains("nodeId"));
    });
    // the input went through the app's own path: its actions fired, in order
    assert_eq!(actions, ["file.save", "deep", "reveal", "file.save"]);
    assert_eq!(app.ui.get(app.ui.find("name").unwrap(), "text").unwrap(), Value::from("Sphere"));
    // the server is gone: no file, no socket, nothing to find
    assert!(rf_inspect::list(&dir).is_empty());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tcp_on_loopback_with_a_token() {
    let dir = temp_dir("tcp");
    let mut app = app();
    let options = ServerOptions { app: "tcp-app".into(), mode: "debug".into(), dir: Some(dir.clone()), tcp: true, ..Default::default() };
    let (_, picked) = serve_while(&mut app, options, |endpoint| {
        let rf_inspect::Address::Tcp(address) = &endpoint.address else { panic!("{:?}", endpoint.address) };
        assert!(address.ip().is_loopback());
        assert_eq!(endpoint.token.len(), 32);
        // the file is what a tool reads
        assert_eq!(Endpoint::read(&endpoint.file).unwrap(), endpoint);
        let (mut c, info) = Client::connect(&endpoint).unwrap();
        assert_eq!(info.get("app").as_str(), Some("tcp-app"));
        // two clients at once
        let (mut second, _) = Client::connect(&endpoint).unwrap();
        assert_eq!(second.call("Inspector.getInfo", Json::Null).unwrap().get("nodeCount"), info.get("nodeCount"));
        // inspect mode: the click picks a node and does not reach the app
        c.call("Overlay.setInspectMode", obj(&[("mode", "searchForNode".into())])).unwrap();
        c.call("Renderfi.click", obj(&[("selector", "#save".into())])).unwrap();
        let event = c.next_event(Duration::from_secs(5)).unwrap().expect("the pick event");
        assert_eq!(event.get("method").as_str(), Some("Overlay.inspectNodeRequested"));
        let picked = event.get("params").get("nodeId").as_u64().unwrap();
        let node = c.call("DOM.describeNode", obj(&[("nodeId", picked.into())])).unwrap();
        node.get("node").get("nodeName").as_str().unwrap().to_string()
    });
    assert!(picked == "text" || picked == "button", "{picked}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What an app pays while the protocol is on but nobody talks.
#[test]
fn an_idle_server_costs_one_load_per_turn() {
    let dir = temp_dir("idle");
    let mut ui = Ui::with_threads(1);
    let mut agent = Agent::new("idle");
    let mut server = Server::start(ServerOptions { dir: Some(dir.clone()), ..Default::default() }).unwrap();
    let t = Instant::now();
    let turns = 1_000_000;
    let mut worked = 0;
    for _ in 0..turns {
        worked += server.serve(&mut agent, &mut ui) as u32;
    }
    let per_turn = t.elapsed().as_nanos() as f64 / turns as f64;
    println!("idle serve: {per_turn:.1} ns per turn");
    assert_eq!(worked, 0);
    assert!(per_turn < 200.0, "{per_turn} ns");
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `Memory` domain over the socket: usage, snapshots, a diff, and the
/// same numbers read back with `rf_util::mem`.
#[test]
fn memory_over_the_socket() {
    let dir = temp_dir("memory");
    let mut app = app();
    let options = ServerOptions { app: "memory-app".into(), mode: "debug".into(), dir: Some(dir.clone()), tcp: false, ..Default::default() };
    let (_, ()) = serve_while(&mut app, options, |endpoint| {
        let (mut c, _) = Client::connect(&endpoint).unwrap();
        let usage = c.call("Memory.getUsage", obj(&[("text", true.into())])).unwrap();
        let read = renderfi::mem::Usage::from_json(&usage);
        assert!(read.total() > 0 && read.total() == usage.get("total").as_u64().unwrap());
        let tree = read.get("nodes/tree").expect("nodes/tree");
        assert!(tree.count >= 10, "{tree:?}");
        assert!(usage.get("text").as_str().unwrap().starts_with("memory: "));
        let rows = usage.get("rows").items();
        assert!(rows.iter().any(|r| r.get("category").as_str() == Some("nodes/tree") && r.get("peak").as_u64() >= Some(tree.bytes)));

        let first = c.call("Memory.snapshot", obj(&[("details", true.into())])).unwrap();
        let id = first.get("snapshotId").as_u64().unwrap();
        let snapshot = renderfi::mem::Snapshot::from_json(first.get("snapshot"));
        assert!(snapshot.details.iter().any(|d| d.category == "nodes/tree" && d.key == "button" && d.count >= 3), "{:?}", snapshot.details);
        // the panel shows: its box and its text get a style that shows. (Its
        // text had its layout before, as every node with a box has, and the
        // text cache keeps one layout for a short text that fits: so the
        // count of `text/layouts` does not change.)
        c.call("Renderfi.click", obj(&[("selector", "#reveal".into())])).unwrap();
        c.call("Renderfi.waitFor", obj(&[("text", "Now you see me".into())])).unwrap();
        let second = c.call("Memory.snapshot", Json::Null).unwrap();
        assert_eq!(second.get("snapshotId").as_u64(), Some(id + 1));
        assert_eq!(c.call("Memory.getSnapshots", Json::Null).unwrap().get("snapshots").items().len(), 2);
        let diff = c.call("Memory.diff", obj(&[("from", id.into()), ("to", (id + 1).into())])).unwrap();
        let changes = diff.get("changes").items();
        assert!(changes.iter().any(|ch| ch.get("category").as_str() == Some("styles/computed") && ch.get("count").as_f64() > Some(0.0)), "{diff}");
        assert!(c.call("Memory.diff", obj(&[("from", 999u64.into())])).unwrap_err().contains("no snapshot 999"));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Memory.diff` against now finds nodes the app made after the snapshot.
#[test]
fn memory_diff_finds_new_nodes() {
    let mut app = app();
    let mut agent = Agent::new("memory");
    let call = |agent: &mut Agent, ui: &mut Ui, method: &str, params: Json| agent.call(ui, method, &params).unwrap();
    call(&mut agent, &mut app.ui, "Memory.snapshot", Json::Null);
    let list = app.ui.find("list").unwrap();
    for i in 0..25 {
        let row = app.ui.add(Some(list), "box", "height: 30").unwrap();
        let text = app.ui.add(Some(row), "text", "").unwrap();
        app.ui.set(text, "text", format!("added {i}")).unwrap();
    }
    app.frame();
    let diff = call(&mut agent, &mut app.ui, "Memory.diff", obj(&[("limit", 5u64.into())]));
    let changes = diff.get("changes").items();
    assert!(changes.len() <= 5 && diff.get("more").as_u64() > Some(0), "{diff}");
    let all = call(&mut agent, &mut app.ui, "Memory.diff", Json::Null);
    let found = |key: &str| all.get("changes").items().iter().find(|c| c.get("category").as_str() == Some("nodes/tree") && c.get("key").as_str() == Some(key)).map(|c| c.get("count").as_f64().unwrap());
    assert_eq!(found("text"), Some(25.0), "{all}");
    assert_eq!(found("box"), Some(25.0));
    assert!(diff.get("total").as_f64() > Some(0.0));
}

/// The guide's reference names every method and event the agent has.
#[test]
fn the_guide_lists_every_method_and_event() {
    let guide = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/guide/inspecting.md")).expect("docs/guide/inspecting.md");
    let missing: Vec<&str> = METHODS.iter().map(|m| m.0).chain(rf_inspect::EVENTS.iter().map(|e| e.0)).filter(|name| !guide.contains(&format!("`{name}`"))).collect();
    assert!(missing.is_empty(), "not in docs/guide/inspecting.md: {missing:?}");
}

// ---- who may connect (docs/security.md) ---------------------------------------------

/// Send raw lines to the app's socket and read what comes back until the
/// app closes the connection (or 3 seconds pass).
fn raw(endpoint: &Endpoint, lines: &[&str]) -> (String, bool) {
    use std::io::{Read, Write};
    let mut s = endpoint.open().expect("connect");
    for l in lines {
        let _ = writeln!(s, "{l}");
    }
    let _ = s.flush();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match s.read(&mut buf) {
            Ok(0) => return (String::from_utf8_lossy(&out).into_owned(), true),
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(_) => return (String::from_utf8_lossy(&out).into_owned(), false),
        }
    }
}

#[test]
fn nothing_is_answered_without_the_token() {
    for tcp in [false, true] {
        let mut app = app();
        let options = ServerOptions { app: "locked".into(), mode: "debug".into(), dir: Some(temp_dir("locked")), tcp, ..Default::default() };
        let (actions, ()) = serve_while(&mut app, options, |endpoint| {
            // a wrong token, another method first, and things that are no
            // JSON (what a web page can make a browser send to a local port)
            let wrong = format!(r#"{{"id":1,"method":"Inspector.attach","params":{{"token":"{}"}}}}"#, "0".repeat(endpoint.token.len()));
            let almost = format!(r#"{{"id":1,"method":"Inspector.attach","params":{{"token":"{}x"}}}}"#, &endpoint.token[..endpoint.token.len() - 1]);
            let click = r##"{"id":2,"method":"Renderfi.click","params":{"selector":"#save"}}"##;
            let attempts: [&[&str]; 6] = [&[&wrong, click], &[&almost, click], &[click], &["GET / HTTP/1.1", "Host: localhost", "", click], &["POST / HTTP/1.1", click], &["not json at all", click]];
            for lines in attempts {
                let (answer, closed) = raw(&endpoint, lines);
                assert!(closed, "the connection ends: {lines:?}");
                assert_eq!(answer.lines().count(), 1, "one error, nothing more: {answer}");
                assert!(answer.contains("not attached"), "{answer}");
                assert!(!answer.contains("nodeId") && !answer.contains("result"), "{answer}");
            }
            // a first line that is too long, and a client that says nothing
            let long = format!(r#"{{"id":1,"method":"Inspector.attach","params":{{"token":"{}","pad":"{}"}}}}"#, endpoint.token, "x".repeat(8000));
            let (answer, closed) = raw(&endpoint, &[&long, click]);
            assert!(closed && answer.is_empty(), "a long first line is not read: {answer}");
            // the real token still works after all that
            let (mut client, _) = Client::connect(&endpoint).unwrap();
            assert!(client.call("DOM.querySelector", Json::obj([("selector", "#save".into())])).is_ok());
        });
        assert!(actions.is_empty(), "no click reached the app: {actions:?}");
    }
}

#[test]
fn a_silent_client_is_dropped_and_connections_have_a_limit() {
    let mut app = app();
    let options = ServerOptions { app: "patient".into(), mode: "debug".into(), dir: Some(temp_dir("patient")), tcp: true, ..Default::default() };
    serve_while(&mut app, options, |endpoint| {
        // 40 clients that connect and say nothing: 16 are let in and held
        // for 5 seconds, the others are closed at once
        let mut idle: Vec<_> = (0..40).filter_map(|_| endpoint.open().ok()).collect();
        std::thread::sleep(Duration::from_millis(5800));
        use std::io::Read;
        let mut closed = 0;
        for s in &mut idle {
            s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            if matches!(s.read(&mut [0u8; 8]), Ok(0)) || s.read(&mut [0u8; 8]).is_ok_and(|n| n == 0) {
                closed += 1;
            }
        }
        assert_eq!(closed, idle.len(), "no idle connection stays open");
        let (mut client, _) = Client::connect(&endpoint).unwrap();
        assert!(client.call("DOM.getDocument", Json::obj::<&str>([])).is_ok());
    });
}

#[test]
fn endpoint_files_and_folders_are_checked() {
    // a file that names another computer is not an endpoint
    let dir = temp_dir("files");
    std::fs::create_dir_all(&dir).unwrap();
    let remote = dir.join("1.json");
    std::fs::write(&remote, r#"{"pid":1,"app":"x","mode":"debug","transport":"tcp","address":"203.0.113.9:4444","token":"t"}"#).unwrap();
    assert_eq!(Endpoint::read(&remote), None);
    let local = dir.join("2.json");
    std::fs::write(&local, r#"{"pid":2,"app":"x","mode":"debug","transport":"tcp","address":"127.0.0.1:4444","token":"t"}"#).unwrap();
    assert!(Endpoint::read(&local).is_some());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // the folder is closed to others, the file is the user's only
        let dir = temp_dir("modes");
        let server = Server::start(ServerOptions { app: "modes".into(), mode: "debug".into(), dir: Some(dir.clone()), tcp: false, ..Default::default() }).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(&server.endpoint().file).unwrap().permissions().mode() & 0o777, 0o600);
        drop(server);
        // a link in place of the folder (somebody made it first in a shared place): no server
        let target = temp_dir("target");
        std::fs::create_dir_all(&target).unwrap();
        let link = temp_dir("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let e = Server::start(ServerOptions { app: "link".into(), mode: "debug".into(), dir: Some(link.clone()), tcp: false, ..Default::default() }).err().expect("refused");
        assert!(e.to_string().contains("a link or not a folder"), "{e}");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0, "nothing was written through the link");
        // an old endpoint file that is a link to another file is replaced, not written through
        let dir = temp_dir("stale");
        std::fs::create_dir_all(&dir).unwrap();
        let victim = target.join("victim.txt");
        std::fs::write(&victim, "keep me").unwrap();
        std::os::unix::fs::symlink(&victim, dir.join(format!("{}.json", std::process::id()))).unwrap();
        let server = Server::start(ServerOptions { app: "stale".into(), mode: "debug".into(), dir: Some(dir), tcp: false, ..Default::default() }).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep me");
        assert!(!std::fs::symlink_metadata(&server.endpoint().file).unwrap().file_type().is_symlink());
    }
}
