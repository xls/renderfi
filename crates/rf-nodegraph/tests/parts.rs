//! The optional parts of the node graph, and its looks.

use renderfi::{Action, Cmd, Input, Key, Modifiers, NodeId, PointerButton, Ui, Value};
use rf_nodegraph::{GraphChange, ViewInfo, ViewMode};

fn setup(page: &str, width: f32, height: f32) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    rf_nodegraph::install(&mut ui).unwrap();
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(width, height);
    ui.display_list();
    let g = ui.find("g").unwrap();
    (ui, g)
}

fn frame(ui: &mut Ui) {
    ui.update(600.0, 400.0);
    ui.display_list();
}

fn mid(ui: &Ui, id: &str) -> (f32, f32) {
    let r = ui.screen_rect(ui.find(id).unwrap_or_else(|| panic!("no node {id}"))).unwrap();
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn drag(ui: &mut Ui, from: (f32, f32), to: (f32, f32)) -> Vec<Action> {
    let mut out = ui.input(Input::PointerMove { x: from.0, y: from.1 });
    out.extend(ui.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() }));
    out.extend(ui.input(Input::PointerMove { x: (from.0 + to.0) * 0.5, y: (from.1 + to.1) * 0.5 }));
    frame(ui);
    out.extend(ui.input(Input::PointerMove { x: to.0, y: to.1 }));
    out.extend(ui.input(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary }));
    frame(ui);
    out
}

fn click(ui: &mut Ui, at: (f32, f32)) -> Vec<Action> {
    drag(ui, at, at)
}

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

