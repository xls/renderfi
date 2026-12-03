//! The `node-graph` widget: it places its child nodes through a view that
//! pans and zooms, and draws the wires between their ports.
//!
//! What costs what:
//!
//! - **Pan and zoom** change no layout. The children in view are drawn in
//!   another place (`WidgetCx::move_child`); the wires are kept paths that
//!   are drawn through another transform.
//! - **A change in one node** (its text, its place) is read for that node
//!   only (`Children::changed`); the wires that end at it get new lines.
//! - **Nodes out of view** are not drawn. Below `detail-zoom` no node is
//!   drawn as UI: the graph paints one box per node.
//! - **Wires** of one look are one path: one draw command.

use crate::{Shared, ViewInfo, ViewMode};
use renderfi::links::{self, End};
use renderfi::native::*;
use renderfi::{Atom, Context, EditCommand, Error, Key, Kind, Modifiers, NodeId, Path, PathVerb, PointerButton, TypeId, Ui, Value};
use std::collections::HashMap;
use std::sync::Arc;

const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
/// Room between a panel and the edge of the graph.
const PANEL_GAP: f32 = 10.0;
/// How near the pointer must be to a wire to hit it, in pixels.
const WIRE_REACH: f32 = 6.0;
/// How near the pointer must be to a port to connect to it, in pixels.
const PORT_REACH: f32 = 14.0;
/// The corner radius of `kind="smooth"` edges.
const SMOOTH_RADIUS: f32 = 8.0;
/// One step of the zoom buttons and keys (as React Flow's `zoomIn`).
pub(crate) const ZOOM_STEP: f32 = 1.2;
/// How long a zoom of the buttons and keys glides, in seconds.
const ZOOM_TIME: f32 = 0.2;
/// How long "show all" glides, in seconds.
const FIT_TIME: f32 = 0.3;
/// The room around the nodes that "show all" leaves, in pixels.
const FIT_PADDING: f32 = 40.0;
/// The zoom per pixel of wheel: one notch (48 pixels) zooms by 13 %.
const WHEEL_ZOOM: f32 = 0.0025;
/// The most that one wheel event counts, in pixels: a wheel that sends
/// one big step (a fast spin, a free-spinning wheel) does not jump.
const WHEEL_MAX: f32 = 150.0;
/// A touchpad pinch that comes as Ctrl + wheel (browsers) sends small
/// steps: they count this many times (as in d3-zoom).
const PINCH_WHEEL: f32 = 10.0;
/// A Ctrl + wheel step smaller than this (pixels) is a pinch; a bigger
/// one is a notch of a mouse wheel.
const PINCH_STEP: f32 = 24.0;
/// The nodes become boxes below `detail-zoom`, and UI again above
/// `detail-zoom` times this: a zoom that goes up and down at the limit
/// (a pinch, a glide) does not make them flicker.
const DETAIL_BAND: f32 = 1.08;
/// Two presses on the background within this time (seconds) and this
/// distance (pixels) are a double click: it zooms in.
const DOUBLE_CLICK_TIME: f64 = 0.4;
const DOUBLE_CLICK_REACH: f32 = 6.0;

/// The two ports of a wire that the user wants to make: for
/// [`crate::set_validator`].
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    /// The id of the node the wire starts at, and the name of its port.
    pub from_node: Arc<str>,
    pub from_port: Arc<str>,
    pub from_kind: Arc<str>,
    pub to_node: Arc<str>,
    pub to_port: Arc<str>,
    pub to_kind: Arc<str>,
}

/// The two ends of an edge, for a path function ([`crate::set_edge_path`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgePath {
    /// The `graph-edge` node.
    pub edge: NodeId,
    /// Where the wire starts and which side of the port it leaves from.
    pub from: (f32, f32),
    pub from_side: Side,
    pub to: (f32, f32),
    pub to_side: Side,
    /// What the edge's `kind` asks for.
    pub shape: LinkShape,
}

type Validator = Box<dyn Fn(&Connection) -> bool + Send>;
type PathFn = Box<dyn Fn(&EdgePath, &mut Vec<PathVerb>) -> bool + Send>;

/// Property names and types, looked up once.
#[derive(Clone)]
pub(crate) struct Names {
    pub x: Atom,
    pub y: Atom,
    pub w: Atom,
    pub h: Atom,
    pub id: Atom,
    pub selected: Atom,
    pub draggable: Atom,
    pub selectable: Atom,
    pub parent: Atom,
    pub name: Atom,
    pub side: Atom,
    pub kind: Atom,
    pub accept: Atom,
    pub dir: Atom,
    pub from: Atom,
    pub to: Atom,
    pub animated: Atom,
    pub place: Atom,
    pub do_: Atom,
    pub focusable: Atom,
    /// The handler properties that make a node take the pointer.
    pub handlers: [Atom; 5],
    pub t_input: Option<TypeId>,
    pub zoom: Atom,
    pub pan_x: Atom,
    pub pan_y: Atom,
    pub t_node: Option<TypeId>,
    pub t_port: Option<TypeId>,
    pub t_edge: Option<TypeId>,
    pub t_panel: Option<TypeId>,
    pub t_button: Option<TypeId>,
    pub t_resizer: Option<TypeId>,
    pub t_minimap: Option<TypeId>,
    pub t_graph: Option<TypeId>,
}

impl Names {
    pub fn new(ctx: &Context) -> Names {
        let a = |s: &str| ctx.intern(s);
        let t = |s: &str| ctx.registry().find(ctx.intern(s));
        Names {
            x: a("x"),
            y: a("y"),
            w: a("w"),
            h: a("h"),
            id: a("id"),
            selected: a("selected"),
            draggable: a("draggable"),
            selectable: a("selectable"),
            parent: a("parent"),
            name: a("name"),
            side: a("side"),
            kind: a("kind"),
            accept: a("accept"),
            dir: a("dir"),
            from: a("from"),
            to: a("to"),
            animated: a("animated"),
            place: a("place"),
            do_: a("do"),
            focusable: a("focusable"),
            handlers: [a("on-click"), a("on-press"), a("on-drag"), a("on-drag-start"), a("on-change")],
            t_input: t("input"),
            zoom: a("zoom"),
            pan_x: a("pan-x"),
            pan_y: a("pan-y"),
            t_node: t("graph-node"),
            t_port: t("node-port"),
            t_edge: t("graph-edge"),
            t_panel: t("graph-panel"),
            t_button: t("graph-button"),
            t_resizer: t("node-resizer"),
            t_minimap: t("graph-minimap"),
            t_graph: t("node-graph"),
        }
    }

    /// Does the node take the pointer for itself (a button, a slider, a
    /// text field)? A press on it is not a press on the graph node around it.
    pub fn takes_pointer(&self, ctx: &Context, node: NodeId) -> bool {
        flag(ctx, node, self.focusable) || self.is(ctx, node, self.t_input) || self.handlers.iter().any(|&h| matches!(ctx.get(node, h), Ok(Value::String(s)) if !s.is_empty()))
    }

    pub fn is(&self, ctx: &Context, node: NodeId, ty: Option<TypeId>) -> bool {
        match (ctx.node(node), ty) {
            (Some(n), Some(ty)) => ctx.registry().is_a(n.ty, ty),
            _ => false,
        }
    }
}

pub(crate) fn num(ctx: &Context, node: NodeId, prop: Atom) -> f32 {
    match ctx.get(node, prop) {
        Ok(Value::Float(v)) => v as f32,
        Ok(Value::Int(v)) => v as f32,
        _ => 0.0,
    }
}

pub(crate) fn flag(ctx: &Context, node: NodeId, prop: Atom) -> bool {
    matches!(ctx.get(node, prop), Ok(Value::Bool(true)))
}

pub(crate) fn word(ctx: &Context, node: NodeId, prop: Atom) -> Arc<str> {
    match ctx.get(node, prop) {
        Ok(Value::String(s)) => s,
        Ok(Value::Atom(a)) => ctx.atom_name(a).unwrap_or_else(|| Arc::from("")),
        _ => Arc::from(""),
    }
}

/// A port of a node, as the graph knows it.
#[derive(Clone, Debug)]
struct Port {
    node: NodeId,
    name: Arc<str>,
    side: Side,
    kind: Arc<str>,
    accept: Arc<str>,
    /// Wires start here (else they end here).
    output: bool,
    /// Its box, from the top left corner of its node.
    off: Rect,
}

struct GNode {
    /// Its place among the children of the graph.
    index: usize,
    node: NodeId,
    id: Arc<str>,
    /// Where it is, in graph units.
    rect: Rect,
    selected: bool,
    draggable: bool,
    selectable: bool,
    parent: Arc<str>,
    ports: Vec<Port>,
    /// Drawn as UI now (in view, and the zoom shows details).
    shown: bool,
    /// Its ports must be read again.
    stale: bool,
    /// It moved: the wires at it need new lines.
    moved: bool,
}

/// The look of a wire, from the CSS of its `graph-edge`.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    color: u32,
    width: f32,
    dash: Arc<[f32]>,
    start: Marker,
    end: Marker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Marker {
    None,
    Arrow,
    Dot,
}

struct GEdge {
    index: usize,
    node: NodeId,
    from_name: Arc<str>,
    to_name: Arc<str>,
    /// (node, port) in `nodes`, when the names lead somewhere.
    from: Option<(usize, usize)>,
    to: Option<(usize, usize)>,
    resolved: bool,
    shape: LinkShape,
    animated: bool,
    selected: bool,
    /// The size of its label, when it has children.
    label: Option<Size>,
    /// The line, in graph units. Empty: an end is missing.
    verbs: Vec<PathVerb>,
    bounds: Rect,
    mid: Option<(f32, f32)>,
    look: Look,
    stamp: VarsStamp,
    /// The line changes from frame to frame (an end is dragged).
    live: bool,
    /// Its line must be made again.
    reshape: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Node(usize),
    Edge(usize),
    Panel,
    Other,
}

/// All wires of one look: one path.
struct Batch {
    look: Look,
    path: Arc<Path>,
    /// Arrow heads and dots, filled.
    heads: Option<Arc<Path>>,
    /// An edge of the batch whose CSS animation moves the dashes.
    animated: Option<NodeId>,
    offset: f32,
}

