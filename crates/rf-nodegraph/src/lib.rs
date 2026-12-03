//! A node graph editor for renderfi.
//!
//! The nodes are real UI: a `graph-node` holds any markup (text, live
//! values, sliders, selects, images). The graph only draws the wires
//! between the ports, and it pans and zooms.
//!
//! ```html
//! <node-graph id="g" grid="dots" snap="10" style="flex-grow: 1">
//!   <graph-node id="noise" x="40" y="40">
//!     <text class="node-title">Noise</text>
//!     <box class="node-row"><text class="grow">Value</text><node-port name="out" side="right" kind="float"/></box>
//!   </graph-node>
//!   <graph-node id="mix" x="300" y="80">
//!     <text class="node-title">Mix</text>
//!     <box class="node-row"><node-port name="a" side="left" kind="float"/><text>A</text></box>
//!     <slider value="0.5"/>
//!   </graph-node>
//!   <graph-edge from="noise.out" to="mix.a" kind="bezier" animated/>
//!   <graph-minimap place="bottom-right"/>
//!   <graph-controls place="bottom-left"/>
//! </node-graph>
//! ```
//!
//! Call [`install`] once per `Ui`, before markup that uses the types.
//!
//! - **Nodes.** `graph-node` has `x` and `y` in graph units (pixels at
//!   zoom 1). Its size comes from its content and CSS, or from `w` and
//!   `h`. A custom node type is a component with `base="graph-node"`.
//! - **Ports.** `node-port` is a small box that layout places anywhere in
//!   the node. The graph reads where it is and ends the wires there.
//! - **Edges.** `graph-edge` names two ports (`node.port`). CSS styles
//!   the wire: `color`, `--rf-edge-width`, `--rf-edge-dash`,
//!   `--rf-edge-dash-offset`, `--rf-edge-marker-start` and `--rf-edge-marker-end`.
//!   A child of the edge is its label, placed at the middle of the wire.
//! - **Editing.** Every edit comes out of `Ui::input` as an action with
//!   event "emit" and a name that starts with `graph.` ([`changes`] reads
//!   them). By default the graph also does the edit (it moves the node,
//!   adds the edge). With `controlled` it only reports, and the app
//!   changes the tree.
//!
//! The graph is written with the public blocks of `renderfi::native`: a
//! widget that places its children through a [`Viewport`], reads the
//! laid-out place of nodes below it (`WidgetCx::rect_of`), draws all
//! lines of one look as one path (`renderfi::links`,
//! `Painter::stroke_path`) and tests the pointer against them
//! (`links::distance`). You can write such a widget with the same blocks.

mod edits;
mod graph;
mod minimap;

pub use edits::{GraphChange, NodeMove, apply, changes};
pub use graph::{Connection, EdgePath, NodeGraph};
pub use renderfi::native::{LinkShape, Side, Viewport};

use renderfi::native::prop;
use renderfi::{Error, Kind, NodeId, PropDesc, Ui, Value, flags};
use std::sync::atomic::{AtomicBool, Ordering};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The default look, as CSS. [`install`] adds it as the stylesheet
/// [`STYLE_SHEET`]; your own sheets come after it and can change it.
pub const STYLE: &str = include_str!("style.css");
/// The name of the stylesheet with the default look.
pub const STYLE_SHEET: &str = "nodegraph";