/// The stroked paths in the display list: (commands in the path, color,
/// width, dash, dash offset).
fn wires(ui: &mut Ui) -> Vec<(usize, u32, f32, Vec<f32>, f32)> {
    fn walk(cmds: &[Cmd], out: &mut Vec<(usize, u32, f32, Vec<f32>, f32)>) {
        for c in cmds {
            match c {
                Cmd::Path { path, stroke: Some((renderfi::Paint::Solid(color), style)), .. } => out.push((path.verbs.len(), *color, style.width, style.dash.to_vec(), style.dash_offset)),
                Cmd::List { list, .. } => walk(&list.cmds, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&ui.display_list().cmds, &mut out);
    out
}

/// How many filled paths (arrow heads) the display list has.
fn heads(ui: &mut Ui) -> usize {
    fn walk(cmds: &[Cmd]) -> usize {
        cmds.iter()
            .map(|c| match c {
                Cmd::Path { fill: Some(_), stroke: None, .. } => 1,
                Cmd::List { list, .. } => walk(&list.cmds),
                _ => 0,
            })
            .sum()
    }
    walk(&ui.display_list().cmds)
}

const NODES: &str = r##"
    <graph-node id="a" x="20" y="20"><text class="node-title">A</text>
      <box class="node-row"><text class="grow">Out</text><node-port id="a-out" name="out" side="right"/></box></graph-node>
    <graph-node id="b" x="260" y="40"><text class="node-title">B</text>
      <box class="node-row"><node-port id="b-in" name="in" side="left"/><text>In</text></box>
      <box class="node-row"><text class="grow">Out</text><node-port id="b-out" name="out" side="right"/></box></graph-node>
    <graph-node id="c" x="260" y="200"><text class="node-title">C</text>
      <box class="node-row"><node-port id="c-in" name="in" side="left"/><text>In</text></box></graph-node>
"##;

fn page(attrs: &str, more: &str) -> String {
    format!("<box style=\"width: 600; height: 400\"><node-graph id=\"g\" {attrs} style=\"width: 600; height: 400\">{NODES}{more}</node-graph></box>")
}

#[test]
fn css_styles_the_wires_and_an_animation_makes_the_dashes_run() {
    let more = r##"
      <style>
        graph-edge.hot { color: #ff0000; --rf-edge-width: 4; --rf-edge-marker-end: arrow }
      </style>
      <graph-edge from="a.out" to="b.in" class="hot"/>
      <graph-edge from="a.out" to="c.in" kind="step" animated/>"##;
    let (mut ui, _g) = setup(&page("", more), 600.0, 400.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    let w = wires(&mut ui);
    assert_eq!(w.len(), 2, "one path per look: {w:?}");
    let hot = w.iter().find(|w| w.1 == 0xFFFF_0000).expect("the red wire");
    assert_eq!((hot.2, hot.3.clone()), (4.0, vec![]));
    assert_eq!(heads(&mut ui), 1, "the arrow head of the red wire");
    let flow = w.iter().find(|w| w.1 != 0xFFFF_0000).unwrap();
    assert_eq!((flow.0, flow.2, flow.3.clone(), flow.4), (6, 2.0, vec![6.0, 4.0], 0.0), "a step line with dashes");
    // the CSS animation moves the dash offset: the graph asks for frames
    assert!(ui.is_animating());
    ui.set_time(0.25);
    frame(&mut ui);
    let w = wires(&mut ui);
    let flow = w.iter().find(|w| w.1 != 0xFFFF_0000).unwrap();
    assert!((flow.4 + 5.0).abs() < 0.5, "half of the animation: the dashes are half a period on ({})", flow.4);
}

#[test]
fn far_away_nodes_are_boxes_and_nodes_out_of_view_are_not_drawn() {
    let (mut ui, g) = setup(&page("", r#"<graph-edge from="a.out" to="b.in"/>"#), 600.0, 400.0);
    let glyphs = |ui: &mut Ui| {
        fn walk(cmds: &[Cmd]) -> usize {
            cmds.iter()
                .map(|c| match c {
                    Cmd::Glyphs { .. } => 1,
                    Cmd::List { list, .. } => walk(&list.cmds),
                    _ => 0,
                })
                .sum()
        }
        walk(&ui.display_list().cmds)
    };
    let all = glyphs(&mut ui);
    assert!(all >= 7, "titles and labels of three nodes: {all}");
    // pan node A out of view: its text is not drawn any more
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: -200.0, pan_y: 0.0, zoom: 1.0, padding: 0.0 });
    ui.update(600.0, 400.0);
    assert!(!ui.stats().relayout);
    let some = glyphs(&mut ui);
    assert!(some < all && some > 0, "{some} of {all}");
    // far out: no node is drawn as UI, the graph paints boxes
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: 0.0, pan_y: 0.0, zoom: 0.2, padding: 0.0 });
    ui.update(600.0, 400.0);
    assert!(!ui.stats().relayout);
    assert_eq!(glyphs(&mut ui), 0);
    assert_eq!(wires(&mut ui).len(), 1, "the wires stay");
    // and back
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: 0.0, pan_y: 0.0, zoom: 1.0, padding: 0.0 });
    ui.update(600.0, 400.0);
    assert_eq!(glyphs(&mut ui), all);
}

#[test]
fn the_minimap_shows_the_view_and_moves_it_and_the_controls_zoom() {
    let more = r##"<graph-minimap id="map" place="bottom-right"/><graph-controls id="controls" place="bottom-left"/>
      <graph-panel id="panel" place="top-right"><text>3 nodes</text></graph-panel>"##;
    let (mut ui, g) = setup(&page("", more), 600.0, 400.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    let map = ui.screen_rect(ui.find("map").unwrap()).unwrap();
    assert_eq!((map.x + map.width, map.y + map.height), (590.0, 390.0), "in the corner, with a gap");
    let panel = ui.screen_rect(ui.find("panel").unwrap()).unwrap();
    assert_eq!((panel.x + panel.width, panel.y), (590.0, 10.0));
    // the panels do not pan or zoom
    rf_nodegraph::set_view(&mut ui, g, &ViewInfo { mode: ViewMode::Set, pan_x: 50.0, pan_y: 30.0, zoom: 1.5, padding: 0.0 });
    frame(&mut ui);
    assert_eq!(ui.screen_rect(ui.find("map").unwrap()).unwrap(), map);
    let paints = ui.native_stats(ui.find("map").unwrap()).unwrap().paints;
    assert!(paints >= 2, "the minimap was painted again for the new view");
    // a press in the minimap moves the view
    let before = rf_nodegraph::view(&mut ui, g).unwrap();
    click(&mut ui, (map.x + 20.0, map.y + 20.0));
    let after = rf_nodegraph::view(&mut ui, g).unwrap();
    assert!(after.pan != before.pan && after.zoom == before.zoom, "{before:?} -> {after:?}");
    // the buttons of the controls: zoom in, zoom out, show all, lock (they
    // glide: tests/zoom.rs; here the clock runs past the end)
    let controls = ui.find("controls").unwrap();
    let buttons: Vec<NodeId> = ui.context().node(controls).unwrap().children.clone();
    assert_eq!(buttons.len(), 4);
    let glide = |ui: &mut Ui| {
        for _ in 0..30 {
            ui.set_time(ui.now() + 1.0 / 60.0);
            frame(ui);
        }
    };
    let at = |ui: &Ui, n: NodeId| {
        let r = ui.screen_rect(n).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    let p = at(&ui, buttons[0]);
    click(&mut ui, p);
    glide(&mut ui);
    assert!((rf_nodegraph::view(&mut ui, g).unwrap().zoom - 1.8).abs() < 1e-4);
    let p = at(&ui, buttons[2]);
    click(&mut ui, p);
    glide(&mut ui);
    let fit = rf_nodegraph::view(&mut ui, g).unwrap();
    assert!(fit.zoom <= 1.0 && fit.zoom > 0.5, "{fit:?}");
}

#[test]
fn a_resizer_a_toolbar_and_a_group() {
    let more = r##"
      <graph-node id="group" type="group" x="10" y="250" w="200" h="120"><text>Group</text></graph-node>
      <graph-node id="kid" parent="group" x="30" y="290"><text class="node-title">Kid</text>
        <node-toolbar id="bar"><graph-button id="del" do="delete"><text>x</text></graph-button></node-toolbar>
        <node-resizer id="grip"/></graph-node>"##;
    let (mut ui, _g) = setup(&page("snap=\"10\"", more), 600.0, 400.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    let group = ui.screen_rect(ui.find("group").unwrap()).unwrap();
    assert_eq!((group.width, group.height), (200.0, 120.0), "w and h give the size");
    // the toolbar shows only while the node is hovered or selected
    assert!(ui.screen_rect(ui.find("bar").unwrap()).is_none_or(|r| r.width == 0.0));
    // drag the grip: the node grows
    let kid = ui.screen_rect(ui.find("kid").unwrap()).unwrap();
    let grip = mid(&ui, "grip");
    let actions = drag(&mut ui, grip, (grip.0 + 42.0, grip.1 + 31.0));
    let (w, h) = (num(&ui, "kid", "w"), num(&ui, "kid", "h"));
    assert!((w - (kid.width as f64 + 40.0)).abs() <= 5.0 && (h - (kid.height as f64 + 30.0)).abs() <= 5.0, "{w} x {h} from {kid:?}");
    assert_eq!(emitted(&actions), vec![format!("graph.resize kid {} {} {w} {h}", kid.width, kid.height)]);
    // a drag of the group takes its child along
    let actions = drag(&mut ui, (group.x + 190.0, group.y + 10.0), (group.x + 190.0 + 40.0, group.y + 10.0));
    assert_eq!(emitted(&actions), vec!["graph.select group", "graph.move group 10 250 50 250;kid 30 290 70 290"]);
    // select the child: its toolbar shows, and its button deletes the node
    let kid = ui.screen_rect(ui.find("kid").unwrap()).unwrap();
    click(&mut ui, (kid.x + 20.0, kid.y + 10.0));
    let bar = ui.screen_rect(ui.find("bar").unwrap()).unwrap();
    assert!(bar.width > 0.0 && bar.y + bar.height <= kid.y, "over the node: {bar:?} / {kid:?}");
    let del = mid(&ui, "del");
    let actions = click(&mut ui, del);
    assert_eq!(emitted(&actions), vec!["graph.delete kid"]);
    assert!(ui.find("kid").is_none());
}

#[test]
fn copy_paste_and_cut() {
    let (mut ui, g) = setup(&page("", r#"<graph-edge from="a.out" to="b.in"/><graph-edge from="b.out" to="c.in"/>"#), 600.0, 400.0);
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    let key = |ui: &mut Ui, key: Key, mods: Modifiers| {
        let out = ui.input(Input::Key { key, pressed: true, mods });
        frame(ui);
        out
    };
    // select A and B (a box over both), copy, paste
    let a = ui.screen_rect(ui.find("a").unwrap()).unwrap();
    click(&mut ui, (a.x + 20.0, a.y + 10.0));
    let b = ui.screen_rect(ui.find("b").unwrap()).unwrap();
    let mut out = ui.input(Input::PointerMove { x: b.x + 20.0, y: b.y + 10.0 });
    out.extend(ui.input(Input::PointerDown { x: b.x + 20.0, y: b.y + 10.0, button: PointerButton::Primary, mods: Modifiers { shift: true, ..Modifiers::default() } }));
    out.extend(ui.input(Input::PointerUp { x: b.x + 20.0, y: b.y + 10.0, button: PointerButton::Primary }));
    frame(&mut ui);
    assert_eq!(emitted(&out), vec!["graph.select a b"]);
    assert_eq!(emitted(&key(&mut ui, Key::Char('c'), ctrl)), vec!["graph.copy a b"]);
    let pasted = key(&mut ui, Key::Char('v'), ctrl);
    assert!(matches!(rf_nodegraph::changes(&pasted)[..], [(_, GraphChange::Paste { .. })]), "{:?}", emitted(&pasted));
    // the copies have new ids, are selected, and the wire between them came along
    assert!(ui.find("a-2").is_some() && ui.find("b-2").is_some());
    assert_eq!(rf_nodegraph::selection(&mut ui, g), vec!["a-2", "b-2"]);
    let edges: Vec<String> = {
        let ctx = ui.context();
        ctx.node(g).unwrap().children.iter().filter_map(|&c| Some(format!("{}->{}", ctx.get(c, "from").ok()?.as_str()?, ctx.get(c, "to").ok()?.as_str()?))).collect()
    };
    assert_eq!(edges, vec!["a.out->b.in", "b.out->c.in", "a-2.out->b-2.in"]);
    // undo takes the copies out
    assert!(rf_nodegraph::undo(&mut ui, g));
    frame(&mut ui);
    assert!(ui.find("a-2").is_none());
}

#[test]
fn a_controlled_graph_only_reports() {
    let (mut ui, g) = setup(&page("controlled", r#"<graph-edge from="a.out" to="b.in"/>"#), 600.0, 400.0);
    let a = ui.screen_rect(ui.find("a").unwrap()).unwrap();
    let actions = drag(&mut ui, (a.x + 20.0, a.y + 10.0), (a.x + 60.0, a.y + 40.0));
    assert_eq!(emitted(&actions), vec!["graph.select a", "graph.move a 20 20 60 50"]);
    // nothing changed: the app decides
    assert_eq!((num(&ui, "a", "x"), num(&ui, "a", "y")), (20.0, 20.0));
    assert_eq!(ui.get(ui.find("a").unwrap(), "selected").unwrap(), Value::Bool(false));
    assert_eq!(ui.screen_rect(ui.find("a").unwrap()).unwrap(), a, "the node is drawn where its properties say");
    let children = ui.context().node(g).unwrap().children.len();
    let (from, to) = (mid(&ui, "b-out"), mid(&ui, "c-in"));
    let actions = drag(&mut ui, from, to);
    assert_eq!(emitted(&actions), vec!["graph.connect b.out->c.in"]);
    assert_eq!(ui.context().node(g).unwrap().children.len(), children);
    // the app does it: from the changes
    for (graph, change) in rf_nodegraph::changes(&actions) {
        if let GraphChange::Connect { from, to } = change {
            let e = ui.add(Some(graph), "graph-edge", "").unwrap();
            ui.set(e, "from", from.as_str()).unwrap();
            ui.set(e, "to", to.as_str()).unwrap();
        }
    }
    frame(&mut ui);
    assert_eq!(wires(&mut ui).iter().map(|w| w.0).sum::<usize>(), 4, "two wires now");
}

#[test]
fn a_custom_node_type_is_a_component_and_a_wire_holds_a_widget() {
    let src = r##"
<box style="width: 600; height: 400">
  <component name="demo:gain-node" scoped base="graph-node" props="title gain:float=0.5">
    <text class="node-title">{title}</text>
    <box class="node-row"><node-port name="in" side="left"/><text class="grow">In</text><node-port name="out" side="right"/></box>
    <slider part="gain" value="{gain}"/>
    <slot/>
  </component>
  <node-graph id="g" style="width: 600; height: 400">
    <demo:gain-node id="one" x="20" y="20" title="One" gain="0.25"/>
    <demo:gain-node id="two" x="300" y="120" title="Two"><text id="extra">More</text></demo:gain-node>
    <graph-edge id="wire" from="one.out" to="two.in">
      <select id="mode" value="mix"><option value="mix">Mix</option><option value="add">Add</option></select>
    </graph-edge>
  </node-graph>
</box>"##;
    let (mut ui, _g) = setup(src, 600.0, 400.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    assert_eq!(wires(&mut ui).len(), 1, "the ports inside the components are found");
    let one = ui.screen_rect(ui.find("one").unwrap()).unwrap();
    assert_eq!((one.x, one.y), (20.0, 20.0));
    // the select sits on the wire, and it is a real select
    let select = ui.screen_rect(ui.find("mode").unwrap()).unwrap();
    let two = ui.screen_rect(ui.find("two").unwrap()).unwrap();
    assert!(select.x > one.x + one.width - 10.0 && select.x + select.width < two.x + 10.0, "{select:?} between {one:?} and {two:?}");
    let actions = click(&mut ui, (select.x + select.width / 2.0, select.y + select.height / 2.0));
    assert_eq!(emitted(&actions), Vec::<String>::new(), "the press was the select's, not the graph's");
    // a drag of the component node by its title moves it
    let actions = drag(&mut ui, (one.x + 30.0, one.y + 10.0), (one.x + 70.0, one.y + 10.0));
    assert_eq!(emitted(&actions), vec!["graph.select one", "graph.move one 20 20 60 20"]);
}

#[test]
fn a_path_function_draws_the_wires_and_tools_see_them() {
    let (mut ui, g) = setup(&page("", r#"<graph-edge from="a.out" to="b.in"/>"#), 600.0, 400.0);
    rf_nodegraph::set_edge_path(&mut ui, g, |e, out| {
        // a line with one corner
        out.extend([renderfi::PathVerb::MoveTo(e.from.0, e.from.1), renderfi::PathVerb::LineTo(e.to.0, e.from.1), renderfi::PathVerb::LineTo(e.to.0, e.to.1)]);
        true
    });
    frame(&mut ui);
    assert_eq!(wires(&mut ui).iter().map(|w| w.0).collect::<Vec<_>>(), vec![3]);
    // the inspector's parts: one per wire in view
    let parts = ui.select_regions("#g >> edge").unwrap();
    assert_eq!(parts, vec![(g, "edge:a.out->b.in".to_string())]);
    // screen readers get the wire as a link
    fn has_link(n: &renderfi::AccessNode) -> bool {
        (n.role == "link" && n.name == "a.out to b.in") || n.children.iter().any(has_link)
    }
    assert!(ui.accessibility_tree().is_some_and(|root| has_link(&root)), "the wire is in the accessibility tree");
}