enum Drag {
    None,
    Pan { last: (f32, f32), moved: bool, clear: bool },
    Nodes { start: (f32, f32), items: Vec<(usize, (f32, f32))>, moved: bool },
    Select { from: (f32, f32), to: (f32, f32), add: bool },
    Connect { from: (usize, usize), at: (f32, f32), rewire: Option<usize>, over: Option<(usize, usize)> },
    Resize { node: usize, start: (f32, f32), orig: (f32, f32) },
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Background,
    Node(usize),
    Port(usize, usize),
    Resizer(usize),
    EdgeLabel(usize),
    Button,
    Inside,
}

#[derive(Clone, Copy, PartialEq)]
enum Grid {
    None,
    Dots,
    Lines,
    Cross,
}

/// A view change that runs over a few frames (the zoom buttons, the keys,
/// a double click, fit): the view moves from `from` to `to` in `time`
/// seconds from `start`.
#[derive(Clone, Copy, Debug)]
struct Glide {
    from: Viewport,
    to: Viewport,
    start: f64,
    time: f32,
}

/// Slow at the start and at the end (CSS `ease-in-out`, as d3-zoom).
fn ease(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0 }
}

/// The view between `a` (at 0) and `b` (at 1). The zoom changes by the
/// same factor in each part of the way, about the point of the box that
/// both views show at the same place: a zoom about the middle keeps the
/// middle, a double click keeps the point under the pointer.
fn between(a: Viewport, b: Viewport, t: f32) -> Viewport {
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    let ratio = b.zoom / a.zoom;
    if (ratio.ln()).abs() < 1e-4 {
        return Viewport { pan: (lerp(a.pan.0, b.pan.0), lerp(a.pan.1, b.pan.1)), zoom: lerp(a.zoom, b.zoom) };
    }
    let zoom = a.zoom * ratio.powf(t);
    // the plane point p with a.pan + a.zoom p = b.pan + b.zoom p
    let p = ((a.pan.0 - b.pan.0) / (b.zoom - a.zoom), (a.pan.1 - b.pan.1) / (b.zoom - a.zoom));
    let fixed = a.to_view(p.0, p.1);
    Viewport { pan: (fixed.0 - p.0 * zoom, fixed.1 - p.1 * zoom), zoom }
}

/// A button of the controls whose state follows the graph: the zoom
/// buttons are disabled at the limits, the lock is checked while the
/// graph is `readonly`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    ZoomIn,
    ZoomOut,
    Lock,
}

/// The `node-graph` widget.
pub struct NodeGraph {
    me: NodeId,
    names: Names,
    shared: Arc<Shared>,
    view: Viewport,
    min_zoom: f32,
    max_zoom: f32,
    detail_zoom: f32,
    snap: f32,
    grid: Grid,
    grid_size: f32,
    controlled: bool,
    readonly: bool,
    size: Size,
    structure: u64,
    items: Vec<Item>,
    index_of: HashMap<NodeId, usize>,
    nodes: Vec<GNode>,
    edges: Vec<GEdge>,
    by_id: HashMap<Arc<str>, usize>,
    ids_stale: bool,
    needs_settle: bool,
    batches: Vec<Batch>,
    live: Vec<Batch>,
    batches_stale: bool,
    looks_stale: bool,
    any_animated: bool,
    lod: bool,
    /// The child drawn over the other nodes (the one last pressed).
    front: Option<usize>,
    /// The minimaps among the children: they show the view.
    minimaps: Vec<NodeId>,
    drag: Drag,
    validator: Option<Validator>,
    path_fn: Option<PathFn>,
    stamp: VarsStamp,
    /// The view change that runs now.
    glide: Option<Glide>,
    /// A fit or a center asked for before the first layout: it needs the
    /// size and the nodes' boxes, so it waits for them (`settle`).
    pending_view: Option<ViewInfo>,
    /// The wheel pans; Ctrl + wheel and a pinch zoom (React Flow's `panOnScroll`).
    pan_on_scroll: bool,
    zoom_on_double_click: bool,
    /// The last press on the background: when and where, for a double click.
    last_press: Option<(f64, f32, f32)>,
    /// The scale of the pinch that runs, since its start.
    pinch: f32,
    /// The buttons in the panels whose state follows the graph, and the
    /// state they were given (None: not yet).
    controls: Vec<(NodeId, Control, Option<bool>)>,
}

