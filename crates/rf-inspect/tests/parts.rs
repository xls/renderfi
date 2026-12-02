//! Parts of native widgets and part hosts in the protocol: virtual DOM
//! children, `Renderfi.getParts`, `Renderfi.setPartProperty`, `>>`
//! selectors in find and click, picks on parts, and a part host that
//! gives its parts in its frame while a remote client waits.

use renderfi::native::{InspectBuilder, NativeWidget, Painter, RegionPath, WidgetCx, prop};
use renderfi::{Input, Kind, Modifiers, NodeId, PointerButton, Rect, Ui, Value};
use rf_inspect::{Agent, Client, Json, Server, ServerOptions};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use renderfi::time::Instant;

/// Two pads; each is a part with an editable level. A click on a pad sends "pad.hit".
struct Pads {
    levels: [f64; 2],
}

impl NativeWidget for Pads {
    fn paint(&mut self, _cx: &mut WidgetCx, p: &mut Painter) {
        p.rect(Rect::new(0.0, 0.0, 40.0, 40.0), 0xFF30_3030);
        p.rect(Rect::new(50.0, 0.0, 40.0, 40.0), 0xFF30_3030);
    }

    fn event(&mut self, cx: &mut WidgetCx, e: &renderfi::native::Event) -> renderfi::native::Handled {
        if let renderfi::native::Event::PointerDown { x, .. } = e {
            cx.emit("pad.hit", if *x < 45.0 { "0" } else { "1" });
            return renderfi::native::Handled::Yes;
        }
        renderfi::native::Handled::No
    }

    fn inspect(&self, _cx: &WidgetCx, b: &mut InspectBuilder) {
        for (i, level) in self.levels.iter().enumerate() {
            b.begin("pad", i, Rect::new(i as f32 * 50.0, 0.0, 40.0, 40.0));
            b.label(&format!("Pad {}", i + 1));
            b.edit("level", *level);
            b.var("--pad-color");
            b.end();
        }
    }

    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let i = part.index("pad").filter(|&i| i < 2).ok_or("no such pad")?;
        let (Value::Float(v), "level") = (value, name) else { return Err("no such property".into()) };
        // (the app keeps the old value for undo)
        cx.emit("pad.level", format!("{i}:{}:{v}", self.levels[i]));
        self.levels[i] = *v;
        cx.request_repaint();
        Ok(())
    }
}

const MARKUP: &str = r#"<box id="root" style="padding: 10; flex-direction: column; align-items: flex-start; gap: 10">
  <style> .pads { --pad-color: #2266ff } </style>
  <pads id="pads" class="pads" style="width: 90; height: 40"/>
  <box id="host" style="width: 200; height: 30"/>
</box>"#;

fn ui() -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.register_native("pads", "box", vec![prop("size", Kind::Float, 0.0)], &[], |_| Box::new(Pads { levels: [0.25, 0.5] })).unwrap();
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let host = ui.find("host").unwrap();
    ui.set_region_host(host, true);
    ui
}

fn obj(pairs: &[(&str, Json)]) -> Json {
    Json::obj(pairs.iter().cloned())
}

/// The host's own data and its frame: it gives its lanes when asked and
/// takes the changes, as the timeline does.
struct Host {
    node: NodeId,
    mute: [bool; 3],
}

impl Host {
    fn frame(&mut self, ui: &mut Ui) {
        for e in ui.take_region_edits(self.node) {
            if let (Some(i), Value::Bool(on)) = (e.path.index("lane"), e.value) {
                self.mute[i] = on;
            }
        }
        if ui.regions_wanted(self.node) {
            let r = ui.screen_rect(self.node).unwrap();
            let mute = self.mute;
            ui.put_regions(self.node, |_, b| {
                for (i, m) in mute.iter().enumerate() {
                    b.begin("lane", i, Rect::new(r.x, r.y + i as f32 * 10.0, r.width, 10.0));
                    b.edit("mute", *m);
                    b.end();
                }
            });
        }
    }
}

