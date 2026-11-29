//! The node graph, driven like a user does: input in, actions out.

use renderfi::{Action, Cmd, Input, Key, Modifiers, NodeId, PointerButton, Ui, Value};
use rf_nodegraph::{GraphChange, PointInfo, PointSpace, ViewInfo, ViewMode, Viewport};

const PAGE: &str = r##"
<box style="padding: 20; width: 640; height: 440">
  <node-graph id="g" snap="10" style="width: 600; height: 400">
    <graph-node id="noise" x="40" y="40">
      <text class="node-title">Noise</text>
      <box class="node-row"><text class="grow">Value</text><node-port id="noise-out" name="out" side="right" kind="float"/></box>
    </graph-node>
    <graph-node id="mix" x="300" y="80">
      <text class="node-title">Mix</text>
      <box class="node-row"><node-port id="mix-a" name="a" side="left" kind="float"/><text>A</text></box>
      <box class="node-row"><node-port id="mix-b" name="b" side="left" kind="float"/><text>B</text></box>
      <box class="node-row"><node-port id="mix-c" name="color" side="left" kind="color"/><text>Tint</text></box>
      <button id="mix-button">Reset</button>
    </graph-node>
    <graph-node id="out" x="300" y="260">
      <text class="node-title">Out</text>
      <box class="node-row"><node-port id="out-in" name="in" side="left"/><text>In</text></box>
    </graph-node>
    <graph-edge id="e1" from="noise.out" to="mix.a"><text id="e1-label">gain</text></graph-edge>
  </node-graph>
</box>"##;

fn setup_with(page: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    rf_nodegraph::install(&mut ui).unwrap();
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(640.0, 440.0);
    let g = ui.find("g").unwrap();
    (ui, g)
}

fn setup() -> (Ui, NodeId) {
    setup_with(PAGE)
}

fn frame(ui: &mut Ui) {
    ui.update(640.0, 440.0);
    ui.display_list();
}

fn mid(ui: &Ui, id: &str) -> (f32, f32) {
    let r = ui.screen_rect(ui.find(id).unwrap_or_else(|| panic!("no node {id}"))).unwrap();
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// A place for the pointer: a point, or the middle of the node with an id.
trait At {
    fn at(&self, ui: &Ui) -> (f32, f32);
}

impl At for (f32, f32) {
    fn at(&self, _ui: &Ui) -> (f32, f32) {
        *self
    }
}

impl At for &str {
    fn at(&self, ui: &Ui) -> (f32, f32) {
        mid(ui, self)
    }
}

fn drag_mods(ui: &mut Ui, from: impl At, to: impl At, button: PointerButton, mods: Modifiers) -> Vec<Action> {
    let (from, to) = (from.at(ui), to.at(ui));
    let mut out = ui.input(Input::PointerMove { x: from.0, y: from.1 });
    out.extend(ui.input(Input::PointerDown { x: from.0, y: from.1, button, mods }));
    out.extend(ui.input(Input::PointerMove { x: (from.0 + to.0) * 0.5, y: (from.1 + to.1) * 0.5 }));
    frame(ui);
    out.extend(ui.input(Input::PointerMove { x: to.0, y: to.1 }));
    out.extend(ui.input(Input::PointerUp { x: to.0, y: to.1, button }));
    frame(ui);
    out
}

fn drag(ui: &mut Ui, from: impl At, to: impl At) -> Vec<Action> {
    drag_mods(ui, from, to, PointerButton::Primary, Modifiers::default())
}

fn click(ui: &mut Ui, at: impl At, mods: Modifiers) -> Vec<Action> {
    let at = at.at(ui);
    let mut out = ui.input(Input::PointerMove { x: at.0, y: at.1 });
    out.extend(ui.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods }));
    out.extend(ui.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary }));
    frame(ui);
    out
}

fn key(ui: &mut Ui, key: Key, mods: Modifiers) -> Vec<Action> {
    let out = ui.input(Input::Key { key, pressed: true, mods });
    frame(ui);
    out
}