fn intersects(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn shape_of(word: &str) -> LinkShape {
    match word {
        "step" => LinkShape::Step,
        "smooth" => LinkShape::Smooth(SMOOTH_RADIUS),
        "straight" => LinkShape::Straight,
        _ => LinkShape::Bezier,
    }
}

fn marker_of(word: Option<&str>) -> Marker {
    match word.map(str::trim) {
        Some("arrow") => Marker::Arrow,
        Some("dot") => Marker::Dot,
        _ => Marker::None,
    }
}

/// The key of an edge in actions: `a.out->b.in`.
pub(crate) fn edge_key(from: &str, to: &str) -> String {
    format!("{from}->{to}")
}

impl NodeGraph {
    fn new(cx: &mut WidgetCx, shared: Arc<Shared>) -> NodeGraph {
        shared.graphs.lock().unwrap().push(cx.node());
        let mut g = NodeGraph {
            me: cx.node(),
            names: Names::new(cx.context()),
            shared,
            view: Viewport::default(),
            min_zoom: 0.05,
            max_zoom: 4.0,
            detail_zoom: 0.35,
            snap: 0.0,
            grid: Grid::Dots,
            grid_size: 20.0,
            controlled: false,
            readonly: false,
            size: Size::default(),
            structure: u64::MAX,
            pending_view: None,
            items: Vec::new(),
            index_of: HashMap::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
            by_id: HashMap::new(),
            ids_stale: true,
            needs_settle: true,
            batches: Vec::new(),
            live: Vec::new(),
            batches_stale: true,
            looks_stale: true,
            any_animated: false,
            lod: false,
            front: None,
            minimaps: Vec::new(),
            drag: Drag::None,
            validator: None,
            path_fn: None,
            stamp: VarsStamp::default(),
            glide: None,
            pan_on_scroll: false,
            zoom_on_double_click: true,
            last_press: None,
            pinch: 1.0,
            controls: Vec::new(),
        };
        g.read_props(cx);
        g
    }

    fn read_props(&mut self, cx: &WidgetCx) {
        self.min_zoom = cx.prop_f32("min-zoom").max(0.01);
        self.max_zoom = cx.prop_f32("max-zoom").max(self.min_zoom);
        self.view = Viewport::new(cx.prop_f32("pan-x"), cx.prop_f32("pan-y"), cx.prop_f32("zoom").clamp(self.min_zoom, self.max_zoom));
        self.detail_zoom = cx.prop_f32("detail-zoom");
        self.snap = cx.prop_f32("snap").max(0.0);
        self.grid_size = cx.prop_f32("grid-size").max(2.0);
        self.grid = match &*cx.prop_string("grid") {
            "none" => Grid::None,
            "lines" => Grid::Lines,
            "cross" => Grid::Cross,
            _ => Grid::Dots,
        };
        self.controlled = cx.prop_bool("controlled");
        self.readonly = cx.prop_bool("readonly");
        self.pan_on_scroll = cx.prop_bool("pan-on-scroll");
        self.zoom_on_double_click = cx.prop_bool("zoom-on-double-click");
    }

    /// The pan and zoom.
    pub fn view(&self) -> Viewport {
        self.view
    }

    pub(crate) fn set_validator(&mut self, check: Validator) {
        self.validator = Some(check);
    }

    pub(crate) fn set_edge_path(&mut self, cx: &mut WidgetCx, path: PathFn) {
        self.path_fn = Some(path);
        self.edges.iter_mut().for_each(|e| e.reshape = true);
        self.needs_settle = true;
        self.settle(cx);
    }

    /// Ids of the selected nodes, then keys of the selected edges.
    pub fn selection(&self) -> Vec<String> {
        let nodes = self.nodes.iter().filter(|n| n.selected).map(|n| n.id.to_string());
        nodes.chain(self.edges.iter().filter(|e| e.selected).map(|e| edge_key(&e.from_name, &e.to_name))).collect()
    }

    /// The box around all nodes (or the selected ones), in graph units.
    fn bounds(&self, selected: bool) -> Option<Rect> {
        let mut it = self.nodes.iter().filter(|n| !selected || n.selected).map(|n| n.rect);
        let first = it.next()?;
        let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x + first.width, first.y + first.height);
        for r in it {
            (x0, y0, x1, y1) = (x0.min(r.x), y0.min(r.y), x1.max(r.x + r.width), y1.max(r.y + r.height));
        }
        Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub(crate) fn set_view_info(&mut self, cx: &mut WidgetCx, info: &ViewInfo) {
        self.glide = None;
        // (a fit before the first layout once did nothing: no size, no boxes)
        if info.mode != ViewMode::Set && !self.laid_out() {
            self.pending_view = Some(*info);
            cx.request_layout();
            return;
        }
        self.pending_view = None;
        let view = self.view_for(cx, info);
        self.change_view(cx, view);
    }

    /// The graph has a size and has read its nodes' boxes.
    fn laid_out(&self) -> bool {
        self.structure != u64::MAX && self.size.width > 0.0 && self.size.height > 0.0
    }

    /// The view that `info` asks for.
    fn view_for(&self, cx: &WidgetCx, info: &ViewInfo) -> Viewport {
        let size = cx.size();
        match info.mode {
            ViewMode::Set => Viewport::new(info.pan_x, info.pan_y, info.zoom.clamp(self.min_zoom, self.max_zoom)),
            ViewMode::Fit | ViewMode::FitSelection => {
                let selected = info.mode == ViewMode::FitSelection && self.nodes.iter().any(|n| n.selected);
                match self.bounds(selected) {
                    Some(b) => Viewport::fit(b, size.width, size.height, info.padding, self.min_zoom, self.max_zoom.min(1.0)),
                    None => self.view,
                }
            }
            ViewMode::Center => {
                let zoom = if info.zoom > 0.0 { info.zoom.clamp(self.min_zoom, self.max_zoom) } else { self.view.zoom };
                Viewport { pan: (size.width / 2.0 - info.pan_x * zoom, size.height / 2.0 - info.pan_y * zoom), zoom }
            }
        }
    }

    /// The view at the end of the glide that runs, else the view now: a
    /// second click on a zoom button goes on from where the first goes.
    fn goal(&self) -> Viewport {
        self.glide.map_or(self.view, |g| g.to)
    }

    /// Move the view to `to` in `time` seconds (at once when the user
    /// asked for less motion).
    fn glide_to(&mut self, cx: &mut WidgetCx, to: Viewport, time: f32) {
        if cx.reduced_motion() || time <= 0.0 || to == self.view {
            self.glide = None;
            self.change_view(cx, to);
            return;
        }
        self.glide = Some(Glide { from: self.view, to, start: cx.time(), time });
        cx.request_frame();
    }

    /// A frame of the glide that runs.
    fn glide_frame(&mut self, cx: &mut WidgetCx, now: f64) -> bool {
        let Some(g) = self.glide else { return false };
        let t = (((now - g.start) as f32) / g.time).clamp(0.0, 1.0);
        if t >= 1.0 {
            self.glide = None;
            self.change_view(cx, g.to);
        } else {
            self.change_view(cx, between(g.from, g.to, ease(t)));
            cx.request_frame();
        }
        true
    }

    /// Below `detail-zoom` the nodes are boxes (with a band, see
    /// [`DETAIL_BAND`]).
    fn update_lod(&mut self) {
        let z = self.view.zoom;
        self.lod = if self.lod { z < self.detail_zoom * DETAIL_BAND } else { z < self.detail_zoom };
    }

    /// Give the buttons of the controls the state of the graph: no zoom in
    /// at the largest zoom, no zoom out at the smallest, the lock checked
    /// while the graph is `readonly`.
    fn sync_controls(&mut self, cx: &mut WidgetCx) {
        let z = self.view.zoom;
        for (node, control, state) in &mut self.controls {
            let (name, on) = match control {
                Control::ZoomIn => ("disabled", z >= self.max_zoom * 0.9999),
                Control::ZoomOut => ("disabled", z <= self.min_zoom * 1.0001),
                Control::Lock => ("checked", self.readonly),
            };
            if *state != Some(on) {
                *state = Some(on);
                cx.set_on(*node, name, on);
            }
        }
    }

    /// Find the buttons of the controls among the panels.
    fn find_controls(&mut self, ctx: &Context) {
        let n = &self.names;
        let mut found = Vec::new();
        let mut stack: Vec<NodeId> = self.index_of.iter().filter(|(_, i)| self.items[**i] == Item::Panel).map(|(node, _)| *node).collect();
        while let Some(c) = stack.pop() {
            if n.is(ctx, c, n.t_button) {
                let control = match &*word(ctx, c, n.do_) {
                    "zoom-in" => Some(Control::ZoomIn),
                    "zoom-out" => Some(Control::ZoomOut),
                    "lock" => Some(Control::Lock),
                    _ => None,
                };
                if let Some(control) = control {
                    // (keep what the button was given: it is still so)
                    let state = self.controls.iter().find(|x| x.0 == c && x.1 == control).and_then(|x| x.2);
                    found.push((c, control, state));
                }
                continue;
            }
            if let Some(node) = ctx.node(c) {
                stack.extend(node.children.iter().copied());
            }
        }
        self.controls = found;
    }

    /// Zoom by `factor` about the point (x, y) of the graph's box: the
    /// wheel and a pinch. It stops a glide.
    pub(crate) fn zoom_at(&mut self, cx: &mut WidgetCx, x: f32, y: f32, factor: f32) {
        self.glide = None;
        if factor.is_finite() && factor > 0.0 {
            self.change_view(cx, self.view.zoom_about(x, y, factor, self.min_zoom, self.max_zoom));
        }
    }

    /// A pinch of a touchpad or a touch screen (the graph's `on-pinch`):
    /// `scale` is the scale since the start.
    pub(crate) fn pinch(&mut self, cx: &mut WidgetCx, x: f32, y: f32, event: &str, scale: f32) {
        match event {
            "pinch-start" => {
                self.glide = None;
                self.pinch = 1.0;
            }
            "pinch" if scale.is_finite() && scale > 0.0 => {
                let factor = scale / self.pinch.max(1e-4);
                self.pinch = scale;
                self.zoom_at(cx, x, y, factor);
            }
            _ => {}
        }
    }

    /// The part of the graph in view, in graph units.
    fn visible(&self) -> Rect {
        self.view.visible(self.size.width, self.size.height)
    }

    /// The matrix that draws an edge's label (placed at 0,0) at the
    /// middle of its wire.
    fn label_matrix(&self, mid: (f32, f32), size: Size) -> [f32; 16] {
        let z = self.view.zoom;
        let corner = (mid.0 - size.width / 2.0, mid.1 - size.height / 2.0);
        Viewport { pan: (self.view.pan.0 + z * corner.0, self.view.pan.1 + z * corner.1), zoom: z }.child_matrix(Rect::new(0.0, 0.0, size.width, size.height))
    }

    /// A new view: draw the children there. No layout.
    fn change_view(&mut self, cx: &mut WidgetCx, view: Viewport) {
        if view == self.view {
            return;
        }
        self.view = view;
        self.show_view(cx);
        self.sync_controls(cx);
        cx.set("zoom", view.zoom as f64);
        cx.set("pan-x", view.pan.0 as f64);
        cx.set("pan-y", view.pan.1 as f64);
        cx.emit("graph.view", format!("{} {} {}", view.pan.0, view.pan.1, view.zoom));
    }

    fn show_view(&mut self, cx: &mut WidgetCx) {
        self.update_lod();
        let visible = self.visible();
        for n in &mut self.nodes {
            let shown = !self.lod && intersects(n.rect, visible);
            if shown || n.shown {
                cx.move_child(n.index, self.view.child_matrix(n.rect), if shown { 1.0 } else { 0.0 });
            }
            n.shown = shown;
        }
        for k in 0..self.edges.len() {
            self.show_label(cx, k);
        }
        cx.request_repaint();
        self.tell_panels(cx);
    }

    fn show_label(&self, cx: &mut WidgetCx, k: usize) {
        let e = &self.edges[k];
        if let (Some(size), Some(mid)) = (e.label, e.mid) {
            cx.move_child(e.index, self.label_matrix(mid, size), if self.lod { 0.0 } else { 1.0 });
        }
    }

    /// The minimaps over the graph show the view: they paint again.
    fn tell_panels(&self, cx: &mut WidgetCx) {
        self.minimaps.iter().for_each(|&m| cx.request_repaint_of(m));
    }

    // ---- the model -------------------------------------------------------

    fn read_node(&self, ctx: &Context, children: &Children, i: usize, old: Option<GNode>) -> GNode {
        let node = children.node(i);
        let n = &self.names;
        let (w, h) = (num(ctx, node, n.w), num(ctx, node, n.h));
        let wanted = children.measure(i, Size::new(if w > 0.0 { w } else { f32::INFINITY }, if h > 0.0 { h } else { f32::INFINITY }));
        let rect = Rect::new(num(ctx, node, n.x), num(ctx, node, n.y), if w > 0.0 { w } else { wanted.width }, if h > 0.0 { h } else { wanted.height });
        let (ports, shown, was) = match old {
            Some(o) => (o.ports, o.shown, Some(o.rect)),
            None => (Vec::new(), false, None),
        };
        GNode {
            index: i,
            node,
            id: word(ctx, node, n.id),
            rect,
            selected: flag(ctx, node, n.selected),
            draggable: flag(ctx, node, n.draggable),
            selectable: flag(ctx, node, n.selectable),
            parent: word(ctx, node, n.parent),
            ports,
            shown,
            stale: true,
            moved: was != Some(rect),
        }
    }

    fn read_edge(&self, ctx: &Context, children: &Children, i: usize, old: Option<GEdge>) -> GEdge {
        let node = children.node(i);
        let n = &self.names;
        let label = ctx.node(node).is_some_and(|x| !x.children.is_empty()).then(|| children.measure(i, Size::new(f32::INFINITY, f32::INFINITY)));
        let (from_name, to_name) = (word(ctx, node, n.from), word(ctx, node, n.to));
        let shape = shape_of(&word(ctx, node, n.kind));
        let mut e = old.unwrap_or_else(|| GEdge {
            index: i,
            node,
            from_name: Arc::from(""),
            to_name: Arc::from(""),
            from: None,
            to: None,
            resolved: false,
            shape,
            animated: false,
            selected: false,
            label: None,
            verbs: Vec::new(),
            bounds: Rect::new(0.0, 0.0, 0.0, 0.0),
            mid: None,
            look: Look { color: 0xFF7C_8696, width: 2.0, dash: Arc::from([]), start: Marker::None, end: Marker::None },
            stamp: VarsStamp::default(),
            live: false,
            reshape: true,
        });
        if e.from_name != from_name || e.to_name != to_name {
            e.resolved = false;
        }
        if e.shape != shape {
            e.reshape = true;
        }
        (e.index, e.node, e.from_name, e.to_name, e.shape, e.label) = (i, node, from_name, to_name, shape, label);
        e.animated = flag(ctx, node, n.animated);
        e.selected = flag(ctx, node, n.selected);
        e
    }

    fn kind_of(&self, ctx: &Context, node: NodeId) -> Item {
        let n = &self.names;
        if n.is(ctx, node, n.t_node) {
            Item::Node(0)
        } else if n.is(ctx, node, n.t_edge) {
            Item::Edge(0)
        } else if n.is(ctx, node, n.t_panel) {
            Item::Panel
        } else {
            Item::Other
        }
    }

    /// Read every child again (the tree changed).
    fn rebuild(&mut self, ctx: &Context, children: &Children) {
        // (a drag ends here: what it moved is not live any more)
        if matches!(self.drag, Drag::Nodes { .. }) {
            let mut live = self.shared.live.lock().unwrap();
            for n in &self.nodes {
                live.remove(&n.node);
            }
        }
        let mut old_nodes: HashMap<NodeId, GNode> = std::mem::take(&mut self.nodes).into_iter().map(|n| (n.node, n)).collect();
        let mut old_edges: HashMap<NodeId, GEdge> = std::mem::take(&mut self.edges).into_iter().map(|e| (e.node, e)).collect();
        let front = self.front.and_then(|i| self.items.get(i).map(|_| i)).and_then(|i| self.index_of.iter().find(|(_, v)| **v == i).map(|(k, _)| *k));
        self.items.clear();
        self.index_of.clear();
        self.minimaps.clear();
        for i in 0..children.len() {
            let node = children.node(i);
            self.index_of.insert(node, i);
            if self.names.is(ctx, node, self.names.t_minimap) {
                self.minimaps.push(node);
            }
            let item = match self.kind_of(ctx, node) {
                Item::Node(_) => {
                    let n = self.read_node(ctx, children, i, old_nodes.remove(&node));
                    self.nodes.push(n);
                    Item::Node(self.nodes.len() - 1)
                }
                Item::Edge(_) => {
                    let mut e = self.read_edge(ctx, children, i, old_edges.remove(&node));
                    e.resolved = false;
                    self.edges.push(e);
                    Item::Edge(self.edges.len() - 1)
                }
                other => other,
            };
            self.items.push(item);
        }
        self.front = front.and_then(|n| self.index_of.get(&n).copied());
        self.ids_stale = true;
        self.drag = Drag::None;
    }

    /// Read one child again (it changed).
    fn reread(&mut self, ctx: &Context, children: &Children, i: usize) {
        match self.items[i] {
            Item::Node(k) => {
                let old = std::mem::replace(&mut self.nodes[k], GNode { index: i, node: NodeId::NULL, id: Arc::from(""), rect: Rect::new(0.0, 0.0, 0.0, 0.0), selected: false, draggable: false, selectable: false, parent: Arc::from(""), ports: Vec::new(), shown: false, stale: true, moved: true });
                let id = old.id.clone();
                let n = self.read_node(ctx, children, i, Some(old));
                self.ids_stale |= n.id != id;
                self.nodes[k] = n;
            }
            Item::Edge(k) => {
                let old = self.edges.swap_remove(k);
                let e = self.read_edge(ctx, children, i, Some(old));
                self.edges.push(e);
                let last = self.edges.len() - 1;
                self.edges.swap(k, last);
                self.looks_stale = true;
            }
            _ => {}
        }
    }

    /// The ports of a node: the `node-port` nodes below it, with their
    /// boxes from the corner of the node.
    fn read_ports(&self, cx: &WidgetCx, k: usize) -> Vec<Port> {
        let ctx = cx.context();
        let n = &self.names;
        let node = self.nodes[k].node;
        let base = cx.rect_of(node);
        let mut ports = Vec::new();
        let mut stack: Vec<NodeId> = ctx.node(node).map_or(Vec::new(), |x| x.children.iter().rev().copied().collect());
        while let Some(c) = stack.pop() {
            if n.is(ctx, c, n.t_port) {
                let side = Side::parse(&word(ctx, c, n.side)).unwrap_or(Side::Left);
                let output = match &*word(ctx, c, n.dir) {
                    "out" => true,
                    "in" => false,
                    _ => matches!(side, Side::Right | Side::Bottom),
                };
                let off = match (base, cx.rect_of(c)) {
                    (Some(b), Some(r)) => Rect::new(r.x - b.x, r.y - b.y, r.width, r.height),
                    // not laid out: the middle of its side of the node
                    _ => {
                        let r = self.nodes[k].rect;
                        let (x, y) = side.anchor(Rect::new(0.0, 0.0, r.width, r.height));
                        Rect::new(x, y, 0.0, 0.0)
                    }
                };
                ports.push(Port { node: c, name: word(ctx, c, n.name), side, kind: word(ctx, c, n.kind), accept: word(ctx, c, n.accept), output, off });
            } else if let Some(x) = ctx.node(c) {
                stack.extend(x.children.iter().rev().copied());
            }
        }
        ports
    }

    fn end_of(&self, (k, p): (usize, usize)) -> End {
        let n = &self.nodes[k];
        let port = &n.ports[p];
        let (x, y) = port.side.anchor(port.off);
        ((n.rect.x + x, n.rect.y + y), port.side)
    }

    fn find_port(&self, name: &str) -> Option<(usize, usize)> {
        let (node, port) = name.rsplit_once('.').unwrap_or((name, ""));
        let k = *self.by_id.get(node)?;
        let p = self.nodes[k].ports.iter().position(|x| &*x.name == port).or_else(|| (port.is_empty() && !self.nodes[k].ports.is_empty()).then_some(0))?;
        Some((k, p))
    }

    /// Make the line of edge `k` from its two ports.
    fn shape_edge(&mut self, k: usize) {
        let mut verbs = std::mem::take(&mut self.edges[k].verbs);
        verbs.clear();
        let e = &self.edges[k];
        if let (Some(from), Some(to)) = (e.from, e.to) {
            let (a, b) = (self.end_of(from), self.end_of(to));
            let custom = self.path_fn.as_ref().is_some_and(|f| f(&EdgePath { edge: e.node, from: a.0, from_side: a.1, to: b.0, to_side: b.1, shape: e.shape }, &mut verbs));
            if !custom {
                verbs.clear();
                links::link(&mut verbs, a, b, e.shape);
            }
        }
        let e = &mut self.edges[k];
        e.bounds = links::bounds(&verbs).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        e.mid = (!verbs.is_empty()).then(|| links::point_at(&verbs, 0.5));
        e.verbs = verbs;
        e.reshape = false;
    }

    /// After a layout: read where the ports are now, make the lines of the
    /// wires that changed and put the labels on them. Called by the hook
    /// right after `Ui::update`, when the boxes are final.
    pub(crate) fn settle(&mut self, cx: &mut WidgetCx) {
        if self.pending_view.is_some() && self.laid_out() {
            let info = self.pending_view.take().unwrap_or_default();
            let view = self.view_for(cx, &info);
            self.change_view(cx, view);
        }
        if !self.needs_settle {
            return;
        }
        self.needs_settle = false;
        let mut ports_changed = false;
        for k in 0..self.nodes.len() {
            if !self.nodes[k].stale {
                continue;
            }
            let ports = self.read_ports(cx, k);
            let n = &mut self.nodes[k];
            let same = ports.len() == n.ports.len() && ports.iter().zip(&n.ports).all(|(a, b)| a.name == b.name && a.node == b.node);
            let same_places = same && ports.iter().zip(&n.ports).all(|(a, b)| a.off == b.off && a.side == b.side);
            ports_changed |= !same;
            n.moved |= !same_places;
            n.ports = ports;
            n.stale = false;
        }
        if self.ids_stale {
            self.by_id = self.nodes.iter().enumerate().map(|(k, n)| (n.id.clone(), k)).collect();
            self.ids_stale = false;
            ports_changed = true;
        }
        for k in 0..self.edges.len() {
            if ports_changed || !self.edges[k].resolved {
                let (from, to) = (self.find_port(&self.edges[k].from_name), self.find_port(&self.edges[k].to_name));
                let e = &mut self.edges[k];
                e.reshape |= e.from != from || e.to != to || !e.resolved;
                (e.from, e.to, e.resolved) = (from, to, true);
            }
            let e = &self.edges[k];
            let moved = |end: Option<(usize, usize)>| end.is_some_and(|(n, _)| self.nodes[n].moved);
            if e.reshape || moved(e.from) || moved(e.to) {
                self.shape_edge(k);
            }
            self.show_label(cx, k);
        }
        self.nodes.iter_mut().for_each(|n| n.moved = false);
        self.any_animated = self.edges.iter().any(|e| e.animated);
        self.batches_stale = true;
        self.looks_stale = true;
        cx.request_repaint();
        self.tell_panels(cx);
    }

    // ---- looks and batches -------------------------------------------------

    fn read_look(cx: &WidgetCx, node: NodeId) -> Look {
        let num = |name: &str| cx.var_of(node, name).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok());
        let dash: Vec<f32> = cx.var_of(node, "--rf-edge-dash").map_or(Vec::new(), |v| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|p| p.trim_end_matches("px").parse::<f32>().ok()).filter(|d| *d > 0.0).collect());
        Look {
            color: cx.style_of(node).map_or(0xFF7C_8696, |s| s.text.color),
            width: num("--rf-edge-width").unwrap_or(2.0).max(0.25),
            dash: Arc::from(dash),
            start: marker_of(cx.var_of(node, "--rf-edge-marker-start")),
            end: marker_of(cx.var_of(node, "--rf-edge-marker-end")),
        }
    }

    fn offset_of(cx: &WidgetCx, node: NodeId) -> f32 {
        cx.var_of(node, "--rf-edge-dash-offset").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0)
    }

    /// Read the CSS of the edges whose variables or color changed.
    fn refresh_looks(&mut self, cx: &WidgetCx) {
        for e in &mut self.edges {
            let color = cx.style_of(e.node).map_or(e.look.color, |s| s.text.color);
            if cx.vars_changed_of(e.node, &mut e.stamp) || color != e.look.color {
                let look = Self::read_look(cx, e.node);
                if look != e.look {
                    e.look = look;
                    self.batches_stale = true;
                }
            }
        }
        self.looks_stale = false;
    }

    /// An arrow head or a dot at the end of a line.
    fn head(out: &mut Vec<PathVerb>, marker: Marker, at: (f32, f32), dir: (f32, f32), width: f32) {
        let s = 4.0 + width * 2.0;
        match marker {
            Marker::None => {}
            Marker::Arrow => {
                let (bx, by) = (at.0 - dir.0 * s * 1.4, at.1 - dir.1 * s * 1.4);
                let (nx, ny) = (-dir.1 * s * 0.6, dir.0 * s * 0.6);
                out.extend([PathVerb::MoveTo(at.0, at.1), PathVerb::LineTo(bx + nx, by + ny), PathVerb::LineTo(bx - nx, by - ny), PathVerb::Close]);
            }
            Marker::Dot => {
                let r = s * 0.5;
                let k = r * 0.5523;
                let (x, y) = at;
                out.extend([
                    PathVerb::MoveTo(x + r, y),
                    PathVerb::CubicTo(x + r, y + k, x + k, y + r, x, y + r),
                    PathVerb::CubicTo(x - k, y + r, x - r, y + k, x - r, y),
                    PathVerb::CubicTo(x - r, y - k, x - k, y - r, x, y - r),
                    PathVerb::CubicTo(x + k, y - r, x + r, y - k, x + r, y),
                    PathVerb::Close,
                ]);
            }
        }
    }

    /// One path per look, from the edges that are `live` or not.
    fn build_batches(&self, live: bool, hidden: Option<usize>) -> Vec<Batch> {
        struct Open {
            look: Look,
            verbs: Vec<PathVerb>,
            heads: Vec<PathVerb>,
            animated: Option<NodeId>,
        }
        let mut open: Vec<Open> = Vec::new();
        for (k, e) in self.edges.iter().enumerate() {
            if e.live != live || e.verbs.is_empty() || hidden == Some(k) {
                continue;
            }
            let i = match open.iter().position(|o| o.look == e.look && o.animated.is_some() == e.animated) {
                Some(i) => i,
                None => {
                    open.push(Open { look: e.look.clone(), verbs: Vec::new(), heads: Vec::new(), animated: e.animated.then_some(e.node) });
                    open.len() - 1
                }
            };
            let o = &mut open[i];
            o.verbs.extend_from_slice(&e.verbs);
            if e.look.end != Marker::None {
                let (at, dir) = links::point_and_direction(&e.verbs, 1.0);
                Self::head(&mut o.heads, e.look.end, at, dir, e.look.width);
            }
            if e.look.start != Marker::None {
                let (at, dir) = links::point_and_direction(&e.verbs, 0.0);
                Self::head(&mut o.heads, e.look.start, at, (-dir.0, -dir.1), e.look.width);
            }
        }
        open.into_iter()
            .map(|o| {
                let mut path = Path::new(o.verbs);
                // A dragged wire changes in every frame, and so do the
                // dashes of an animated one (their offset): such a path is
                // drawn for one frame, not kept in the atlas, where a new
                // copy each frame would fill the pages until they are reset.
                path.set_volatile(live || o.animated.is_some());
                let heads = (!o.heads.is_empty()).then(|| {
                    let mut p = Path::new(o.heads);
                    p.set_volatile(live);
                    Arc::new(p)
                });
                Batch { look: o.look, path: Arc::new(path), heads, animated: o.animated, offset: 0.0 }
            })
            .collect()
    }

    fn draw_batches(p: &mut Painter, batches: &[Batch]) {
        for b in batches {
            let dashed = !b.look.dash.is_empty();
            let style = StrokeStyle { width: b.look.width, cap: if dashed { LineCap::Butt } else { LineCap::Round }, join: LineJoin::Round, miter_limit: 4.0, dash: b.look.dash.clone(), dash_offset: b.offset };
            p.stroke_path(&b.path, Paint::Solid(b.look.color), style);
            if let Some(h) = &b.heads {
                p.path(h, Some(Paint::Solid(b.look.color)), None);
            }
        }
    }

    // ---- hit tests ---------------------------------------------------------

    /// What the pointer is over: from the node under it up to the graph.
    fn target(&self, cx: &WidgetCx) -> Target {
        let (ctx, n, me) = (cx.context(), &self.names, cx.node());
        let Some(mut cur) = cx.pointer_target() else { return Target::Background };
        let (mut port, mut resizer, mut button, mut interactive) = (None, false, false, false);
        loop {
            if cur == me {
                return Target::Background;
            }
            let Some(node) = ctx.node(cur) else { return Target::Background };
            if node.parent == Some(me) {
                let item = self.index_of.get(&cur).and_then(|i| self.items.get(*i)).copied().unwrap_or(Item::Other);
                if button {
                    return Target::Button;
                }
                return match item {
                    Item::Node(k) if resizer => Target::Resizer(k),
                    Item::Node(k) => match port.and_then(|p| self.nodes[k].ports.iter().position(|x| x.node == p)) {
                        Some(p) => Target::Port(k, p),
                        None if interactive => Target::Inside,
                        None => Target::Node(k),
                    },
                    Item::Edge(k) if !interactive => Target::EdgeLabel(k),
                    _ => Target::Inside,
                };
            }
            if n.is(ctx, cur, n.t_button) {
                button = true;
            } else if n.is(ctx, cur, n.t_port) {
                port = Some(cur);
            } else if n.is(ctx, cur, n.t_resizer) {
                resizer = true;
            } else if n.takes_pointer(ctx, cur) {
                interactive = true;
            }
            let Some(parent) = node.parent else { return Target::Background };
            cur = parent;
        }
    }

    /// The edge whose wire is at a graph point.
    fn edge_at(&self, x: f32, y: f32) -> Option<usize> {
        let reach = WIRE_REACH / self.view.zoom;
        let mut best = None;
        for (k, e) in self.edges.iter().enumerate() {
            let r = reach + e.look.width / 2.0;
            let b = e.bounds;
            if e.verbs.is_empty() || x < b.x - r || y < b.y - r || x > b.x + b.width + r || y > b.y + b.height + r {
                continue;
            }
            let d = links::distance(&e.verbs, x, y);
            if d <= r && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((k, d));
            }
        }
        best.map(|b| b.0)
    }

    /// The port nearest to a graph point, within reach.
    fn port_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let reach = PORT_REACH / self.view.zoom.min(1.0);
        let mut best = None;
        for (k, n) in self.nodes.iter().enumerate() {
            let r = n.rect;
            if x < r.x - reach || y < r.y - reach || x > r.x + r.width + reach || y > r.y + r.height + reach {
                continue;
            }
            for (p, port) in n.ports.iter().enumerate() {
                let c = (r.x + port.off.x + port.off.width / 2.0, r.y + port.off.y + port.off.height / 2.0);
                let d = ((c.0 - x).powi(2) + (c.1 - y).powi(2)).sqrt();
                if d <= reach && best.is_none_or(|(_, bd)| d < bd) {
                    best = Some(((k, p), d));
                }
            }
        }
        best.map(|b| b.0)
    }

    fn port_name(&self, (k, p): (usize, usize)) -> String {
        format!("{}.{}", self.nodes[k].id, self.nodes[k].ports[p].name)
    }

    /// May a wire go from port `a` to port `b` (in either direction)?
    /// Returns the two in wire order: (output, input).
    fn connection(&self, a: (usize, usize), b: (usize, usize), rewire: Option<usize>) -> Option<((usize, usize), (usize, usize))> {
        let (pa, pb) = (&self.nodes[a.0].ports[a.1], &self.nodes[b.0].ports[b.1]);
        if a.0 == b.0 || pa.output == pb.output {
            return None;
        }
        let (out, inp) = if pa.output { (a, b) } else { (b, a) };
        let (po, pi) = (&self.nodes[out.0].ports[out.1], &self.nodes[inp.0].ports[inp.1]);
        let fits = if pi.accept.is_empty() { po.kind.is_empty() || pi.kind.is_empty() || po.kind == pi.kind } else { pi.accept.split_whitespace().any(|k| k == "*" || k == &*po.kind) };
        if !fits || self.edges.iter().enumerate().any(|(k, e)| Some(k) != rewire && e.from == Some(out) && e.to == Some(inp)) {
            return None;
        }
        let c = Connection {
            from_node: self.nodes[out.0].id.clone(),
            from_port: po.name.clone(),
            from_kind: po.kind.clone(),
            to_node: self.nodes[inp.0].id.clone(),
            to_port: pi.name.clone(),
            to_kind: pi.kind.clone(),
        };
        self.validator.as_ref().is_none_or(|v| v(&c)).then_some((out, inp))
    }

    // ---- edits -------------------------------------------------------------

    fn snapped(&self, v: f32) -> f32 {
        if self.snap > 0.0 { (v / self.snap).round() * self.snap } else { v }
    }

    /// Select these nodes and edges, and no others.
    fn select(&mut self, cx: &mut WidgetCx, nodes: &[usize], edges: &[usize]) {
        let mut changed = false;
        let controlled = self.controlled;
        for (k, n) in self.nodes.iter_mut().enumerate() {
            let on = nodes.contains(&k) && n.selectable;
            if n.selected != on {
                changed = true;
                if !controlled {
                    n.selected = on;
                    cx.set_on(n.node, "selected", on);
                }
            }
        }
        for (k, e) in self.edges.iter_mut().enumerate() {
            let on = edges.contains(&k);
            if e.selected != on {
                changed = true;
                if !controlled {
                    e.selected = on;
                    cx.set_on(e.node, "selected", on);
                }
            }
        }
        if changed {
            let mut names: Vec<String> = nodes.iter().filter(|k| self.nodes[**k].selectable).map(|&k| self.nodes[k].id.to_string()).collect();
            names.extend(edges.iter().map(|&k| edge_key(&self.edges[k].from_name, &self.edges[k].to_name)));
            cx.emit("graph.select", names.join(" "));
        }
    }

    fn selected_nodes(&self) -> Vec<usize> {
        (0..self.nodes.len()).filter(|&k| self.nodes[k].selected).collect()
    }

    fn selected_edges(&self) -> Vec<usize> {
        (0..self.edges.len()).filter(|&k| self.edges[k].selected).collect()
    }

    /// Click on a node or an edge: select it; with Shift or Ctrl add it
    /// to the selection or take it out.
    fn click_select(&mut self, cx: &mut WidgetCx, node: Option<usize>, edge: Option<usize>, mods: Modifiers) {
        let (mut nodes, mut edges) = if mods.shift || mods.ctrl { (self.selected_nodes(), self.selected_edges()) } else { (Vec::new(), Vec::new()) };
        let toggle = |list: &mut Vec<usize>, k: usize| match list.iter().position(|x| *x == k) {
            Some(i) => drop(list.remove(i)),
            None => list.push(k),
        };
        if let Some(k) = node {
            toggle(&mut nodes, k);
        }
        if let Some(k) = edge {
            toggle(&mut edges, k);
        }
        self.select(cx, &nodes, &edges);
    }

    /// Draw child `index` over the other nodes.
    fn raise(&mut self, cx: &mut WidgetCx, index: usize) {
        if self.front != Some(index) {
            self.front = Some(index);
            cx.set_child_space(ChildSpace { order: Some(self.paint_order()), ..ChildSpace::default() });
        }
    }

    /// The children drawn last, back to front: the raised node, the labels
    /// of the edges, then the panels.
    fn paint_order(&self) -> Vec<usize> {
        let is_group = |k: usize| self.nodes.iter().any(|n| !n.parent.is_empty() && n.parent == self.nodes[k].id);
        let mut order: Vec<usize> = self.front.into_iter().filter(|i| matches!(self.items.get(*i), Some(Item::Node(k)) if !is_group(*k))).collect();
        order.extend(self.edges.iter().filter(|e| e.label.is_some()).map(|e| e.index));
        order.extend(self.items.iter().enumerate().filter(|(_, it)| matches!(it, Item::Panel | Item::Other)).map(|(i, _)| i));
        order
    }

    /// The nodes that move with these: the nodes whose `parent` is one of them.
    fn with_children(&self, mut nodes: Vec<usize>) -> Vec<usize> {
        let mut i = 0;
        while i < nodes.len() {
            let id = self.nodes[nodes[i]].id.clone();
            if !id.is_empty() {
                for (k, n) in self.nodes.iter().enumerate() {
                    if n.parent == id && !nodes.contains(&k) {
                        nodes.push(k);
                    }
                }
            }
            i += 1;
        }
        nodes
    }

    /// Put node `k` at a place now, before any layout: the node is drawn
    /// there and its wires follow.
    fn move_node(&mut self, cx: &mut WidgetCx, k: usize, x: f32, y: f32) {
        let visible = self.visible();
        let n = &mut self.nodes[k];
        (n.rect.x, n.rect.y) = (x, y);
        // (the minimaps draw the node here until x and y are written)
        self.shared.live.lock().unwrap().insert(n.node, (x, y));
        // (a node dragged into view from outside it is drawn from now on)
        n.shown = !self.lod && intersects(n.rect, visible);
        // (the child keeps the rectangle of the last layout: the matrix carries the rest)
        let laid = cx.rect_of(n.node).unwrap_or(n.rect);
        let z = self.view.zoom;
        let view = Viewport { pan: (self.view.pan.0 + z * (x - laid.x), self.view.pan.1 + z * (y - laid.y)), zoom: z };
        cx.move_child(n.index, view.child_matrix(laid), if n.shown { 1.0 } else { 0.0 });
    }

    /// The wires at the nodes that are dragged get new lines, and the
    /// minimaps show the nodes where they are now.
    fn reshape_live(&mut self, cx: &mut WidgetCx) {
        for k in 0..self.edges.len() {
            if self.edges[k].live {
                self.shape_edge(k);
                self.show_label(cx, k);
            }
        }
        cx.request_repaint();
        self.tell_panels(cx);
    }

    fn set_live(&mut self, nodes: &[usize], on: bool) {
        for e in &mut self.edges {
            let at = |end: Option<(usize, usize)>| end.is_some_and(|(n, _)| nodes.contains(&n));
            if at(e.from) || at(e.to) {
                e.live = on;
            }
        }
        if !on {
            self.edges.iter_mut().for_each(|e| e.live = false);
            self.live.clear();
        }
        self.batches_stale = true;
    }

    /// The end of a drag of nodes: tell the app, and keep the places.
    fn commit_move(&mut self, cx: &mut WidgetCx, items: &[(usize, (f32, f32))]) {
        let mut parts = Vec::new();
        for &(k, from) in items {
            let n = &self.nodes[k];
            let to = (n.rect.x, n.rect.y);
            if to == from {
                continue;
            }
            parts.push(format!("{} {} {} {} {}", n.id, from.0, from.1, to.0, to.1));
            if self.controlled {
                // the app decides: back to where the properties say
                self.move_node(cx, k, from.0, from.1);
            } else {
                cx.set_on(n.node, "x", to.0 as f64);
                cx.set_on(n.node, "y", to.1 as f64);
            }
        }
        if !parts.is_empty() {
            cx.emit("graph.move", parts.join(";"));
        }
        self.forget_live(items);
    }

    /// The nodes of a drag that ended: their x and y say where they are.
    fn forget_live(&self, items: &[(usize, (f32, f32))]) {
        let mut live = self.shared.live.lock().unwrap();
        for &(k, _) in items {
            live.remove(&self.nodes[k].node);
        }
    }

    fn delete_selection(&mut self, cx: &mut WidgetCx) {
        if self.readonly {
            return;
        }
        let nodes = self.selected_nodes();
        let mut names: Vec<String> = nodes.iter().map(|&k| self.nodes[k].id.to_string()).collect();
        // the wires at a deleted node go with it
        for e in &self.edges {
            let at = |end: Option<(usize, usize)>| end.is_some_and(|(n, _)| nodes.contains(&n));
            if e.selected || at(e.from) || at(e.to) {
                names.push(edge_key(&e.from_name, &e.to_name));
            }
        }
        if !names.is_empty() {
            cx.emit("graph.delete", names.join(" "));
        }
    }

    /// Run a command by name: a `graph-button`, a key or the edit menu.
    pub(crate) fn run(&mut self, cx: &mut WidgetCx, command: &str) -> bool {
        let middle = (cx.size().width / 2.0, cx.size().height / 2.0);
        match command {
            // (about the middle, from where a glide that runs goes)
            "zoom-in" | "zoom-out" | "zoom-reset" => {
                let goal = self.goal();
                let factor = match command {
                    "zoom-in" => ZOOM_STEP,
                    "zoom-out" => 1.0 / ZOOM_STEP,
                    _ => 1.0 / goal.zoom,
                };
                let to = goal.zoom_about(middle.0, middle.1, factor, self.min_zoom, self.max_zoom);
                self.glide_to(cx, to, ZOOM_TIME);
            }
            "fit" => {
                let to = self.view_for(cx, &ViewInfo { mode: ViewMode::Fit, padding: FIT_PADDING, ..ViewInfo::default() });
                self.glide_to(cx, to, FIT_TIME);
            }
            "lock" => {
                // (React Flow's lock: no moves, no wires, no edits)
                self.readonly = !self.readonly;
                cx.set("readonly", self.readonly);
                self.sync_controls(cx);
                cx.request_repaint();
            }
            "delete" => self.delete_selection(cx),
            "select-all" => {
                let all: Vec<usize> = (0..self.nodes.len()).collect();
                self.select(cx, &all, &[]);
            }
            "copy" | "cut" => {
                let ids: Vec<String> = self.selected_nodes().iter().map(|&k| self.nodes[k].id.to_string()).collect();
                if ids.is_empty() {
                    return false;
                }
                cx.emit("graph.copy", ids.join(" "));
                if command == "cut" {
                    self.delete_selection(cx);
                }
            }
            "paste" if !self.readonly => {
                let (x, y) = self.view.to_plane(middle.0, middle.1);
                cx.emit("graph.paste", format!("{} {}", self.snapped(x), self.snapped(y)));
            }
            "undo" if !self.readonly => cx.emit("graph.undo", ""),
            "redo" if !self.readonly => cx.emit("graph.redo", ""),
            _ => return false,
        }
        true
    }

    /// Move the selected nodes by a step (the arrow keys).
    fn nudge(&mut self, cx: &mut WidgetCx, dx: f32, dy: f32) -> bool {
        let nodes: Vec<usize> = self.with_children(self.selected_nodes()).into_iter().filter(|&k| self.nodes[k].draggable).collect();
        if nodes.is_empty() || self.readonly {
            return false;
        }
        let items: Vec<(usize, (f32, f32))> = nodes.iter().map(|&k| (k, (self.nodes[k].rect.x, self.nodes[k].rect.y))).collect();
        self.set_live(&nodes, true);
        for &(k, (x, y)) in &items {
            self.move_node(cx, k, x + dx, y + dy);
        }
        self.reshape_live(cx);
        self.set_live(&nodes, false);
        self.commit_move(cx, &items);
        true
    }

    fn press(&mut self, cx: &mut WidgetCx, x: f32, y: f32, button: PointerButton, mods: Modifiers) -> Handled {
        let target = self.target(cx);
        if target == Target::Inside {
            return Handled::No;
        }
        let p = self.view.to_plane(x, y);
        match (button, target) {
            // a button is a button: its on-click runs the command (edits.rs)
            (_, Target::Button) => return Handled::No,
            (PointerButton::Middle, _) => self.drag = Drag::Pan { last: (x, y), moved: false, clear: false },
            (PointerButton::Primary, Target::Background) => match self.edge_at(p.0, p.1) {
                Some(k) => self.click_select(cx, None, Some(k), mods),
                None if mods.shift => self.drag = Drag::Select { from: p, to: p, add: true },
                None => {
                    self.glide = None;
                    // a double click zooms in about the pointer
                    let now = cx.time();
                    let double = self.last_press.is_some_and(|(t, px, py)| now - t <= DOUBLE_CLICK_TIME && (x - px).abs().max((y - py).abs()) <= DOUBLE_CLICK_REACH);
                    if double && self.zoom_on_double_click {
                        self.last_press = None;
                        let to = self.view.zoom_about(x, y, 2.0, self.min_zoom, self.max_zoom);
                        self.glide_to(cx, to, ZOOM_TIME);
                    } else {
                        self.last_press = Some((now, x, y));
                        self.drag = Drag::Pan { last: (x, y), moved: false, clear: true };
                    }
                }
            },
            (PointerButton::Primary, Target::Port(k, port)) if !self.readonly => {
                // a wire into an input: take that wire and move its end
                let rewire = (!self.nodes[k].ports[port].output).then(|| self.edges.iter().position(|e| e.to == Some((k, port)))).flatten();
                let from = rewire.and_then(|e| self.edges[e].from).unwrap_or((k, port));
                self.drag = Drag::Connect { from, at: p, rewire, over: None };
                self.batches_stale = true;
                cx.request_repaint();
            }
            (PointerButton::Primary, Target::Resizer(k)) if !self.readonly => {
                let r = self.nodes[k].rect;
                self.drag = Drag::Resize { node: k, start: p, orig: (r.width, r.height) };
            }
            (PointerButton::Primary, Target::Node(k) | Target::Port(k, _) | Target::Resizer(k)) => {
                if mods.shift || mods.ctrl || !self.nodes[k].selected {
                    self.click_select(cx, Some(k), None, mods);
                }
                self.raise(cx, self.nodes[k].index);
                if self.nodes[k].draggable && !self.readonly {
                    let mut nodes = self.selected_nodes();
                    if !nodes.contains(&k) {
                        nodes = vec![k];
                    }
                    let nodes: Vec<usize> = self.with_children(nodes).into_iter().filter(|&k| self.nodes[k].draggable).collect();
                    let items = nodes.iter().map(|&k| (k, (self.nodes[k].rect.x, self.nodes[k].rect.y))).collect();
                    self.drag = Drag::Nodes { start: p, items, moved: false };
                }
            }
            (PointerButton::Primary, Target::EdgeLabel(k)) => self.click_select(cx, None, Some(k), mods),
            _ => return Handled::No,
        }
        // The engine gives the graph the focus for a press on the graph
        // itself. A press on a part that is a child node (a header, a port,
        // a button of a node) is a press on that node: ask for the keys.
        if !cx.is_focused() {
            cx.focus();
        }
        Handled::Yes
    }

    fn moved(&mut self, cx: &mut WidgetCx, x: f32, y: f32) -> Handled {
        let p = self.view.to_plane(x, y);
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None => return Handled::No,
            Drag::Pan { last, moved, clear } => {
                self.glide = None;
                let (dx, dy) = (x - last.0, y - last.1);
                let moved = moved || dx.abs() + dy.abs() > 0.0;
                self.drag = Drag::Pan { last: (x, y), moved, clear };
                self.change_view(cx, Viewport { pan: (self.view.pan.0 + dx, self.view.pan.1 + dy), zoom: self.view.zoom });
            }
            Drag::Nodes { start, items, moved } => {
                let (dx, dy) = (p.0 - start.0, p.1 - start.1);
                let far = moved || (dx.abs() + dy.abs()) * self.view.zoom > 3.0;
                if far {
                    if !moved {
                        let nodes: Vec<usize> = items.iter().map(|i| i.0).collect();
                        self.set_live(&nodes, true);
                    }
                    for &(k, (ox, oy)) in &items {
                        self.move_node(cx, k, self.snapped(ox + dx), self.snapped(oy + dy));
                    }
                    self.reshape_live(cx);
                }
                self.drag = Drag::Nodes { start, items, moved: far };
            }
            Drag::Select { from, add, .. } => {
                self.drag = Drag::Select { from, to: p, add };
                cx.request_repaint();
            }
            Drag::Connect { from, rewire, .. } => {
                let over = self.port_at(p.0, p.1).filter(|&port| self.connection(from, port, rewire).is_some());
                self.drag = Drag::Connect { from, at: p, rewire, over };
                cx.request_repaint();
            }
            Drag::Resize { node, start, orig } => {
                let (w, h) = (self.snapped(orig.0 + p.0 - start.0).max(40.0), self.snapped(orig.1 + p.1 - start.1).max(24.0));
                if !self.controlled {
                    cx.set_on(self.nodes[node].node, "w", w as f64);
                    cx.set_on(self.nodes[node].node, "h", h as f64);
                }
                self.drag = Drag::Resize { node, start, orig };
            }
        }
        Handled::Yes
    }

    fn release(&mut self, cx: &mut WidgetCx, x: f32, y: f32) -> Handled {
        let p = self.view.to_plane(x, y);
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None => return Handled::No,
            Drag::Pan { moved, clear, .. } => {
                if !moved && clear {
                    self.select(cx, &[], &[]);
                }
            }
            Drag::Nodes { items, moved, .. } => {
                if moved {
                    self.set_live(&[], false);
                    self.commit_move(cx, &items);
                    self.reshape_all_at(cx, &items);
                }
            }
            Drag::Select { from, to, add } => {
                let r = Rect::new(from.0.min(to.0), from.1.min(to.1), (from.0 - to.0).abs(), (from.1 - to.1).abs());
                let mut nodes: Vec<usize> = (0..self.nodes.len()).filter(|&k| intersects(self.nodes[k].rect, r)).collect();
                let inside = |b: Rect| b.x >= r.x && b.y >= r.y && b.x + b.width <= r.x + r.width && b.y + b.height <= r.y + r.height;
                let mut edges: Vec<usize> = (0..self.edges.len()).filter(|&k| !self.edges[k].verbs.is_empty() && inside(self.edges[k].bounds)).collect();
                if add {
                    nodes.extend(self.selected_nodes().into_iter().filter(|k| !nodes.contains(k)).collect::<Vec<_>>());
                    edges.extend(self.selected_edges().into_iter().filter(|k| !edges.contains(k)).collect::<Vec<_>>());
                }
                self.select(cx, &nodes, &edges);
                cx.request_repaint();
            }
            Drag::Connect { from, rewire, .. } => {
                let over = self.port_at(p.0, p.1);
                let made = over.and_then(|port| self.connection(from, port, rewire));
                match (rewire, made) {
                    (Some(e), Some((out, inp))) => {
                        let old = edge_key(&self.edges[e].from_name, &self.edges[e].to_name);
                        let new = edge_key(&self.port_name(out), &self.port_name(inp));
                        if old != new {
                            cx.emit("graph.reconnect", format!("{old} {new}"));
                        }
                    }
                    // dropped on nothing: the wire is taken off
                    (Some(e), None) if over != self.edges[e].to => cx.emit("graph.delete", edge_key(&self.edges[e].from_name, &self.edges[e].to_name)),
                    (None, Some((out, inp))) => cx.emit("graph.connect", edge_key(&self.port_name(out), &self.port_name(inp))),
                    _ => {}
                }
                self.batches_stale = true;
                cx.request_repaint();
            }
            Drag::Resize { node, start, orig } => {
                // (the size the last move asked for)
                let n = &self.nodes[node];
                let (w, h) = (self.snapped(orig.0 + p.0 - start.0).max(40.0), self.snapped(orig.1 + p.1 - start.1).max(24.0));
                if (w, h) != orig {
                    cx.emit("graph.resize", format!("{} {} {} {} {}", n.id, orig.0, orig.1, w, h));
                }
            }
        }
        Handled::Yes
    }

    /// After a drag: the wires at the moved nodes are kept lines again.
    fn reshape_all_at(&mut self, cx: &mut WidgetCx, items: &[(usize, (f32, f32))]) {
        for k in 0..self.edges.len() {
            let at = |end: Option<(usize, usize)>| end.is_some_and(|(n, _)| items.iter().any(|i| i.0 == n));
            if at(self.edges[k].from) || at(self.edges[k].to) {
                self.shape_edge(k);
                self.show_label(cx, k);
            }
        }
        self.batches_stale = true;
        cx.request_repaint();
        self.tell_panels(cx);
    }

    /// Stop the drag that is going on, and put things back.
    fn cancel(&mut self, cx: &mut WidgetCx) -> bool {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None => return false,
            Drag::Nodes { items, moved: true, .. } => {
                for &(k, (x, y)) in &items {
                    self.move_node(cx, k, x, y);
                }
                self.forget_live(&items);
                self.set_live(&[], false);
                self.reshape_all_at(cx, &items);
            }
            _ => {}
        }
        self.batches_stale = true;
        cx.request_repaint();
        cx.release_pointer();
        true
    }

    fn grid(&self, p: &mut Painter, color: u32) {
        if self.grid == Grid::None || color >> 24 == 0 {
            return;
        }
        // fewer marks when zoomed far out: at least 10 pixels apart
        let mut step = self.grid_size * self.view.zoom;
        while step < 10.0 {
            step *= 5.0;
        }
        let (w, h) = (self.size.width, self.size.height);
        let (x0, y0) = (self.view.pan.0.rem_euclid(step), self.view.pan.1.rem_euclid(step));
        let cols = (0..).map(|i| x0 + i as f32 * step).take_while(|x| *x < w);
        match self.grid {
            Grid::Lines => {
                cols.for_each(|x| p.rect(Rect::new(x.round(), 0.0, 1.0, h), color));
                (0..).map(|i| y0 + i as f32 * step).take_while(|y| *y < h).for_each(|y| p.rect(Rect::new(0.0, y.round(), w, 1.0), color));
            }
            Grid::Dots | Grid::Cross => {
                for x in cols {
                    for y in (0..).map(|i| y0 + i as f32 * step).take_while(|y| *y < h) {
                        let (x, y) = (x.round(), y.round());
                        if self.grid == Grid::Dots {
                            p.rect(Rect::new(x - 1.0, y - 1.0, 2.0, 2.0), color);
                        } else {
                            p.rect(Rect::new(x - 3.0, y, 7.0, 1.0), color);
                            p.rect(Rect::new(x, y - 3.0, 1.0, 7.0), color);
                        }
                    }
                }
            }
            Grid::None => {}
        }
    }
}