#[test]
fn parts_are_virtual_children_in_the_dom() {
    let mut ui = ui();
    let mut agent = Agent::new("test");
    let pads = ui.find("pads").unwrap();
    let doc = agent.call(&mut ui, "DOM.getDocument", &obj(&[("depth", Json::Int(-1))])).unwrap();
    let root = doc.get("root");
    let pads_json = root.get("children").items().iter().find(|c| c.get("nodeId").as_u64() == Some(pads.0)).unwrap().clone();
    assert_eq!(pads_json.get("hasParts").as_bool(), Some(true));
    let kids = pads_json.get("children").items();
    assert_eq!(kids.len(), 2);
    let pad = &kids[1];
    let id = format!("{}/pad:1", pads.0);
    assert_eq!(pad.get("nodeId").as_str(), Some(id.as_str()));
    assert_eq!(pad.get("virtual").as_bool(), Some(true));
    assert_eq!(pad.get("nodeName").as_str(), Some("pad"));
    assert_eq!(pad.get("bounds").items().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>(), [60.0, 10.0, 40.0, 40.0]);
    // left out when asked
    let plain = agent.call(&mut ui, "DOM.describeNode", &obj(&[("nodeId", Json::Int(pads.0 as i64)), ("depth", Json::Int(1)), ("parts", false.into())])).unwrap();
    assert_eq!(plain.get("node").get("childNodeCount").as_u64(), Some(0));
    // a part described by its id, and its properties with the rule of its variable
    let one = agent.call(&mut ui, "DOM.describeNode", &obj(&[("nodeId", id.as_str().into())])).unwrap();
    let node = one.get("node");
    assert_eq!(node.get("label").as_str(), Some("Pad 2"));
    let level = &node.get("properties").items()[0];
    assert_eq!((level.get("name").as_str(), level.get("value").as_f64(), level.get("type").as_str(), level.get("editable").as_bool()), (Some("level"), Some(0.5), Some("number"), Some(true)));
    let var = &node.get("vars").items()[0];
    assert_eq!((var.get("name").as_str(), var.get("value").as_str()), (Some("--pad-color"), Some("#2266ff")));
    assert!(var.get("styleId").as_str().unwrap().starts_with("rule:"), "{var}");
}

#[test]
fn a_part_property_changes_through_the_widget_and_back() {
    let mut ui = ui();
    let mut agent = Agent::new("test");
    let pads = ui.find("pads").unwrap();
    let id = format!("{}/pad:0", pads.0);
    agent.call(&mut ui, "Renderfi.setPartProperty", &obj(&[("partId", id.as_str().into()), ("name", "level".into()), ("value", "0.75".into())])).unwrap();
    // the app sees the change as from the user, with what undo needs
    let actions = ui.take_actions();
    assert_eq!(actions.len(), 1);
    let undo = actions[0].payload.as_str().unwrap().to_string();
    assert_eq!(undo, "0:0.25:0.75");
    let level = |agent: &mut Agent, ui: &mut Ui| agent.call(ui, "Renderfi.getParts", &obj(&[("partId", id.as_str().into())])).unwrap().get("part").get("properties").items()[0].get("value").as_f64();
    assert_eq!(level(&mut agent, &mut ui), Some(0.75));
    // the app's undo puts the old value back through the same way
    agent.call(&mut ui, "Renderfi.setPartProperty", &obj(&[("partId", id.as_str().into()), ("name", "level".into()), ("value", Json::Num(0.25))])).unwrap();
    assert_eq!(level(&mut agent, &mut ui), Some(0.25));
    // a bad value says why
    let err = agent.call(&mut ui, "Renderfi.setPartProperty", &obj(&[("partId", id.as_str().into()), ("name", "level".into()), ("value", "loud".into())])).unwrap_err();
    assert!(err.message.contains("number"), "{err}");
}

#[test]
fn find_and_click_parts_with_a_part_selector() {
    let mut ui = ui();
    let mut agent = Agent::new("test");
    let pads = ui.find("pads").unwrap();
    let found = agent.call(&mut ui, "Renderfi.find", &obj(&[("selector", "#pads >> pad[level>0.3]".into())])).unwrap();
    let nodes = found.get("nodes").items();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].get("partId").as_str(), Some(format!("{}/pad:1", pads.0).as_str()));
    assert_eq!(nodes[0].get("visible").as_bool(), Some(true));
    // a click on a part goes through the app's input at the part's middle
    let click = agent.call(&mut ui, "Renderfi.click", &obj(&[("selector", "pads >> pad#1".into())])).unwrap();
    assert_eq!((click.get("x").as_f64(), click.get("y").as_f64()), (Some(80.0), Some(30.0)));
    let mut hits = Vec::new();
    for input in agent.take_inputs() {
        hits.extend(ui.input(input).into_iter().map(|a| a.payload.as_str().unwrap_or("").to_string()));
    }
    hits.extend(ui.take_actions().into_iter().map(|a| a.payload.as_str().unwrap_or("").to_string()));
    assert_eq!(hits, vec!["1".to_string()]);
    let err = agent.call(&mut ui, "Renderfi.click", &obj(&[("selector", "pads >> pad#7".into())])).unwrap_err();
    assert!(err.message.contains("finds no part"), "{err}");
}