/// A point on the wire from the right side of one port to the left side
/// of another, `part` of the way.
fn wire_point(ui: &Ui, from: &str, to: &str, part: f32) -> (f32, f32) {
    use renderfi::links::{self, LinkShape, Side};
    let (a, b) = (ui.screen_rect(ui.find(from).unwrap()).unwrap(), ui.screen_rect(ui.find(to).unwrap()).unwrap());
    let mut verbs = Vec::new();
    links::link(&mut verbs, (Side::Right.anchor(a), Side::Right), (Side::Left.anchor(b), Side::Left), LinkShape::Bezier);
    links::point_at(&verbs, part)
}

/// The graph's actions as text, without the view changes.
fn emitted(actions: &[Action]) -> Vec<String> {
    actions.iter().filter(|a| a.event == "emit" && &*a.name != "graph.view").map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect()
}

fn num(ui: &Ui, id: &str, prop: &str) -> f64 {
    match ui.get(ui.find(id).unwrap(), prop).unwrap() {
        Value::Float(v) => v,
        Value::Int(v) => v as f64,
        other => panic!("{prop} of {id} is {other:?}"),
    }
}

/// The stroked paths in the display list: (points in the path, width).
fn wires(ui: &mut Ui) -> Vec<(usize, f32)> {
    fn walk(cmds: &[Cmd], out: &mut Vec<(usize, f32)>) {
        for c in cmds {
            match c {
                Cmd::Path { path, stroke: Some((_, style)), .. } => out.push((path.verbs.len(), style.width)),
                Cmd::List { list, .. } => walk(&list.cmds, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&ui.display_list().cmds, &mut out);
    out
}

fn edge_count(ui: &Ui, g: NodeId) -> usize {
    let ctx = ui.context();
    ctx.node(g).unwrap().children.iter().filter(|&&c| ctx.atom_name(ctx.registry().get(ctx.node(c).unwrap().ty).unwrap().name).as_deref() == Some("graph-edge")).count()
}

#[test]
fn nodes_are_placed_by_x_and_y_and_hold_real_widgets() {
    let (mut ui, g) = setup();
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    let content = ui.layout(g).unwrap().content;
    let noise = ui.screen_rect(ui.find("noise").unwrap()).unwrap();
    assert_eq!((noise.x - content.x, noise.y - content.y), (40.0, 40.0));
    let mix = ui.screen_rect(ui.find("mix").unwrap()).unwrap();
    assert_eq!((mix.x - content.x, mix.y - content.y), (300.0, 80.0));
    // the button inside the node is a real button, inside its node
    let b = ui.screen_rect(ui.find("mix-button").unwrap()).unwrap();
    assert!(b.x > mix.x && b.y > mix.y && b.x + b.width < mix.x + mix.width && b.y + b.height < mix.y + mix.height, "{b:?} in {mix:?}");
    // one wire, drawn by the graph as one stroked path
    assert_eq!(wires(&mut ui), vec![(2, 2.0)]);
    // the label of the edge sits at the middle of the wire
    let (from, to) = (mid(&ui, "noise-out"), mid(&ui, "mix-a"));
    let label = mid(&ui, "e1-label");
    assert!((label.0 - (from.0 + to.0) / 2.0).abs() < 8.0 && (label.1 - (from.1 + to.1) / 2.0).abs() < 8.0, "{label:?} between {from:?} and {to:?}");
}

#[test]
fn a_drag_moves_a_node_with_snap_and_its_wire_follows() {
    let (mut ui, g) = setup();
    let before = mid(&ui, "e1-label");
    let title = mid(&ui, "noise");
    let actions = drag(&mut ui, (title.0, title.1 - 20.0), (title.0 + 33.0, title.1 - 20.0 + 58.0));
    assert_eq!(emitted(&actions), vec!["graph.select noise", "graph.move noise 40 40 70 100"]);
    assert_eq!((num(&ui, "noise", "x"), num(&ui, "noise", "y")), (70.0, 100.0));
    assert_eq!(ui.get(ui.find("noise").unwrap(), "selected").unwrap(), Value::Bool(true));
    let after = mid(&ui, "e1-label");
    assert!((after.0 - before.0 - 15.0).abs() < 2.0 && (after.1 - before.1 - 30.0).abs() < 2.0, "the label follows the wire: {before:?} -> {after:?}");
    // undo puts it back, redo moves it again
    assert!(rf_nodegraph::undo(&mut ui, g));
    frame(&mut ui);
    assert_eq!((num(&ui, "noise", "x"), num(&ui, "noise", "y")), (40.0, 40.0));
    assert!(rf_nodegraph::redo(&mut ui, g));
    assert_eq!((num(&ui, "noise", "x"), num(&ui, "noise", "y")), (70.0, 100.0));
}

#[test]
fn a_press_on_a_widget_inside_a_node_is_the_widgets() {
    let (mut ui, _g) = setup();
    let b = mid(&ui, "mix-button");
    let actions = drag(&mut ui, b, (b.0 + 60.0, b.1 + 10.0));
    assert_eq!(emitted(&actions), Vec::<String>::new(), "the node did not move and was not selected");
    assert_eq!(num(&ui, "mix", "x"), 300.0);
}

#[test]
fn a_drag_from_a_port_connects_and_the_port_kinds_say_where() {
    let (mut ui, g) = setup();
    // float to float: a new edge
    let actions = drag(&mut ui, "noise-out", "mix-b");
    assert_eq!(emitted(&actions), vec!["graph.connect noise.out->mix.b"]);
    assert_eq!(edge_count(&ui, g), 2);
    assert_eq!(wires(&mut ui), vec![(4, 2.0)], "both wires are one path");
    // float to color: refused
    let actions = drag(&mut ui, "noise-out", "mix-c");
    assert_eq!(emitted(&actions), Vec::<String>::new());
    // the same wire again: refused
    let actions = drag(&mut ui, "noise-out", "mix-b");
    assert_eq!(emitted(&actions), Vec::<String>::new());
    // a port without a kind takes any: and a validator can say no
    rf_nodegraph::set_validator(&mut ui, g, |c| &*c.to_node != "out");
    let actions = drag(&mut ui, "noise-out", "out-in");
    assert_eq!(emitted(&actions), Vec::<String>::new());
    rf_nodegraph::set_validator(&mut ui, g, |_| true);
    let actions = drag(&mut ui, "noise-out", "out-in");
    assert_eq!(emitted(&actions), vec!["graph.connect noise.out->out.in"]);
    assert_eq!(rf_nodegraph::changes(&actions), vec![(g, GraphChange::Connect { from: "noise.out".into(), to: "out.in".into() })]);
    // undo takes the edge out again
    assert!(rf_nodegraph::undo(&mut ui, g));
    frame(&mut ui);
    assert_eq!(edge_count(&ui, g), 2);
}

#[test]
fn a_wire_is_moved_to_another_port_or_taken_off() {
    let (mut ui, g) = setup();
    // drag the end at mix.a over to mix.b
    let actions = drag(&mut ui, "mix-a", "mix-b");
    assert_eq!(emitted(&actions), vec!["graph.reconnect noise.out->mix.a noise.out->mix.b"]);
    assert_eq!(ui.get(ui.find("e1").unwrap(), "to").unwrap(), Value::from("mix.b"));
    // drag it into the open: the wire goes
    let b = mid(&ui, "mix-b");
    let actions = drag(&mut ui, b, (b.0 - 60.0, b.1 + 90.0));
    assert_eq!(emitted(&actions), vec!["graph.delete noise.out->mix.b"]);
    assert_eq!(edge_count(&ui, g), 0);
    assert_eq!(wires(&mut ui), Vec::new());
    // undo brings the very same edge back, redo takes it out
    assert!(rf_nodegraph::undo(&mut ui, g));
    frame(&mut ui);
    assert_eq!(edge_count(&ui, g), 1);
    assert_eq!(wires(&mut ui), vec![(2, 2.0)]);
    assert_eq!(ui.find("e1").map(|e| ui.get(e, "to").unwrap()), Some(Value::from("mix.b")));
}

#[test]
fn selection_with_clicks_a_box_and_keys() {
    let (mut ui, g) = setup();
    let shift = Modifiers { shift: true, ..Modifiers::default() };
    let title = |ui: &Ui, id: &str| {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        (r.x + r.width / 2.0, r.y + 10.0)
    };
    let (noise, mix) = (title(&ui, "noise"), title(&ui, "mix"));
    assert_eq!(emitted(&click(&mut ui, noise, Modifiers::default())), vec!["graph.select noise"]);
    assert_eq!(emitted(&click(&mut ui, mix, shift)), vec!["graph.select noise mix"]);
    assert_eq!(rf_nodegraph::selection(&mut ui, g), vec!["noise", "mix"]);
    // a click on the background clears it
    assert_eq!(emitted(&click(&mut ui, (560.0, 60.0), Modifiers::default())), vec!["graph.select "]);
    // a click on the wire selects the edge: its CSS makes the wire thicker
    let on_wire = wire_point(&ui, "noise-out", "mix-a", 0.25);
    assert_eq!(emitted(&click(&mut ui, on_wire, Modifiers::default())), vec!["graph.select noise.out->mix.a"]);
    assert_eq!(wires(&mut ui), vec![(2, 3.0)]);
    // Shift and a drag over the background: a box that selects what it touches
    let actions = drag_mods(&mut ui, (25.0, 25.0), (600.0, 240.0), PointerButton::Primary, shift);
    assert_eq!(emitted(&actions), vec!["graph.select noise mix noise.out->mix.a"]);
    // Delete: the nodes and the wires at them
    assert_eq!(emitted(&key(&mut ui, Key::Delete, Modifiers::default())), vec!["graph.delete noise mix noise.out->mix.a"]);
    assert!(ui.find("noise").is_none() && ui.find("mix").is_none() && ui.find("out").is_some());
    assert_eq!(edge_count(&ui, g), 0);
    // Ctrl+Z brings them back
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    assert_eq!(emitted(&key(&mut ui, Key::Char('z'), ctrl)), vec!["graph.undo "]);
    frame(&mut ui);
    assert!(ui.find("noise").is_some() && ui.find("mix").is_some());
    assert_eq!(wires(&mut ui).len(), 1);
}

#[test]
fn pan_and_zoom_cost_no_layout() {
    let (mut ui, g) = setup();
    frame(&mut ui);
    let before = mid(&ui, "noise");
    // a drag on the background pans
    drag(&mut ui, (560.0, 380.0), (590.0, 400.0));
    assert_eq!(rf_nodegraph::view(&mut ui, g), Some(Viewport::new(30.0, 20.0, 1.0)));
    assert_eq!(num(&ui, "g", "pan-x"), 30.0);
    let after = mid(&ui, "noise");
    assert_eq!((after.0 - before.0, after.1 - before.1), (30.0, 20.0));
    // the wheel zooms about the pointer
    ui.input(Input::PointerMove { x: 320.0, y: 220.0 });
    let p = PointInfo { space: PointSpace::ScreenToGraph, x: 320.0, y: 220.0 };
    let under = rf_nodegraph::convert_point(&mut ui, g, &p).unwrap();
    let layouts = ui.native_stats(g).unwrap().layouts;
    ui.input(Input::Wheel { dx: 0.0, dy: -120.0 });
    ui.update(640.0, 440.0);
    assert!(!ui.stats().relayout, "a zoom is no layout");
    assert_eq!(ui.native_stats(g).unwrap().layouts, layouts);
    let v = rf_nodegraph::view(&mut ui, g).unwrap();
    assert!(v.zoom > 1.3 && v.zoom < 1.4, "{v:?}");
    let now = rf_nodegraph::convert_point(&mut ui, g, &p).unwrap();
    assert!((now.0 - under.0).abs() < 0.01 && (now.1 - under.1).abs() < 0.01);
    // and back: a graph point to the window
    let back = rf_nodegraph::convert_point(&mut ui, g, &PointInfo { space: PointSpace::GraphToScreen, x: under.0, y: under.1 }).unwrap();
    assert!((back.0 - 320.0).abs() < 0.01 && (back.1 - 220.0).abs() < 0.01);
    // the node is drawn where the view says
    let noise = ui.screen_rect(ui.find("noise").unwrap()).unwrap();
    let corner = rf_nodegraph::convert_point(&mut ui, g, &PointInfo { space: PointSpace::GraphToScreen, x: 40.0, y: 40.0 }).unwrap();
    assert!((noise.x - corner.0).abs() < 0.01 && (noise.y - corner.1).abs() < 0.01, "{noise:?} at {corner:?}");
    // fit: all nodes in view
    assert!(rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Fit, padding: 20.0, ..ViewInfo::default() }));
    ui.update(640.0, 440.0);
    let content = ui.layout(g).unwrap().content;
    for id in ["noise", "mix", "out"] {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        assert!(r.x >= content.x + 19.0 && r.y >= content.y + 19.0 && r.x + r.width <= content.x + content.width - 19.0 && r.y + r.height <= content.y + content.height - 19.0, "{id}: {r:?}");
    }
}

#[test]
fn a_change_in_one_node_reads_that_node_only() {
    let (mut ui, g) = setup();
    frame(&mut ui);
    // the app moves a node: one layout of the graph, and the wire follows
    let before = mid(&ui, "e1-label");
    ui.set(ui.find("mix").unwrap(), "x", 400.0).unwrap();
    frame(&mut ui);
    let after = mid(&ui, "e1-label");
    assert!((after.0 - before.0 - 50.0).abs() < 2.0, "{before:?} -> {after:?}");
    assert_eq!(rf_nodegraph::view(&mut ui, g), Some(Viewport::default()));
}

#[test]
fn keys_move_the_selection_and_change_the_view() {
    let (mut ui, g) = setup();
    let r = ui.screen_rect(ui.find("noise").unwrap()).unwrap();
    click(&mut ui, (r.x + 30.0, r.y + 10.0), Modifiers::default());
    assert_eq!(emitted(&key(&mut ui, Key::Right, Modifiers::default())), vec!["graph.move noise 40 40 50 40"]);
    assert_eq!(emitted(&key(&mut ui, Key::Down, Modifiers { shift: true, ..Modifiers::default() })), vec!["graph.move noise 50 40 50 90"]);
    assert_eq!(num(&ui, "noise", "y"), 90.0);
    // the zoom keys glide (tests/zoom.rs): let the clock run
    let glide = |ui: &mut Ui| {
        for _ in 0..30 {
            ui.set_time(ui.now() + 1.0 / 60.0);
            frame(ui);
        }
    };
    key(&mut ui, Key::Char('+'), Modifiers::default());
    glide(&mut ui);
    assert!((rf_nodegraph::view(&mut ui, g).unwrap().zoom - 1.2).abs() < 1e-5);
    key(&mut ui, Key::Char('0'), Modifiers::default());
    glide(&mut ui);
    assert!((rf_nodegraph::view(&mut ui, g).unwrap().zoom - 1.0).abs() < 1e-6);
    // PageDown goes to the next node, Ctrl+A selects all
    assert_eq!(emitted(&key(&mut ui, Key::PageDown, Modifiers::default())), vec!["graph.select mix"]);
    assert_eq!(emitted(&key(&mut ui, Key::Char('a'), Modifiers { ctrl: true, ..Modifiers::default() })), vec!["graph.select noise mix out"]);
}