/// The icons of the controls, registered as `<svg src="graph-...">`:
/// lines in a 16 x 16 box that draw with `currentColor`.
const ICONS: &[(&str, &str)] = &[
    ("graph-zoom-in", r#"<path d="M3 8 L13 8 M8 3 L8 13"/>"#),
    ("graph-zoom-out", r#"<path d="M3 8 L13 8"/>"#),
    ("graph-fit", r#"<path d="M2.5 6 L2.5 2.5 L6 2.5 M10 2.5 L13.5 2.5 L13.5 6 M13.5 10 L13.5 13.5 L10 13.5 M6 13.5 L2.5 13.5 L2.5 10"/>"#),
    ("graph-lock", r#"<rect x="3.5" y="7.5" width="9" height="6" rx="1.2"/><path d="M5.5 7.5 L5.5 5.2 C5.5 2 10.5 2 10.5 5.2 L10.5 7.5"/>"#),
    ("graph-unlock", r#"<rect x="3.5" y="7.5" width="9" height="6" rx="1.2"/><path d="M5.5 7.5 L5.5 5.2 C5.5 2 10.5 2 10.5 4.2"/>"#),
];

/// The controls of a graph, as React Flow's `<Controls>`: zoom in, zoom
/// out, show all and lock, in a column. The graph disables the zoom
/// buttons at the limits and checks the lock while the graph is `readonly`.
const CONTROLS: &str = r#"<component name="graph-controls" scoped base="graph-panel" doc="Zoom buttons, show all and lock for a node-graph, as React Flow's Controls.">
  <style scoped>
    graph-button {
      width: 28px; height: 28px; flex-shrink: 0; align-items: center; justify-content: center;
      color: var(--rf-graph-control-fg, var(--rf-graph-text, #d8dbe0)); cursor: pointer;
      border-bottom: 1px solid var(--rf-graph-control-line, var(--rf-graph-node-line, var(--rf-border, #353a43)));
    }
    graph-button:last-child { border-bottom-width: 0 }
    graph-button > svg { width: 14px; height: 14px; flex-shrink: 0; pointer-events: none }
    graph-button:hover { background-color: var(--rf-graph-control-hover, #ffffff18) }
    graph-button:active { background-color: var(--rf-graph-control-active, #ffffff28) }
    graph-button:focus-visible { outline: 2px solid var(--rf-focus-ring, var(--rf-accent, #4a8cff)); outline-offset: -2px }
    graph-button:disabled { opacity: 0.35; cursor: default; background-color: transparent }
    graph-button:checked { color: var(--rf-accent, #4a8cff) }
    graph-button:checked > .unlocked, graph-button:not(:checked) > .locked { display: none }
  </style>
  <graph-button class="graph-control" part="button" do="zoom-in" label="Zoom in" tooltip="Zoom in"><svg src="graph-zoom-in"/></graph-button>
  <graph-button class="graph-control" part="button" do="zoom-out" label="Zoom out" tooltip="Zoom out"><svg src="graph-zoom-out"/></graph-button>
  <graph-button class="graph-control" part="button" do="fit" label="Show all" tooltip="Show all"><svg src="graph-fit"/></graph-button>
  <graph-button class="graph-control" part="button" do="lock" label="Lock" tooltip="Lock: no edits"><svg class="unlocked" src="graph-unlock"/><svg class="locked" src="graph-lock"/></graph-button>
</component>"#;

/// What the graphs of one UI share with the hook that runs them.
#[derive(Default)]
pub(crate) struct Shared {
    /// A graph was laid out: its wires must follow (see `NodeGraph::settle`).
    pub dirty: AtomicBool,
    /// The `node-graph` nodes that are alive.
    pub graphs: Mutex<Vec<NodeId>>,
    /// The places (x, y) of nodes that a drag moves now: their `x` and `y`
    /// are written on the drop. A minimap draws them here meanwhile.
    pub live: Mutex<HashMap<NodeId, (f32, f32)>>,
    /// The size of the box of each graph, inside its border and padding:
    /// the minimap shows the same part as the graph.
    pub sizes: Mutex<HashMap<NodeId, renderfi::native::Size>>,
}

/// A property that the graph must hear about: a change marks the child as
/// changed, and the graph reads it again.
fn lprop(name: &str, kind: Kind, default: impl Into<Value>) -> PropDesc {
    PropDesc { flags: flags::LAYOUT, ..prop(name, kind, default) }
}

/// Put the node graph into a UI: its node types, the default look and the
/// hook that runs it. Call it before you load markup that uses the types.
/// A second call does nothing.
pub fn install(ui: &mut Ui) -> Result<(), Error> {
    if ui.has_hook::<edits::GraphHook>() {
        return Ok(());
    }
    let shared = Arc::new(Shared::default());
    let ctx = ui.context_mut();
    ctx.add_type(
        "graph-node",
        "box",
        "A node of a node-graph: any markup inside. x and y are its place in graph units.",
        &[("role", Value::from("group"))],
        vec![
            lprop("x", Kind::Float, 0.0),
            lprop("y", Kind::Float, 0.0),
            lprop("w", Kind::Float, 0.0),
            lprop("h", Kind::Float, 0.0),
            lprop("type", Kind::String, ""),
            lprop("selected", Kind::Bool, false),
            lprop("draggable", Kind::Bool, true),
            lprop("selectable", Kind::Bool, true),
            lprop("parent", Kind::String, ""),
        ],
    )?;
    ctx.add_type(
        "node-port",
        "box",
        "A port of a graph-node: where wires end. Layout places it like any box.",
        &[],
        vec![lprop("name", Kind::String, ""), lprop("side", Kind::String, "left"), lprop("kind", Kind::String, ""), lprop("accept", Kind::String, ""), lprop("dir", Kind::String, "")],
    )?;
    ctx.add_type(
        "graph-edge",
        "box",
        "A wire of a node-graph between two ports. Its children are its label.",
        &[],
        vec![lprop("from", Kind::String, ""), lprop("to", Kind::String, ""), lprop("kind", Kind::String, "bezier"), lprop("animated", Kind::Bool, false), lprop("selected", Kind::Bool, false)],
    )?;
    ctx.add_type("graph-panel", "box", "A box over a node-graph that does not pan or zoom. place: a corner or the middle of a side.", &[], vec![lprop("place", Kind::String, "top-left")])?;
    ctx.add_type(
        "graph-button",
        "box",
        "A button that runs a command of the node-graph it is in: zoom-in, zoom-out, zoom-reset, fit, lock, delete, select-all, copy, cut, paste, undo, redo.",
        // a Tab stop; a click, Enter and Space run the command (edits.rs);
        // with rf-widgets the tooltip shows
        &[
            ("role", Value::from("button")),
            ("focusable", Value::Bool(true)),
            ("cursor", Value::from("pointer")),
            ("on-click", Value::from(edits::BUTTON)),
            ("on-key", Value::from(edits::BUTTON)),
            ("on-hover", Value::from("widget:tip")),
        ],
        vec![prop("do", Kind::String, ""), prop("tooltip", Kind::String, ""), prop("tooltip-key", Kind::String, "")],
    )?;
    ctx.add_type("node-toolbar", "box", "A toolbar over a graph-node, shown while the node is hovered or selected.", &[("role", Value::from("toolbar"))], vec![])?;
    ctx.add_type("node-resizer", "box", "A grip in a graph-node: drag it to change the node's w and h.", &[], vec![])?;
    graph::register(ui, &shared)?;
    minimap::register(ui, &shared)?;
    for (name, body) in ICONS {
        let svg = format!(r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#);
        ui.add_svg(name, &svg).map_err(|_| Error::InvalidArgument("a node graph icon does not parse"))?;
    }
    ui.load_components(CONTROLS).map_err(|_| Error::InvalidArgument("the graph-controls component does not load"))?;
    // (a built-in sheet: its rules are not page rules for the part report)
    ui.set_types_only_stylesheet(STYLE_SHEET);
    if !ui.stylesheet_names().any(|n| n == STYLE_SHEET) {
        ui.set_stylesheet(STYLE_SHEET, STYLE).map_err(|_| Error::InvalidArgument("the node graph stylesheet does not parse"))?;
    }
    ui.add_hook(Box::new(edits::GraphHook::new(shared)));
    Ok(())
}

/// How [`set_view`] changes the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// Use `pan_x`, `pan_y` and `zoom` as given.
    #[default]
    Set,
    /// Show the whole graph, with `padding` pixels of room.
    Fit,
    /// Show the selected nodes (the whole graph when nothing is selected).
    FitSelection,
    /// Put the graph point (`pan_x`, `pan_y`) in the middle, at `zoom`
    /// (0: keep the zoom).
    Center,
}

/// What [`set_view`] does.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ViewInfo {
    pub mode: ViewMode,
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
    pub padding: f32,
}

/// Change the view of the `node-graph` node `graph`: set it, or fit it to
/// the graph. False: not a node graph. A fit or a center before the
/// graph's first layout waits for it (it needs the size and the nodes'
/// boxes) and happens at the next `update`.
pub fn set_view(ui: &mut Ui, graph: NodeId, info: &ViewInfo) -> bool {
    ui.with_native::<NodeGraph, _>(graph, |g, cx| g.set_view_info(cx, info)).is_some()
}

/// The view of a graph: its pan and zoom.
pub fn view(ui: &mut Ui, graph: NodeId) -> Option<Viewport> {
    ui.with_native::<NodeGraph, _>(graph, |g, _| g.view())
}

/// Which way [`convert_point`] goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PointSpace {
    /// A point of the graph (the units of `x` and `y` of a node) to the window.
    #[default]
    GraphToScreen,
    /// A window point (the pointer) to the graph.
    ScreenToGraph,
}

/// A point for [`convert_point`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PointInfo {
    pub space: PointSpace,
    pub x: f32,
    pub y: f32,
}

/// Convert a point between the graph and the window. Scrolling and CSS
/// transforms around the graph are taken into account. `None`: not a node
/// graph, or it has no layout yet.
pub fn convert_point(ui: &mut Ui, graph: NodeId, info: &PointInfo) -> Option<(f32, f32)> {
    let view = view(ui, graph)?;
    let content = ui.layout(graph)?.content;
    match info.space {
        PointSpace::GraphToScreen => {
            let (x, y) = view.to_view(info.x, info.y);
            Some(renderfi::map_point(&ui.node_to_screen(graph)?, content.x + x, content.y + y))
        }
        PointSpace::ScreenToGraph => {
            let (x, y) = ui.screen_point_to_node(graph, info.x, info.y)?;
            Some(view.to_plane(x - content.x, y - content.y))
        }
    }
}

/// Ask before a connection is made: `check` gets the two ports and says
/// if the wire is allowed. It runs while the user drags a wire (the port
/// under the pointer lights up only when it says yes) and on the drop.
/// It comes on top of the rule of the ports (`kind` and `accept`).
pub fn set_validator(ui: &mut Ui, graph: NodeId, check: impl Fn(&Connection) -> bool + Send + 'static) -> bool {
    ui.with_native::<NodeGraph, _>(graph, |g, _| g.set_validator(Box::new(check))).is_some()
}

/// Draw the wires of a graph with your own function. It gets the two ends
/// of an edge and adds path commands (starting with a `MoveTo`) to the
/// list. When it returns false the graph draws the edge as its `kind` says.
pub fn set_edge_path(ui: &mut Ui, graph: NodeId, path: impl Fn(&EdgePath, &mut Vec<renderfi::PathVerb>) -> bool + Send + 'static) -> bool {
    ui.with_native::<NodeGraph, _>(graph, |g, cx| g.set_edge_path(cx, Box::new(path))).is_some()
}

/// The ids of the selected nodes and the keys (`a.out->b.in`) of the
/// selected edges of a graph.
pub fn selection(ui: &mut Ui, graph: NodeId) -> Vec<String> {
    ui.with_native::<NodeGraph, _>(graph, |g, _| g.selection()).unwrap_or_default()
}

/// Undo the last edit of a graph that is not `controlled`. False: there
/// is nothing to undo.
pub fn undo(ui: &mut Ui, graph: NodeId) -> bool {
    ui.with_hook::<edits::GraphHook, _>(|h, ui| h.undo(ui, graph)).unwrap_or(false)
}

/// Do the last undone edit again.
pub fn redo(ui: &mut Ui, graph: NodeId) -> bool {
    ui.with_hook::<edits::GraphHook, _>(|h, ui| h.redo(ui, graph)).unwrap_or(false)
}

/// Markup of a graph for tests and benchmarks: `count` nodes in rows,
/// each with a title, two inputs, an output and a value, wired to nodes
/// before it. `attrs` goes on the `node-graph` element.
pub fn sample_markup(count: usize, attrs: &str) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(count * 420);
    let _ = writeln!(s, "<node-graph id=\"graph\" {attrs}>");
    let cols = ((count as f32).sqrt().ceil() as usize).max(1);
    for i in 0..count {
        let (x, y) = ((i % cols) * 260, (i / cols) * 150);
        let _ = writeln!(
            s,
            "<graph-node id=\"n{i}\" x=\"{x}\" y=\"{y}\"><text class=\"node-title\">Node {i}</text>\
<box class=\"node-row\"><node-port name=\"a\" side=\"left\"/><text class=\"grow\">A</text><text>{}</text><node-port name=\"out\" side=\"right\"/></box>\
<box class=\"node-row\"><node-port name=\"b\" side=\"left\"/><text>B</text></box></graph-node>",
            i % 97
        );
    }
    for i in 1..count {
        let _ = writeln!(s, "<graph-edge from=\"n{}.out\" to=\"n{i}.a\"/>", i - 1);
        if i >= cols && i % 3 == 0 {
            let _ = writeln!(s, "<graph-edge from=\"n{}.out\" to=\"n{i}.b\"/>", i - cols);
        }
    }
    s.push_str("</node-graph>");
    s
}

impl Shared {
    pub(crate) fn mark(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }
}