#[test]
fn a_pick_selects_the_part_under_the_pointer() {
    let mut ui = ui();
    let mut agent = Agent::new("test");
    let pads = ui.find("pads").unwrap();
    agent.set_pick_mode(&mut ui, true);
    assert!(agent.pick_event(&mut ui, &Input::PointerMove { x: 70.0, y: 20.0 }));
    // the part is marked, not the widget
    let mark = ui.highlight().unwrap();
    assert_eq!((mark.node, mark.part), (pads, Some(Rect::new(60.0, 10.0, 40.0, 40.0))));
    assert!(agent.pick_event(&mut ui, &Input::PointerDown { x: 70.0, y: 20.0, button: PointerButton::Primary, mods: Modifiers::default() }));
    assert_eq!(agent.picked(), Some(pads));
    assert_eq!(agent.picked_part(), Some(format!("{}/pad:1", pads.0).as_str()));
    // between the pads: the widget itself
    agent.set_pick_mode(&mut ui, true);
    agent.pick_event(&mut ui, &Input::PointerDown { x: 55.0, y: 20.0, button: PointerButton::Primary, mods: Modifiers::default() });
    assert_eq!((agent.picked(), agent.picked_part()), (Some(pads), None));
}

#[test]
fn a_remote_client_waits_for_the_parts_of_a_part_host() {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("rf-inspect-parts-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut ui = ui();
    let mut host = Host { node: ui.find("host").unwrap(), mute: [false, true, false] };
    let hid = host.node.0;
    let mut agent = Agent::new("parts-app");
    let mut server = Server::start(ServerOptions { app: "parts-app".into(), mode: "debug".into(), dir: Some(dir.clone()), tcp: false, ..Default::default() }).unwrap();
    let endpoint = server.endpoint().clone();
    std::thread::scope(|s| {
        let client = s.spawn(move || {
            let (mut c, _) = Client::connect(&endpoint).unwrap();
            // the first answer already has the parts: the call waited for the host's frame
            let parts = c.call("Renderfi.getParts", obj(&[("nodeId", Json::Int(hid as i64))])).unwrap();
            let lanes = parts.get("parts").items();
            assert_eq!(lanes.len(), 3, "{parts}");
            assert_eq!(lanes[1].get("properties").items()[0].get("value").as_bool(), Some(true));
            // a change is made at the host's next frame, and the next answer shows it
            let set = c.call("Renderfi.setPartProperty", obj(&[("partId", format!("{hid}/lane:2").into()), ("name", "mute".into()), ("value", true.into())])).unwrap();
            assert_eq!(set.get("queued").as_bool(), Some(true));
            let found = c.call("Renderfi.find", obj(&[("selector", "#host >> lane[mute=true]".into())])).unwrap();
            let ids: Vec<String> = found.get("nodes").items().iter().map(|n| n.get("partId").as_str().unwrap().to_string()).collect();
            assert_eq!(ids, vec![format!("{hid}/lane:1"), format!("{hid}/lane:2")]);
            // the tree shows them too
            let doc = c.call("DOM.describeNode", obj(&[("nodeId", Json::Int(hid as i64)), ("depth", Json::Int(1))])).unwrap();
            assert_eq!(doc.get("node").get("children").items().len(), 3);
        });
        let started = Instant::now();
        while !client.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(30), "the client hangs");
            server.serve(&mut agent, &mut ui);
            host.frame(&mut ui);
            ui.update(400.0, 300.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        client.join().expect("the client script");
    });
    assert_eq!(host.mute, [false, true, true]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part host with real nodes inside: a row part over the whole host, a
/// switch part in it that holds the toggle node, and a name node that no
/// part holds.
fn row_ui() -> (Ui, NodeId, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box id="root" style="padding: 10">
  <box id="row" style="width: 200; height: 30; flex-direction: row; align-items: center; padding: 5; gap: 10">
    <box id="toggle" style="width: 20; height: 20"/>
    <box id="name" style="width: 60; height: 20"/>
  </box>
</box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let (row, toggle, name) = (ui.find("row").unwrap(), ui.find("toggle").unwrap(), ui.find("name").unwrap());
    ui.set_region_host(row, true);
    ui.put_regions(row, |ui, b| {
        b.begin("layer", 0, ui.screen_rect(row).unwrap());
        b.begin("switch", "visible", ui.screen_rect(toggle).unwrap());
        b.node(toggle);
        b.end();
        b.end();
    });
    (ui, row, toggle, name)
}

#[test]
fn real_nodes_a_part_holds_show_under_it() {
    let (mut ui, row, toggle, name) = row_ui();
    let mut agent = Agent::new("test");
    let doc = agent.call(&mut ui, "DOM.describeNode", &obj(&[("nodeId", Json::Int(row.0 as i64)), ("depth", Json::Int(-1))])).unwrap();
    let node = doc.get("node");
    let kids = node.get("children").items();
    // the name stays under its node, the toggle went to its part
    assert_eq!(kids.len(), 2, "{node}");
    assert_eq!(kids[0].get("nodeId").as_u64(), Some(name.0));
    assert_eq!(kids[1].get("nodeId").as_str(), Some(format!("{}/layer:0", row.0).as_str()));
    let switch = &kids[1].get("children").items()[0];
    assert_eq!(switch.get("nodeName").as_str(), Some("switch"));
    assert_eq!(switch.get("childNodeCount").as_u64(), Some(1));
    assert_eq!(switch.get("heldNodeIds").items()[0].as_u64(), Some(toggle.0));
    assert_eq!(switch.get("children").items()[0].get("nodeId").as_u64(), Some(toggle.0));
    // asked one level at a time, as the inspector's tree does
    let below = agent.call(&mut ui, "DOM.requestChildNodes", &obj(&[("nodeId", Json::Int(row.0 as i64))])).unwrap();
    assert_eq!(below.get("nodes").items().len(), 2);
    let below = agent.call(&mut ui, "DOM.requestChildNodes", &obj(&[("nodeId", format!("{}/layer:0/switch:visible", row.0).into())])).unwrap();
    assert_eq!(below.get("nodes").items()[0].get("nodeId").as_u64(), Some(toggle.0));
    // without parts the tree is the plain node tree
    let plain = agent.call(&mut ui, "DOM.describeNode", &obj(&[("nodeId", Json::Int(row.0 as i64)), ("depth", Json::Int(1)), ("parts", false.into())])).unwrap();
    assert_eq!(plain.get("node").get("childNodeCount").as_u64(), Some(2));
    assert_eq!(ui.region_holding(toggle), Some((row, "layer:0/switch:visible".to_string())));
}

#[test]
fn location_find_and_pick_get_the_deepest_node_or_part() {
    let (mut ui, row, toggle, name) = row_ui();
    let mut agent = Agent::new("test");
    let middle = |n: NodeId, ui: &Ui| {
        let r = ui.screen_rect(n).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    let layer = format!("{}/layer:0", row.0);
    let at = |agent: &mut Agent, ui: &mut Ui, (x, y): (f32, f32)| agent.call(ui, "DOM.getNodeForLocation", &obj(&[("x", x.into()), ("y", y.into())])).unwrap();
    // the toggle and the name are real nodes inside the layer part
    let (on_toggle, on_name) = (middle(toggle, &ui), middle(name, &ui));
    assert_eq!(at(&mut agent, &mut ui, on_toggle).get("nodeId").as_u64(), Some(toggle.0));
    assert_eq!(at(&mut agent, &mut ui, on_name).get("nodeId").as_u64(), Some(name.0));
    // the row's own box is the layer part
    let r = ui.screen_rect(row).unwrap();
    let edge = (r.x + 2.0, r.y + 2.0);
    let got = at(&mut agent, &mut ui, edge);
    assert_eq!((got.get("partId").as_str(), got.get("ownerNodeId").as_u64()), (Some(layer.as_str()), Some(row.0)));
    // Renderfi.find at a point: the same
    let found = agent.call(&mut ui, "Renderfi.find", &obj(&[("x", edge.0.into()), ("y", edge.1.into())])).unwrap();
    assert_eq!(found.get("nodes").items()[0].get("partId").as_str(), Some(layer.as_str()));
    let (x, y) = middle(toggle, &ui);
    let found = agent.call(&mut ui, "Renderfi.find", &obj(&[("x", x.into()), ("y", y.into())])).unwrap();
    assert_eq!(found.get("nodes").items()[0].get("nodeId").as_u64(), Some(toggle.0));
    // a part found by selector names the nodes it holds
    let found = agent.call(&mut ui, "Renderfi.find", &obj(&[("selector", "#row >> switch".into())])).unwrap();
    assert_eq!(found.get("nodes").items()[0].get("heldNodeIds").items()[0].as_u64(), Some(toggle.0));
    // the inspector's pick
    let click = |x: f32, y: f32| Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() };
    agent.set_pick_mode(&mut ui, true);
    agent.pick_event(&mut ui, &click(x, y));
    assert_eq!((agent.picked(), agent.picked_part()), (Some(toggle), None));
    agent.set_pick_mode(&mut ui, true);
    agent.pick_event(&mut ui, &click(edge.0, edge.1));
    assert_eq!((agent.picked(), agent.picked_part()), (Some(row), Some(layer.as_str())));
}
