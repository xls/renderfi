//! The code of docs/guide/node-graph.md. The guide shows the regions of
//! this file; `cargo test -p rf-nodegraph --test guide` runs them.
//!
//!   cargo run --release -p rf-nodegraph --example guide_nodegraph

use renderfi::{Action, Input, Modifiers, NodeId, PointerButton, Ui};

// region: setup
const PAGE: &str = r##"
<box style="width: 640; height: 360; background-color: #16181c; color: #d8dbe0">
  <node-graph id="graph" grid="dots" snap="10" style="flex-grow: 1">
    <graph-node id="noise" x="40" y="40">
      <text class="node-title">Noise</text>
      <box class="node-row"><text class="grow">Value</text><text text={noise.value}>0.50</text><node-port name="out" side="right" kind="float"/></box>
      <slider min="0" max="10" value="4" on-change="noise.scale"/>
    </graph-node>
    <graph-node id="mix" x="320" y="120">
      <text class="node-title">Mix</text>
      <box class="node-row"><node-port name="a" side="left" kind="float"/><text>A</text></box>
      <box class="node-row"><node-port name="b" side="left" kind="float"/><text>B</text></box>
    </graph-node>
    <graph-edge from="noise.out" to="mix.a" animated/>
    <graph-minimap place="bottom-right"/>
  </node-graph>
</box>"##;

/// A UI with a node graph. `rf_nodegraph::install` adds the node types,
/// the default look and the hook that runs the graphs.
pub fn setup() -> (Ui, NodeId) {
    let mut ui = Ui::new();
    // the widgets inside the nodes (the slider) run in the UI
    rf_widgets::Widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets").attach(&mut ui);
    rf_nodegraph::install(&mut ui).expect("the node graph");
    let root = ui.load_markup(PAGE).expect("markup");
    ui.set_root(root).unwrap();
    ui.set_data("noise.value", "0.50");
    ui.update(640.0, 360.0);
    let graph = ui.find("graph").expect("the graph");
    (ui, graph)
}
// endregion

// region: edits
/// What the app does with the actions of `Ui::input`. The graph has done
/// the edit already (it is not `controlled`): the app only follows.
pub fn follow(actions: &[Action]) -> Vec<String> {
    use rf_nodegraph::GraphChange;
    let mut log = Vec::new();
    for (_graph, change) in rf_nodegraph::changes(actions) {
        match change {
            GraphChange::Move(nodes) => nodes.iter().for_each(|(id, _from, to)| log.push(format!("{id} is at {} {}", to.0, to.1))),
            GraphChange::Connect { from, to } => log.push(format!("{from} feeds {to}")),
            GraphChange::Delete(items) => log.push(format!("{} gone", items.join(", "))),
            _ => {}
        }
    }
    log
}
// endregion

/// Where the pictures of the guide go: out/guide in the repository.
fn picture(name: &str) -> String {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/guide");
    std::fs::create_dir_all(dir).ok();
    format!("{dir}/{name}")
}

fn drag(ui: &mut Ui, from: (f32, f32), to: (f32, f32)) -> Vec<Action> {
    let mut out = ui.input(Input::PointerMove { x: from.0, y: from.1 });
    out.extend(ui.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() }));
    out.extend(ui.input(Input::PointerMove { x: (from.0 + to.0) / 2.0, y: (from.1 + to.1) / 2.0 }));
    out.extend(ui.input(Input::PointerMove { x: to.0, y: to.1 }));
    out.extend(ui.input(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary }));
    ui.update(640.0, 360.0);
    out
}