impl Drop for NodeGraph {
    fn drop(&mut self) {
        // (the node is gone: the hook looks at it no more)
        self.shared.graphs.lock().unwrap().retain(|g| *g != self.me);
        self.shared.sizes.lock().unwrap().remove(&self.me);
        let mut live = self.shared.live.lock().unwrap();
        for n in &self.nodes {
            live.remove(&n.node);
        }
    }
}

impl NativeWidget for NodeGraph {
    fn places_children(&self) -> bool {
        true
    }

    fn sees_child_pointers(&self) -> bool {
        true
    }

    fn measure(&mut self, _cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let pick = |v: f32, fallback: f32| if v.is_finite() && v > 0.0 { v } else { fallback };
        Some(Size::new(pick(available.width, 480.0), pick(available.height, 320.0)))
    }

    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        self.size = size;
        let ctx = cx.context();
        let structure = ctx.structure_version();
        let structure_changed = structure != self.structure || children.len() != self.items.len();
        if structure_changed {
            self.rebuild(ctx, children);
            self.structure = structure;
        } else {
            for i in 0..children.len() {
                if children.changed(i) {
                    self.reread(ctx, children, i);
                }
            }
        }
        self.update_lod();
        let visible = self.visible();
        for i in 0..children.len() {
            match self.items[i] {
                Item::Node(k) => {
                    let n = &mut self.nodes[k];
                    n.shown = !self.lod && intersects(n.rect, visible);
                    children.place_with(i, n.rect, self.view.child_matrix(n.rect), if n.shown { 1.0 } else { 0.0 });
                }
                Item::Edge(k) => {
                    let e = &self.edges[k];
                    match (e.label, e.mid) {
                        (Some(s), Some(mid)) => children.place_with(i, Rect::new(0.0, 0.0, s.width, s.height), self.label_matrix(mid, s), if self.lod { 0.0 } else { 1.0 }),
                        (Some(s), None) => children.place_with(i, Rect::new(0.0, 0.0, s.width, s.height), IDENTITY, 0.0),
                        (None, _) => children.place_with(i, Rect::new(0.0, 0.0, 0.0, 0.0), IDENTITY, 0.0),
                    }
                }
                Item::Panel | Item::Other => {
                    let s = children.measure(i, Size::new(f32::INFINITY, f32::INFINITY));
                    let place = word(ctx, children.node(i), self.names.place);
                    // (whole pixels: text widths are fractional, and a panel must end exactly one gap from the edge)
                    let (g, w, h) = (PANEL_GAP, s.width.ceil().min(size.width), s.height.ceil().min(size.height));
                    let x = if place.ends_with("right") { size.width - w - g } else if place.ends_with("left") || place.is_empty() { g } else { (size.width - w) / 2.0 };
                    let y = if place.starts_with("bottom") { size.height - h - g } else if place.starts_with("top") || place.is_empty() { g } else { (size.height - h) / 2.0 };
                    children.place(i, Rect::new(x.round(), y.round(), w, h));
                }
            }
        }
        children.set_space(ChildSpace { order: Some(self.paint_order()), ..ChildSpace::default() });
        if structure_changed {
            self.find_controls(ctx);
        }
        self.sync_controls(cx);
        self.shared.sizes.lock().unwrap().insert(self.me, size);
        self.needs_settle = true;
        self.shared.mark();
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        if cx.vars_changed(&mut self.stamp) {
            self.looks_stale = true;
        }
        if self.looks_stale {
            self.refresh_looks(cx);
        }
        let hidden = match self.drag {
            Drag::Connect { rewire, .. } => rewire,
            _ => None,
        };
        if self.batches_stale {
            self.batches = self.build_batches(false, hidden);
            self.batches_stale = false;
        }
        self.live = self.build_batches(true, hidden);
        // the dashes of animated edges run with the CSS animation
        let reduced = cx.reduced_motion();
        for b in self.batches.iter_mut().chain(self.live.iter_mut()) {
            if let Some(edge) = b.animated {
                b.offset = if reduced { 0.0 } else { Self::offset_of(cx, edge) };
            }
        }
        if self.any_animated && !reduced {
            cx.request_frame();
        }
        // (a skin's --rf-graph-* variable, else the theme's, else a default)
        let color = |name: &str, theme: &str, fallback: u32| cx.var(name).or(cx.var(theme)).and_then(|v| renderfi::parse_color(v.trim())).unwrap_or(fallback);
        let accent = color("--rf-graph-select", "--rf-accent", 0xFF4A_8CFF);
        self.grid(p, color("--rf-graph-grid", "--rf-border", 0xFF2A_2E35));
        if self.lod {
            // far away: one box per node, no UI
            let (plain, selected) = (color("--rf-graph-lod", "--rf-graph-wire", 0xFF5A_6170), accent);
            let visible = self.visible();
            for n in self.nodes.iter().filter(|n| intersects(n.rect, visible)) {
                p.rounded_rect(self.view.rect_to_view(n.rect), 2.0, if n.selected { selected } else { plain });
            }
        }
        p.push_transform(self.view.transform());
        Self::draw_batches(p, &self.batches);
        Self::draw_batches(p, &self.live);
        if let Drag::Connect { from, at, over, .. } = &self.drag {
            // the wire that is being pulled, to the port it would connect to
            let a = self.end_of(*from);
            let b = match over {
                Some(port) => self.end_of(*port),
                None => (*at, match a.1 {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                    Side::Top => Side::Bottom,
                    Side::Bottom => Side::Top,
                }),
            };
            let mut verbs = Vec::new();
            links::link(&mut verbs, a, b, LinkShape::Bezier);
            p.stroke(verbs, accent, 2.0);
            if let Some((k, port)) = over {
                let n = &self.nodes[*k];
                let o = n.ports[*port].off;
                let r = Rect::new(n.rect.x + o.x - 3.0, n.rect.y + o.y - 3.0, o.width + 6.0, o.height + 6.0);
                p.border(r, r.width / 2.0, 2.0, accent);
            }
        }
        p.pop_transform();
        if let Drag::Select { from, to, .. } = self.drag {
            let (a, b) = (self.view.to_view(from.0, from.1), self.view.to_view(to.0, to.1));
            let r = Rect::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs());
            p.rect(r, (accent & 0x00FF_FFFF) | 0x2200_0000);
            p.border(r, 0.0, 1.0, accent);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { x, y, button, mods } => self.press(cx, x, y, button, mods),
            Event::PointerMove { x, y, .. } => self.moved(cx, x, y),
            Event::PointerUp { x, y, .. } => self.release(cx, x, y),
            Event::Wheel { x, y, dx, dy, mods } => {
                // over a panel or a widget in a node that scrolls: not ours
                if matches!(self.target(cx), Target::Inside | Target::Button) {
                    return Handled::No;
                }
                if self.pan_on_scroll && !mods.ctrl {
                    self.glide = None;
                    self.change_view(cx, Viewport { pan: (self.view.pan.0 - dx, self.view.pan.1 - dy), zoom: self.view.zoom });
                    return Handled::Yes;
                }
                // the zoom changes by the same factor for each pixel of wheel
                let pinch = mods.ctrl && dy.abs() < PINCH_STEP;
                let d = (dy * if pinch { PINCH_WHEEL } else { 1.0 }).clamp(-WHEEL_MAX, WHEEL_MAX);
                self.zoom_at(cx, x, y, (-d * WHEEL_ZOOM).exp());
                Handled::Yes
            }
            Event::Frame { time } => {
                if self.glide_frame(cx, time) { Handled::Yes } else { Handled::No }
            }
            Event::Key { ref key, pressed: true, mods } => {
                // (copy, cut, paste, undo...: the engine maps these keys for
                // every widget and they come as `command`)
                let step = if self.snap > 0.0 { self.snap } else { 10.0 } * if mods.shift { 5.0 } else { 1.0 };
                let used = match key {
                    Key::Delete | Key::Backspace => self.run(cx, "delete"),
                    Key::Escape => {
                        if !self.cancel(cx) {
                            self.select(cx, &[], &[]);
                        }
                        true
                    }
                    Key::Left => self.nudge(cx, -step, 0.0),
                    Key::Right => self.nudge(cx, step, 0.0),
                    Key::Up => self.nudge(cx, 0.0, -step),
                    Key::Down => self.nudge(cx, 0.0, step),
                    Key::PageDown | Key::PageUp if !self.nodes.is_empty() => {
                        // the next or the last node: select it and show it
                        let n = self.nodes.len();
                        let cur = self.nodes.iter().position(|n| n.selected);
                        let k = match (cur, key) {
                            (Some(k), Key::PageDown) => (k + 1) % n,
                            (Some(k), _) => (k + n - 1) % n,
                            (None, Key::PageDown) => 0,
                            (None, _) => n - 1,
                        };
                        self.select(cx, &[k], &[]);
                        let r = self.nodes[k].rect;
                        if !intersects(r, self.visible()) {
                            self.set_view_info(cx, &ViewInfo { mode: ViewMode::Center, pan_x: r.x + r.width / 2.0, pan_y: r.y + r.height / 2.0, ..ViewInfo::default() });
                        }
                        true
                    }
                    Key::Char('f') if !mods.ctrl => self.run(cx, "fit"),
                    Key::Char('+') | Key::Char('=') => self.run(cx, "zoom-in"),
                    Key::Char('-') => self.run(cx, "zoom-out"),
                    Key::Char('0') => self.run(cx, "zoom-reset"),
                    _ => false,
                };
                if used { Handled::Yes } else { Handled::No }
            }
            Event::AccessAction { id, ref action } if action == "click" => {
                let k = (id as usize).wrapping_sub(1);
                if k < self.edges.len() {
                    self.select(cx, &[], &[k]);
                    return Handled::Yes;
                }
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        let name = match command {
            EditCommand::Copy => "copy",
            EditCommand::Cut => "cut",
            EditCommand::Paste => "paste",
            EditCommand::SelectAll => "select-all",
            EditCommand::Undo => "undo",
            EditCommand::Redo => "redo",
        };
        if self.run(cx, name) { Handled::Yes } else { Handled::No }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        match self.drag {
            Drag::Pan { moved: true, .. } | Drag::Nodes { .. } => Some("grabbing"),
            Drag::Connect { .. } | Drag::Select { .. } => Some("crosshair"),
            Drag::Resize { .. } => Some("nwse-resize"),
            _ => None,
        }
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, _changed: &[Atom]) {
        let (view, detail) = (self.view, self.detail_zoom);
        self.read_props(cx);
        if self.view != view || self.detail_zoom != detail {
            // from outside (a binding, the app, a minimap): show it
            self.show_view(cx);
            if self.view != view {
                cx.emit("graph.view", format!("{} {} {}", self.view.pan.0, self.view.pan.1, self.view.zoom));
            }
        } else {
            cx.request_repaint();
        }
        // (the limits of the zoom or `readonly` may have changed)
        self.sync_controls(cx);
    }

    /// The wires in view, for screen readers. The nodes are real nodes:
    /// they describe themselves.
    fn access(&self, _cx: &WidgetCx, b: &mut AccessBuilder) {
        let visible = self.visible();
        for (k, e) in self.edges.iter().enumerate().filter(|(_, e)| !e.verbs.is_empty() && intersects(e.bounds, visible)) {
            b.begin(k as u64 + 1, "link", &format!("{} to {}", e.from_name, e.to_name), self.view.rect_to_view(e.bounds));
            b.selected(e.selected);
            b.action("click");
            b.end();
        }
    }

    /// The wires in view as parts, for the inspector and tests.
    fn inspect(&self, _cx: &WidgetCx, b: &mut InspectBuilder) {
        let visible = self.visible();
        for (k, e) in self.edges.iter().enumerate().filter(|(_, e)| !e.verbs.is_empty() && intersects(e.bounds, visible)) {
            b.begin("edge", edge_key(&e.from_name, &e.to_name), self.view.rect_to_view(e.bounds));
            b.label(&format!("{} to {}", e.from_name, e.to_name));
            b.selected(e.selected);
            b.prop("from", &*e.from_name);
            b.prop("to", &*e.to_name);
            b.prop("animated", e.animated);
            b.vars(&["--rf-edge-width", "--rf-edge-dash", "--rf-edge-marker-end"]);
            b.access(k as u64 + 1);
            b.node(e.node);
            b.end();
        }
    }
}