fn middle(ui: &Ui, selector: &str) -> (f32, f32) {
    let node = ui.select(selector).expect("a selector")[0];
    let r = ui.screen_rect(node).expect("a box");
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// A user drags a node and pulls a wire. Returns what `follow` logged.
pub fn user_edits() -> Vec<String> {
    let (mut ui, _graph) = setup();
    let title = middle(&ui, "#noise .node-title");
    let mut log = follow(&drag(&mut ui, title, (title.0 + 20.0, title.1 + 40.0)));
    let (from, to) = (middle(&ui, "#noise node-port"), middle(&ui, "#mix node-port[name=b]"));
    log.extend(follow(&drag(&mut ui, from, to)));
    ui.render_to_image(&picture("nodegraph.png"), &renderfi::ImageOptions::new(640, 360)).expect("png");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    log
}

// region: controlled
/// A controlled graph: the model is the app's (a store, a document). The
/// graph reports, the app changes its model, and the model sets the nodes.
pub fn controlled() -> (f64, usize) {
    use rf_nodegraph::GraphChange;
    let (mut ui, graph) = setup();
    ui.set(graph, "controlled", true).unwrap();
    ui.update(640.0, 360.0);
    let title = middle(&ui, "#noise .node-title");
    let actions = drag(&mut ui, title, (title.0 + 20.0, title.1 + 40.0));
    for (graph, change) in rf_nodegraph::changes(&actions) {
        match change {
            // (an app writes to its store here; a live query then sets x and y)
            GraphChange::Move(nodes) => {
                for (id, _from, to) in nodes {
                    let node = ui.find(&id).unwrap();
                    ui.set(node, "x", to.0 as f64).unwrap();
                    ui.set(node, "y", to.1 as f64).unwrap();
                }
            }
            GraphChange::Connect { from, to } => {
                let edge = ui.add(Some(graph), "graph-edge", "").unwrap();
                ui.set(edge, "from", from.as_str()).unwrap();
                ui.set(edge, "to", to.as_str()).unwrap();
            }
            _ => {}
        }
    }
    ui.update(640.0, 360.0);
    let x = ui.get(ui.find("noise").unwrap(), "x").unwrap().as_f32().unwrap() as f64;
    (x, ui.context().node(graph).unwrap().children.len())
}
// endregion

// region: view
/// The view from code: fit it, and convert between graph and window.
pub fn view() -> (f32, (f32, f32)) {
    use rf_nodegraph::{PointInfo, PointSpace, ViewInfo, ViewMode};
    let (mut ui, graph) = setup();
    // show everything, with 30 pixels of room
    rf_nodegraph::set_view(&mut ui, graph, &ViewInfo { mode: ViewMode::Fit, padding: 30.0, ..ViewInfo::default() });
    ui.update(640.0, 360.0);
    let zoom = rf_nodegraph::view(&mut ui, graph).unwrap().zoom;
    // the pointer at (320, 180) in the window: which graph point is that?
    let at = rf_nodegraph::convert_point(&mut ui, graph, &PointInfo { space: PointSpace::ScreenToGraph, x: 320.0, y: 180.0 }).unwrap();
    // put a new node there
    let node = ui.load_markup(r#"<graph-node id="new"><text class="node-title">New</text></graph-node>"#).unwrap();
    ui.set(node, "x", at.0 as f64).unwrap();
    ui.set(node, "y", at.1 as f64).unwrap();
    ui.append_child(graph, node).unwrap();
    ui.update(640.0, 360.0);
    let r = ui.screen_rect(node).unwrap();
    (zoom, (r.x.round(), r.y.round()))
}
// endregion

// region: validate
/// Your own rule for connections, and your own line for the wires.
pub fn rules(ui: &mut Ui, graph: NodeId) {
    // no wire from a node to itself is the graph's rule; this one adds:
    // a node takes at most one wire from each other node
    rf_nodegraph::set_validator(ui, graph, |c| c.from_node != c.to_node && &*c.to_port != "locked");
    // a wire as one straight line with a kink in the middle
    rf_nodegraph::set_edge_path(ui, graph, |e, out| {
        use renderfi::PathVerb::{LineTo, MoveTo};
        let mid = (e.from.0 + e.to.0) / 2.0;
        out.extend([MoveTo(e.from.0, e.from.1), LineTo(mid, e.from.1), LineTo(mid, e.to.1), LineTo(e.to.0, e.to.1)]);
        true
    });
}
// endregion

// region: own
use renderfi::links::{self, LinkShape, Side};
use renderfi::native::{Children, Event, Handled, NativeWidget, Paint, Painter, Rect, Size, StrokeStyle, Viewport, WidgetCx};
use renderfi::{Path, PathVerb};
use std::sync::Arc;

/// `<link-board>`: its children are cards at `left` and `top`; it draws a
/// line from each card to the next one, and a drag pans. The same blocks
/// as the node graph, in 60 lines.
#[derive(Default)]
pub struct LinkBoard {
    view: Viewport,
    /// All lines as one path: made again only when a card moved.
    lines: Option<Arc<Path>>,
    drag: Option<(f32, f32)>,
}

impl NativeWidget for LinkBoard {
    fn places_children(&self) -> bool {
        true
    }

    /// Each child goes where its `data-x` and `data-y` say, through the view.
    fn layout(&mut self, cx: &mut WidgetCx, _size: Size, children: &mut Children) {
        for i in 0..children.len() {
            let node = children.node(i);
            // (a free `data-` attribute is text)
            let at = |name: &str| cx.context().get(node, name).ok().and_then(|v| v.as_str()?.parse::<f32>().ok()).unwrap_or(0.0);
            let size = children.measure(i, Size::new(f32::INFINITY, f32::INFINITY));
            let rect = Rect::new(at("data-x"), at("data-y"), size.width, size.height);
            children.place_with(i, rect, self.view.child_matrix(rect), 1.0);
        }
        self.lines = None;
        cx.request_repaint();
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let lines = self.lines.get_or_insert_with(|| {
            // where layout put the children: the anchors of the lines
            let boxes: Vec<Rect> = cx.children().iter().filter_map(|&c| cx.rect_of(c)).collect();
            let mut verbs: Vec<PathVerb> = Vec::new();
            for pair in boxes.windows(2) {
                links::link(&mut verbs, (Side::Right.anchor(pair[0]), Side::Right), (Side::Left.anchor(pair[1]), Side::Left), LinkShape::Bezier);
            }
            Arc::new(Path::new(verbs))
        });
        // one draw command for all lines, through the same view as the children
        p.push_transform(self.view.transform());
        let style = StrokeStyle { width: 2.0, cap: renderfi::native::LineCap::Round, join: renderfi::native::LineJoin::Round, miter_limit: 4.0, dash: Arc::from([]), dash_offset: 0.0 };
        p.stroke_path(lines, Paint::Solid(cx.color_var("--accent", 0xFF4A_8CFF)), style);
        p.pop_transform();
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { x, y, .. } => self.drag = Some((x, y)),
            Event::PointerMove { x, y, .. } if self.drag.is_some() => {
                let last = self.drag.replace((x, y)).unwrap();
                self.view.pan = (self.view.pan.0 + x - last.0, self.view.pan.1 + y - last.1);
                // no layout: the children are drawn in another place
                let boxes: Vec<Option<Rect>> = cx.children().iter().map(|&c| cx.rect_of(c)).collect();
                for (i, rect) in boxes.into_iter().enumerate() {
                    if let Some(rect) = rect {
                        cx.move_child(i, self.view.child_matrix(rect), 1.0);
                    }
                }
                cx.request_repaint();
            }
            Event::PointerUp { .. } => self.drag = None,
            _ => return Handled::No,
        }
        Handled::Yes
    }
}

/// The board in a page: two cards and the line between them. Returns
/// where the second card is drawn before and after a pan by (30, 10).
pub fn link_board() -> ((f32, f32), (f32, f32)) {
    let mut ui = Ui::new();
    ui.register_native("link-board", "box", Vec::new(), &[], |_| Box::new(LinkBoard::default())).expect("link-board");
    let root = ui
        .load_markup(
            r##"<box style="background-color: #16181c; color: #d8dbe0">
  <style> .card { padding: 8 12; border-radius: 6; background-color: #2a2e35 } </style>
  <link-board id="board" style="width: 400; height: 200">
    <box class="card" data-x="20" data-y="30"><text>From</text></box>
    <box id="to" class="card" data-x="240" data-y="120"><text>To</text></box>
  </link-board>
</box>"##,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    let at = |ui: &Ui| ui.screen_rect(ui.find("to").unwrap()).map(|r| (r.x, r.y)).unwrap();
    let before = at(&ui);
    ui.input(Input::PointerMove { x: 300.0, y: 30.0 });
    ui.input(Input::PointerDown { x: 300.0, y: 30.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerMove { x: 330.0, y: 40.0 });
    ui.input(Input::PointerUp { x: 330.0, y: 40.0, button: PointerButton::Primary });
    ui.update(400.0, 200.0);
    assert!(!ui.stats().relayout, "a pan is no layout");
    ui.render_to_image(&picture("link_board.png"), &renderfi::ImageOptions::new(400, 200)).expect("png");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    (before, at(&ui))
}
// endregion

#[allow(dead_code)]
fn main() {
    println!("{:?}", user_edits());
    println!("{:?}", controlled());
    println!("{:?}", view());
    let (mut ui, graph) = setup();
    rules(&mut ui, graph);
    println!("{:?}", link_board());
}