pub(crate) fn register(ui: &mut Ui, shared: &Arc<Shared>) -> Result<TypeId, Error> {
    let props = vec![
        prop("zoom", Kind::Float, 1.0),
        prop("pan-x", Kind::Float, 0.0),
        prop("pan-y", Kind::Float, 0.0),
        prop("min-zoom", Kind::Float, 0.05),
        prop("max-zoom", Kind::Float, 4.0),
        prop("detail-zoom", Kind::Float, 0.35),
        prop("grid", Kind::String, "dots"),
        prop("grid-size", Kind::Float, 20.0),
        prop("snap", Kind::Float, 0.0),
        prop("controlled", Kind::Bool, false),
        prop("readonly", Kind::Bool, false),
        prop("pan-on-scroll", Kind::Bool, false),
        prop("zoom-on-double-click", Kind::Bool, true),
    ];
    // (a pinch comes as the action of `on-pinch`: edits.rs gives it to the graph)
    let defaults = [("focusable", Value::Bool(true)), ("role", Value::from("group")), ("label", Value::from("Node graph")), ("on-pinch", Value::from(crate::edits::PINCH))];
    let shared = shared.clone();
    ui.register_native("node-graph", "box", props, &defaults, move |cx| Box::new(NodeGraph::new(cx, shared.clone())))
}
