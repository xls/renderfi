//! `node-graph`: a node editor written as a native widget
//! (`renderfi::native`): nodes with ports, curved wires, pan and zoom.
//!
//! ```text
//! <node-graph id="graph" zoom="1" style="flex-grow: 1"
//!     src="node noise 'Noise' 40 40 in: scale out: value;
//!          node mix 'Mix' 260 60 in: a b out: color;
//!          wire noise.value mix.a"/>
//! ```
//!
//! Register the type with [`register`]. The graph comes from the `src`
//! property (the small text format of [`Graph::parse`]) or from code
//! ([`set_graph`]). The user edits it with the mouse:
//!
//! - drag a node by its body to move it (`graph.move`);
//! - drag from a port to another port to connect them (`graph.connect`);
//!   drag a connected input away to take the wire off (`graph.disconnect`);
//! - middle drag pans, the wheel zooms about the pointer (the `zoom`,
//!   `pan-x` and `pan-y` properties follow; `graph.view`);
//! - click selects (`graph.select`), Delete removes the selected node
//!   (`graph.delete`), F shows the whole graph.
//!
//! Every edit comes out of `Ui::input` as an action with event "emit", the
//! name above and a text payload such as `noise.value -> mix.a`.
//! Colors come from the CSS variables `--graph-bg`, `--graph-grid`,
//! `--graph-node`, `--graph-header`, `--graph-text`, `--graph-wire` and
//! `--accent`, so themes apply.

use renderfi::native::{AccessBuilder, Event, Handled, InspectBuilder, NativeWidget, Painter, RegionPath, Rect, Size, WidgetCx, prop};
use renderfi::{Atom, Error, Key, Kind, NodeId, Path, PathVerb, PointerButton, TypeId, Ui, Value};
use std::sync::Arc;

/// One node of a graph. Positions are in graph units (pixels at zoom 1).
#[derive(Clone, Debug, PartialEq)]
pub struct GraphNode {
    /// Its name in wires and actions; unique in the graph.
    pub id: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

/// A wire from an output port to an input port: (node index, port index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wire {
    pub from: (usize, usize),
    pub to: (usize, usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub wires: Vec<Wire>,
}

/// The sizes of a node in graph units. A skin sets them with the
/// variables `--graph-node-width`, `--graph-header-height`,
/// `--graph-row-height` and `--graph-port-radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub node_w: f32,
    pub header_h: f32,
    pub row_h: f32,
    pub port_r: f32,
}

impl Default for Metrics {
    fn default() -> Metrics {
        Metrics { node_w: 150.0, header_h: 24.0, row_h: 20.0, port_r: 5.0 }
    }
}

impl Metrics {
    pub fn height(&self, n: &GraphNode) -> f32 {
        self.header_h + self.row_h * n.inputs.len().max(n.outputs.len()) as f32 + 8.0
    }

    fn rect(&self, n: &GraphNode) -> Rect {
        Rect::new(n.x, n.y, self.node_w, self.height(n))
    }

    /// The middle of a port: inputs on the left edge, outputs on the right.
    fn port(&self, n: &GraphNode, output: bool, index: usize) -> (f32, f32) {
        (if output { n.x + self.node_w } else { n.x }, n.y + self.header_h + self.row_h * index as f32 + self.row_h * 0.5 + 2.0)
    }

    /// The dot of a port.
    fn port_rect(&self, n: &GraphNode, output: bool, index: usize) -> Rect {
        let (x, y) = self.port(n, output, index);
        Rect::new(x - self.port_r, y - self.port_r, self.port_r * 2.0, self.port_r * 2.0)
    }

    /// The ends of a wire and the box its curve stays in.
    fn wire(&self, nodes: &[GraphNode], w: &Wire) -> ((f32, f32), (f32, f32), Rect) {
        let (a, b) = (self.port(&nodes[w.from.0], true, w.from.1), self.port(&nodes[w.to.0], false, w.to.1));
        let reach = ((b.0 - a.0).abs() * 0.5).max(30.0);
        (a, b, Rect::new(a.0.min(b.0) - reach, a.1.min(b.1) - 2.0, (a.0 - b.0).abs() + 2.0 * reach, (a.1 - b.1).abs() + 4.0))
    }
}

impl GraphNode {
    /// The height of the node with the default [`Metrics`].
    pub fn height(&self) -> f32 {
        Metrics::default().height(self)
    }
}

impl Graph {
    /// Read the text format: statements separated by `;` or line ends.
    ///
    /// ```text
    /// node <id> '<title>' <x> <y> in: <port>... out: <port>...
    /// wire <node>.<output> <node>.<input>
    /// ```
    pub fn parse(src: &str) -> Result<Graph, String> {
        let mut g = Graph::default();
        for stmt in src.split([';', '\n']).map(str::trim).filter(|s| !s.is_empty()) {
            let (kind, rest) = stmt.split_once(char::is_whitespace).unwrap_or((stmt, ""));
            match kind {
                "node" => {
                    let rest = rest.trim();
                    let (id, rest) = rest.split_once(char::is_whitespace).ok_or_else(|| format!("node: expected an id in '{stmt}'"))?;
                    let rest = rest.trim();
                    // an optional quoted title
                    let (title, rest) = match rest.strip_prefix('\'').and_then(|r| r.split_once('\'')) {
                        Some((t, r)) => (t.to_string(), r),
                        None => (id.to_string(), rest),
                    };
                    let mut node = GraphNode { id: id.to_string(), title, x: 0.0, y: 0.0, inputs: Vec::new(), outputs: Vec::new() };
                    let (mut numbers, mut section) = (0, 0);
                    for word in rest.split_whitespace() {
                        match (word, section) {
                            ("in:", _) => section = 1,
                            ("out:", _) => section = 2,
                            (w, 0) => {
                                let v: f32 = w.parse().map_err(|_| format!("node {id}: '{w}' is not a number"))?;
                                match numbers {
                                    0 => node.x = v,
                                    1 => node.y = v,
                                    _ => return Err(format!("node {id}: too many numbers")),
                                }
                                numbers += 1;
                            }
                            (w, 1) => node.inputs.push(w.to_string()),
                            (w, _) => node.outputs.push(w.to_string()),
                        }
                    }
                    if g.nodes.iter().any(|n| n.id == node.id) {
                        return Err(format!("node {id}: the id is used twice"));
                    }
                    g.nodes.push(node);
                }
                "wire" => {
                    let mut ends = rest.split_whitespace();
                    let (Some(a), Some(b), None) = (ends.next(), ends.next(), ends.next()) else { return Err(format!("wire: expected two ports in '{stmt}'")) };
                    let from = g.find_port(a, true).ok_or_else(|| format!("wire: no output '{a}'"))?;
                    let to = g.find_port(b, false).ok_or_else(|| format!("wire: no input '{b}'"))?;
                    g.wires.push(Wire { from, to });
                }
                other => return Err(format!("unknown statement '{other}' (expected node or wire)")),
            }
        }
        Ok(g)
    }

    /// `node.port` as (node index, port index).
    fn find_port(&self, name: &str, output: bool) -> Option<(usize, usize)> {
        let (node, port) = name.split_once('.')?;
        let n = self.nodes.iter().position(|n| n.id == node)?;
        let ports = if output { &self.nodes[n].outputs } else { &self.nodes[n].inputs };
        Some((n, ports.iter().position(|p| p == port)?))
    }

    fn port_name(&self, output: bool, (node, port): (usize, usize)) -> String {
        let n = &self.nodes[node];
        format!("{}.{}", n.id, if output { &n.outputs[port] } else { &n.inputs[port] })
    }

    fn wire_name(&self, w: &Wire) -> String {
        format!("{} -> {}", self.port_name(true, w.from), self.port_name(false, w.to))
    }

    /// The box around all nodes (x0, y0, x1, y1).
    fn bounds(&self, m: &Metrics) -> Option<(f32, f32, f32, f32)> {
        self.nodes.iter().map(|n| (n.x, n.y, n.x + m.node_w, n.y + m.height(n))).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    }
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Nothing,
    Node(usize),
    /// (node, port, is an output)
    Port(usize, usize, bool),
}

/// What the pointer is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    /// Moving a node: the offset of the pointer from the node's corner.
    Node { node: usize, dx: f32, dy: f32, moved: bool },
    /// Pulling a wire from an output port to the pointer (graph units).
    Wire { from: (usize, usize), x: f32, y: f32 },
    /// Panning: the last pointer position (local).
    Pan { x: f32, y: f32 },
}

/// The widget instance of one `node-graph` node.
pub struct NodeGraph {
    graph: Graph,
    /// The path of each wire in graph units, made when first drawn and kept
    /// while its ends stay (backends cache shapes by path).
    wire_paths: Vec<Option<Arc<Path>>>,
    pan: (f32, f32),
    zoom: f32,
    drag: Drag,
    hover: Hit,
    selected: Option<usize>,
    /// The last pointer position (local), for the cursor.
    pointer: (f32, f32),
    src: Atom,
    zoom_atom: Atom,
    pan_atoms: (Atom, Atom),
    /// The node sizes of the skin.
    m: Metrics,
    skin: crate::skin::Kept<Skin>,
}

fn wire_path((x0, y0): (f32, f32), (x1, y1): (f32, f32)) -> Vec<PathVerb> {
    // leave and arrive level; the bend grows with the distance
    let bend = ((x1 - x0).abs() * 0.5).max(30.0);
    vec![PathVerb::MoveTo(x0, y0), PathVerb::CubicTo(x0 + bend, y0, x1 - bend, y1, x1, y1)]
}

impl NodeGraph {
    fn new(cx: &mut WidgetCx) -> NodeGraph {
        let mut g = NodeGraph {
            graph: Graph::default(),
            wire_paths: Vec::new(),
            pan: (0.0, 0.0),
            zoom: 1.0,
            drag: Drag::None,
            hover: Hit::Nothing,
            selected: None,
            pointer: (0.0, 0.0),
            src: cx.atom("src"),
            zoom_atom: cx.atom("zoom"),
            pan_atoms: (cx.atom("pan-x"), cx.atom("pan-y")),
            m: Metrics::default(),
            skin: Default::default(),
        };
        g.read_view(cx);
        g.read_src(cx);
        g
    }

    fn read_view(&mut self, cx: &WidgetCx) {
        let num = |a: Atom| if let Value::Float(f) = cx.prop_atom(a) { f as f32 } else { 0.0 };
        self.zoom = num(self.zoom_atom).clamp(0.05, 4.0);
        self.pan = (num(self.pan_atoms.0), num(self.pan_atoms.1));
    }

    fn read_src(&mut self, cx: &WidgetCx) {
        if let Value::String(src) = cx.prop_atom(self.src)
            && !src.is_empty()
        {
            match Graph::parse(&src) {
                Ok(g) => self.replace(g),
                Err(e) => eprintln!("node-graph: src: {e}"),
            }
        }
    }

    fn replace(&mut self, graph: Graph) {
        self.wire_paths = vec![None; graph.wires.len()];
        self.graph = graph;
        self.drag = Drag::None;
        self.hover = Hit::Nothing;
        self.selected = None;
    }

    /// Show another graph.
    pub fn set_graph(&mut self, graph: Graph, cx: &mut WidgetCx) {
        self.replace(graph);
        cx.request_repaint();
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// The node the user selected (its index in `graph().nodes`).
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Is the user moving a node, pulling a wire or panning?
    pub fn is_dragging(&self) -> bool {
        self.drag != Drag::None
    }

    /// (pan x, pan y, zoom): graph point p is at `p * zoom + pan`.
    pub fn view(&self) -> (f32, f32, f32) {
        (self.pan.0, self.pan.1, self.zoom)
    }

    /// A rectangle in graph units in local pixels.
    fn local(&self, r: Rect) -> Rect {
        let (z, pan) = (self.zoom, self.pan);
        Rect::new(r.x * z + pan.0, r.y * z + pan.1, r.width * z, r.height * z)
    }

    /// The ports at the other end of the wires of a port, joined by ", ".
    fn linked(&self, i: usize, k: usize, output: bool) -> String {
        let mut out = String::new();
        for w in self.graph.wires.iter().filter(|w| if output { w.from == (i, k) } else { w.to == (i, k) }) {
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(&self.graph.port_name(!output, if output { w.to } else { w.from }));
        }
        out
    }

    /// Local pixels to graph units.
    fn to_graph(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.pan.0) / self.zoom, (y - self.pan.1) / self.zoom)
    }

    /// What is at a point in graph units: ports first, then the topmost node.
    fn hit(&self, x: f32, y: f32) -> Hit {
        let m = self.m;
        let reach = (m.port_r + 4.0).powi(2);
        for (i, n) in self.graph.nodes.iter().enumerate().rev() {
            // ports stick out of the box by their radius
            if x < n.x - m.port_r - 4.0 || x > n.x + m.node_w + m.port_r + 4.0 || y < n.y || y > n.y + m.height(n) {
                continue;
            }
            for (output, count) in [(false, n.inputs.len()), (true, n.outputs.len())] {
                for p in 0..count {
                    let (px, py) = m.port(n, output, p);
                    if (px - x).powi(2) + (py - y).powi(2) <= reach {
                        return Hit::Port(i, p, output);
                    }
                }
            }
            if x >= n.x && x <= n.x + m.node_w {
                return Hit::Node(i);
            }
        }
        Hit::Nothing
    }

    fn set_view(&mut self, cx: &mut WidgetCx, pan: (f32, f32), zoom: f32) {
        self.pan = pan;
        self.zoom = zoom;
        // the properties follow, so bindings and saved layouts see the view
        cx.set("pan-x", pan.0 as f64);
        cx.set("pan-y", pan.1 as f64);
        cx.set("zoom", zoom as f64);
        cx.emit("graph.view", format!("{} {} {zoom}", pan.0, pan.1));
        cx.request_repaint();
    }

    /// Zoom and pan so that every node shows.
    pub fn show_all(&mut self, cx: &mut WidgetCx) {
        let (Some(b), s) = (self.graph.bounds(&self.m), cx.size()) else { return };
        if s.width <= 0.0 || s.height <= 0.0 {
            return;
        }
        let zoom = ((s.width - 40.0) / (b.2 - b.0)).min((s.height - 40.0) / (b.3 - b.1)).clamp(0.05, 1.0);
        let pan = ((s.width - (b.0 + b.2) * zoom) * 0.5, (s.height - (b.1 + b.3) * zoom) * 0.5);
        self.set_view(cx, pan, zoom);
    }

    /// Put node `i` on top (last) and keep wires and state pointing at it.
    fn raise(&mut self, i: usize) -> usize {
        let last = self.graph.nodes.len() - 1;
        if i == last {
            return i;
        }
        let n = self.graph.nodes.remove(i);
        self.graph.nodes.push(n);
        let fix = |k: usize| if k == i { last } else if k > i { k - 1 } else { k };
        for w in &mut self.graph.wires {
            w.from.0 = fix(w.from.0);
            w.to.0 = fix(w.to.0);
        }
        self.selected = self.selected.map(fix);
        last
    }

    fn delete_node(&mut self, i: usize) {
        self.graph.nodes.remove(i);
        let keep: Vec<bool> = self.graph.wires.iter().map(|w| w.from.0 != i && w.to.0 != i).collect();
        let mut k = keep.iter();
        self.graph.wires.retain(|_| *k.next().unwrap());
        let mut k = keep.iter();
        self.wire_paths.retain(|_| *k.next().unwrap());
        for w in &mut self.graph.wires {
            for end in [&mut w.from.0, &mut w.to.0] {
                if *end > i {
                    *end -= 1;
                }
            }
        }
        self.selected = None;
        self.hover = Hit::Nothing;
    }

    /// Forget the paths of the wires at node `i` (it moved).
    fn wires_moved(&mut self, i: usize) {
        for (w, p) in self.graph.wires.iter().zip(&mut self.wire_paths) {
            if w.from.0 == i || w.to.0 == i {
                *p = None;
            }
        }
    }

    fn press(&mut self, cx: &mut WidgetCx, x: f32, y: f32, button: PointerButton) -> Handled {
        cx.focus();
        if button == PointerButton::Middle {
            self.drag = Drag::Pan { x, y };
            return Handled::Yes;
        }
        if button != PointerButton::Primary {
            return Handled::No;
        }
        let (gx, gy) = self.to_graph(x, y);
        match self.hit(gx, gy) {
            Hit::Node(i) => {
                let i = self.raise(i);
                let n = &self.graph.nodes[i];
                self.drag = Drag::Node { node: i, dx: gx - n.x, dy: gy - n.y, moved: false };
                if self.selected != Some(i) {
                    self.selected = Some(i);
                    cx.emit("graph.select", n.id.clone());
                }
            }
            Hit::Port(n, p, true) => self.drag = Drag::Wire { from: (n, p), x: gx, y: gy },
            Hit::Port(n, p, false) => {
                // a connected input: take the wire off and hold its loose end
                if let Some(at) = self.graph.wires.iter().position(|w| w.to == (n, p)) {
                    let w = self.graph.wires.remove(at);
                    self.wire_paths.remove(at);
                    cx.emit("graph.disconnect", self.graph.wire_name(&w));
                    self.drag = Drag::Wire { from: w.from, x: gx, y: gy };
                }
            }
            Hit::Nothing => {
                if self.selected.take().is_some() {
                    cx.emit("graph.select", "");
                }
            }
        }
        cx.request_repaint();
        Handled::Yes
    }

    fn moved(&mut self, cx: &mut WidgetCx, x: f32, y: f32) {
        self.pointer = (x, y);
        let (gx, gy) = self.to_graph(x, y);
        match self.drag {
            Drag::None => {
                let hit = self.hit(gx, gy);
                if hit != self.hover {
                    self.hover = hit;
                    cx.request_repaint();
                }
            }
            Drag::Node { node, dx, dy, .. } => {
                let n = &mut self.graph.nodes[node];
                (n.x, n.y) = ((gx - dx).round(), (gy - dy).round());
                self.drag = Drag::Node { node, dx, dy, moved: true };
                self.wires_moved(node);
                cx.request_repaint();
            }
            Drag::Wire { from, .. } => {
                self.drag = Drag::Wire { from, x: gx, y: gy };
                self.hover = self.hit(gx, gy);
                cx.request_repaint();
            }
            Drag::Pan { x: lx, y: ly } => {
                self.drag = Drag::Pan { x, y };
                self.set_view(cx, (self.pan.0 + x - lx, self.pan.1 + y - ly), self.zoom);
            }
        }
    }

    fn release(&mut self, cx: &mut WidgetCx, x: f32, y: f32) {
        let (gx, gy) = self.to_graph(x, y);
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Node { node, moved: true, .. } => {
                let n = &self.graph.nodes[node];
                cx.emit("graph.move", format!("{} {} {}", n.id, n.x, n.y));
            }
            Drag::Wire { from, .. } => {
                if let Hit::Port(n, p, false) = self.hit(gx, gy)
                    && n != from.0
                {
                    // an input takes one wire: the new one replaces the old
                    if let Some(at) = self.graph.wires.iter().position(|w| w.to == (n, p)) {
                        self.graph.wires.remove(at);
                        self.wire_paths.remove(at);
                    }
                    let w = Wire { from, to: (n, p) };
                    cx.emit("graph.connect", self.graph.wire_name(&w));
                    self.graph.wires.push(w);
                    self.wire_paths.push(None);
                }
            }
            _ => {}
        }
        self.hover = self.hit(gx, gy);
        cx.request_repaint();
    }
}

/// What a skin sets, from the CSS variables at the graph. Read when the
/// variables change, not at every paint.
struct Skin {
    bg: u32,
    grid: u32,
    node: u32,
    header: u32,
    text: u32,
    /// The title in a node's header.
    title: u32,
    /// A line around every node (transparent: none).
    node_line: u32,
    wire: u32,
    port: u32,
    accent: u32,
    shadow: u32,
    radius: f32,
    wire_width: f32,
    /// Font sizes of the title and of the port names.
    title_size: f32,
    label_size: f32,
    title_bold: bool,
    m: Metrics,
}

impl Skin {
    fn read(cx: &WidgetCx) -> Skin {
        use crate::skin::{bold, color_or, px_or};
        let d = Metrics::default();
        let wire = color_or(cx, &["--graph-wire"], 0xFF8A_93A3);
        let text = color_or(cx, &["--graph-text"], 0xFFD8_DBE0);
        Skin {
            bg: color_or(cx, &["--graph-bg"], 0xFF1B_1D21),
            grid: color_or(cx, &["--graph-grid"], 0xFF26_292F),
            node: color_or(cx, &["--graph-node"], 0xFF2E_3239),
            header: color_or(cx, &["--graph-header"], 0xFF3D_4450),
            text,
            title: color_or(cx, &["--graph-title"], text),
            node_line: color_or(cx, &["--graph-node-line"], 0),
            wire,
            port: color_or(cx, &["--graph-port"], wire),
            accent: color_or(cx, &["--graph-accent", "--accent"], 0xFF4A_8CFF),
            shadow: color_or(cx, &["--graph-shadow"], 0x6000_0000),
            radius: px_or(cx, "--graph-node-radius", 6.0).max(0.0),
            wire_width: px_or(cx, "--graph-wire-width", 2.0).max(0.25),
            title_size: px_or(cx, "--graph-title-size", 12.0).max(4.0),
            label_size: px_or(cx, "--graph-label-size", 11.0).max(4.0),
            title_bold: bold(cx, "--graph-title-weight", true),
            m: Metrics {
                node_w: px_or(cx, "--graph-node-width", d.node_w).max(20.0),
                header_h: px_or(cx, "--graph-header-height", d.header_h).max(4.0),
                row_h: px_or(cx, "--graph-row-height", d.row_h).max(4.0),
                port_r: px_or(cx, "--graph-port-radius", d.port_r).max(1.0),
            },
        }
    }
}

impl NativeWidget for NodeGraph {
    fn measure(&mut self, _cx: &mut WidgetCx, available: Size) -> Option<Size> {
        // as large as offered; a fixed size when the room has no end
        let pick = |room: f32, fallback: f32| if room.is_finite() && room > 0.0 { room } else { fallback };
        Some(Size::new(pick(available.width, 480.0), pick(available.height, 320.0)))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let size = cx.size();
        self.skin.refresh(cx, Skin::read);
        // (taken out while painting: the code below borrows `self`)
        let Some(c) = self.skin.take() else { return };
        if c.m != self.m {
            // other node sizes: the ports moved, so the wires bend anew
            self.m = c.m;
            self.wire_paths.iter_mut().for_each(|p| *p = None);
        }
        let m = self.m;
        let (zoom, pan) = (self.zoom, self.pan);
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);

        // grid lines every 40 graph units (every 200 when zoomed far out),
        // on whole pixels so they stay sharp
        let step = if zoom < 0.5 { 200.0 } else { 40.0 } * zoom;
        let thin = 1.0 / p.pixel_scale().max(1.0);
        let mut x = pan.0.rem_euclid(step);
        while x < size.width {
            p.rect(Rect::new(x.round(), 0.0, thin, size.height), c.grid);
            x += step;
        }
        let mut y = pan.1.rem_euclid(step);
        while y < size.height {
            p.rect(Rect::new(0.0, y.round(), size.width, thin), c.grid);
            y += step;
        }

        // from here on in graph units
        p.push_translate(pan.0, pan.1);
        p.push_scale(zoom);
        let (vx0, vy0) = self.to_graph(0.0, 0.0);
        let (vx1, vy1) = self.to_graph(size.width, size.height);
        let visible = |r: Rect| r.x <= vx1 && r.x + r.width >= vx0 && r.y <= vy1 && r.y + r.height >= vy0;

        // wires go under the nodes
        let nodes = &self.graph.nodes;
        for (w, path) in self.graph.wires.iter().zip(&mut self.wire_paths) {
            let (a, b, bounds) = m.wire(nodes, w);
            if !visible(bounds) {
                continue;
            }
            let path = path.get_or_insert_with(|| Arc::new(Path::new(wire_path(a, b))));
            p.path(path, None, Some((renderfi::Paint::Solid(c.wire), c.wire_width)));
        }

        // far out, labels are too small to read: leave them out
        let labels = zoom >= 0.45;
        let mut title = cx.text_style();
        title.color = c.title;
        title.font_size = c.title_size;
        title.weight = if c.title_bold { 700 } else { 400 };
        let mut label = title;
        label.color = c.text;
        label.weight = 400;
        label.font_size = c.label_size;
        let rad = c.radius;
        for (i, n) in nodes.iter().enumerate() {
            let r = m.rect(n);
            if !visible(Rect::new(r.x - 12.0, r.y - 12.0, r.width + 24.0, r.height + 24.0)) {
                continue;
            }
            if labels {
                p.shadow(Rect::new(r.x, r.y + 2.0, r.width, r.height), rad, 8.0, c.shadow);
            }
            p.rounded_rect(r, rad, c.node);
            p.rounded_rect(Rect::new(r.x, r.y, r.width, m.header_h), rad, c.header);
            // square off the header's lower corners
            let cut = rad.min(m.header_h);
            p.rect(Rect::new(r.x, r.y + m.header_h - cut, r.width, cut), c.header);
            let selected = self.selected == Some(i);
            if c.node_line >> 24 != 0 {
                p.border(r, rad, 1.0, c.node_line);
            }
            if selected || self.hover == Hit::Node(i) {
                p.border(r, rad, if selected { 2.0 } else { 1.0 }, if selected { c.accent } else { c.wire });
            }
            if labels {
                // in the middle of the header (4 px down in a header of 24 with a 12 px font)
                p.text(&n.title, &title, r.x + 10.0, r.y + 4.0 + ((m.header_h - 24.0) - (c.title_size - 12.0) * 1.25) / 2.0);
            }
            for (output, ports) in [(false, &n.inputs), (true, &n.outputs)] {
                for (k, name) in ports.iter().enumerate() {
                    let (px, py) = m.port(n, output, k);
                    let hot = self.hover == Hit::Port(i, k, output);
                    let rad = if hot { m.port_r + 2.0 } else { m.port_r };
                    p.rounded_rect(Rect::new(px - rad, py - rad, rad * 2.0, rad * 2.0), rad, if hot { c.accent } else { c.port });
                    if labels {
                        if output {
                            let t = p.text_layout(name, &label, None);
                            p.draw_text(&t, px - 10.0 - t.width(), py - 8.0, c.text);
                        } else {
                            p.text(name, &label, px + 10.0, py - 8.0);
                        }
                    }
                }
            }
        }

        // the wire being pulled, over everything
        if let Drag::Wire { from, x, y } = self.drag {
            let a = m.port(&nodes[from.0], true, from.1);
            p.stroke(wire_path(a, (x, y)), c.accent, c.wire_width);
        }
        p.pop_transform();
        p.pop_transform();
        if cx.is_focused() {
            p.border(Rect::new(0.0, 0.0, size.width, size.height), 0.0, 1.0, c.accent);
        }
        self.skin.put(c);
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { x, y, button, .. } => return self.press(cx, x, y, button),
            Event::PointerMove { x, y, .. } => self.moved(cx, x, y),
            Event::PointerUp { x, y, .. } => self.release(cx, x, y),
            Event::PointerLeave => {
                if self.hover != Hit::Nothing && self.drag == Drag::None {
                    self.hover = Hit::Nothing;
                    cx.request_repaint();
                }
            }
            Event::Wheel { x, y, dy, .. } => {
                // zoom about the pointer: the graph point under it stays
                let (gx, gy) = self.to_graph(x, y);
                let zoom = (self.zoom * (-dy * 0.0025).exp()).clamp(0.05, 4.0);
                self.set_view(cx, (x - gx * zoom, y - gy * zoom), zoom);
                return Handled::Yes;
            }
            Event::Key { ref key, pressed: true, .. } => match key {
                Key::Delete | Key::Backspace => {
                    if let Some(i) = self.selected {
                        cx.emit("graph.delete", self.graph.nodes[i].id.clone());
                        self.delete_node(i);
                        cx.request_repaint();
                    }
                    return Handled::Yes;
                }
                Key::Char('f') => {
                    self.show_all(cx);
                    return Handled::Yes;
                }
                Key::Escape if self.drag != Drag::None => {
                    self.drag = Drag::None;
                    cx.request_repaint();
                    return Handled::Yes;
                }
                _ => {}
            },
            Event::FocusIn | Event::FocusOut => cx.request_repaint(),
            Event::AccessAction { id, ref action } if action == "select" => {
                // ids are node index + 1 (see `access`)
                if let Some(i) = (id as usize).checked_sub(1).filter(|i| *i < self.graph.nodes.len()) {
                    self.selected = Some(i);
                    cx.emit("graph.select", self.graph.nodes[i].id.clone());
                    cx.request_repaint();
                }
            }
            _ => {}
        }
        Handled::No
    }

    fn cursor(&self, x: f32, y: f32) -> Option<&str> {
        match self.drag {
            Drag::Pan { .. } | Drag::Node { .. } => Some("grabbing"),
            Drag::Wire { .. } => Some("crosshair"),
            Drag::None => {
                let (gx, gy) = self.to_graph(x, y);
                match self.hit(gx, gy) {
                    Hit::Port(..) => Some("crosshair"),
                    Hit::Node(_) => Some("grab"),
                    Hit::Nothing => None,
                }
            }
        }
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.contains(&self.src) {
            self.read_src(cx);
        }
        self.read_view(cx);
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        // the nodes in view; each with its ports and what they connect to
        let size = cx.size();
        for (i, n) in self.graph.nodes.iter().enumerate() {
            let r = self.local(self.m.rect(n));
            if r.x > size.width || r.y > size.height || r.x + r.width < 0.0 || r.y + r.height < 0.0 {
                continue;
            }
            b.begin(node_access(i), "group", &n.title, r);
            b.action("select");
            b.focused(self.selected == Some(i));
            for (output, ports) in [(false, &n.inputs), (true, &n.outputs)] {
                for (k, name) in ports.iter().enumerate() {
                    b.begin(port_access(i, k, output), "button", &format!("{} {name}", if output { "output" } else { "input" }), self.local(self.m.port_rect(n, output, k)));
                    let linked = self.linked(i, k, output);
                    if !linked.is_empty() {
                        b.value(&linked);
                    }
                    b.end();
                }
            }
            b.end();
        }
    }

    /// Parts for tools: the wires in view (under the nodes, as drawn),
    /// then the nodes in view with their ports. A node's id is its id in
    /// the graph; a port's is `in.<name>` or `out.<name>`; a wire's is the
    /// input it goes to (`mix.a`: an input takes one wire).
    fn inspect(&self, cx: &WidgetCx, b: &mut InspectBuilder) {
        let size = cx.size();
        let view = Rect::new(0.0, 0.0, size.width, size.height);
        let (m, nodes) = (self.m, &self.graph.nodes);
        for w in &self.graph.wires {
            let rect = self.local(m.wire(nodes, w).2).intersect(&view);
            if rect.is_empty() {
                continue;
            }
            let (from, to) = (self.graph.port_name(true, w.from), self.graph.port_name(false, w.to));
            b.begin("wire", &to, rect);
            b.label(&self.graph.wire_name(w));
            b.prop("from", from);
            b.prop("to", to);
            b.vars(&["--graph-wire", "--graph-wire-width"]);
            b.end();
        }
        for (i, n) in nodes.iter().enumerate() {
            let rect = self.local(m.rect(n)).intersect(&view);
            if rect.is_empty() {
                continue;
            }
            b.begin("node", &n.id, rect);
            b.label(&n.title);
            b.selected(self.selected == Some(i));
            b.hover(self.hover == Hit::Node(i));
            b.focused(self.selected == Some(i) && cx.is_focused());
            b.prop("title", n.title.as_str());
            b.edit("x", n.x as f64);
            b.edit("y", n.y as f64);
            b.vars(NODE_VARS);
            b.access(node_access(i));
            for (output, ports) in [(false, &n.inputs), (true, &n.outputs)] {
                let dir = if output { "out" } else { "in" };
                for (k, name) in ports.iter().enumerate() {
                    let rect = self.local(m.port_rect(n, output, k)).intersect(&view);
                    if rect.is_empty() {
                        continue;
                    }
                    b.begin("port", format!("{dir}.{name}"), rect);
                    b.label(&format!("{dir} {name}"));
                    b.hover(self.hover == Hit::Port(i, k, output));
                    b.prop("name", name.as_str());
                    b.prop("direction", dir);
                    b.prop("wires", self.linked(i, k, output));
                    b.vars(PORT_VARS);
                    b.access(port_access(i, k, output));
                    b.end();
                }
            }
            b.end();
        }
    }

    /// A tool moves a node (`x`, `y`) as a drag by the user does: the
    /// same `graph.move` action follows. Nothing else can change.
    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let (Some(id), "node", "x" | "y") = (part.id("node"), part.kind(), name) else { return Err(format!("the node graph does not change '{name}' of '{part}'")) };
        let i = self.graph.nodes.iter().position(|n| n.id == id).ok_or_else(|| format!("no node '{id}'"))?;
        let v = value.as_f32().filter(|v| v.is_finite()).ok_or_else(|| format!("{name}: give a number"))?;
        let n = &mut self.graph.nodes[i];
        if name == "x" {
            n.x = v;
        } else {
            n.y = v;
        }
        self.wires_moved(i);
        let n = &self.graph.nodes[i];
        cx.emit("graph.move", format!("{} {} {}", n.id, n.x, n.y));
        cx.request_repaint();
        Ok(())
    }
}

const NODE_VARS: &[&str] = &[
    "--graph-node",
    "--graph-header",
    "--graph-title",
    "--graph-node-line",
    "--graph-accent",
    "--graph-shadow",
    "--graph-node-radius",
    "--graph-node-width",
    "--graph-header-height",
    "--graph-row-height",
    "--graph-title-size",
    "--graph-title-weight",
];
const PORT_VARS: &[&str] = &["--graph-port", "--graph-port-radius", "--graph-text", "--graph-label-size", "--graph-accent"];

/// Accessibility ids: a node is its index + 1, a port is under it.
fn node_access(i: usize) -> u64 {
    i as u64 + 1
}

fn port_access(i: usize, k: usize, output: bool) -> u64 {
    (node_access(i) << 16) | ((output as u64) << 15) | (k as u64 + 1)
}

/// Register the `node-graph` type. [`crate::install`] calls it.
pub(crate) fn register(ui: &mut Ui) -> Result<TypeId, Error> {
    let props = vec![
        prop("src", Kind::String, ""),
        prop("zoom", Kind::Float, 1.0),
        prop("pan-x", Kind::Float, 0.0),
        prop("pan-y", Kind::Float, 0.0),
    ];
    let defaults = [("focusable", Value::Bool(true)), ("role", Value::from("group")), ("label", Value::from("Node graph"))];
    ui.register_native("node-graph", "box", props, &defaults, |cx| Box::new(NodeGraph::new(cx)))
}

/// Show `graph` in the `node-graph` node `node`. False: not a node graph.
pub fn set_graph(ui: &mut Ui, node: NodeId, graph: Graph) -> bool {
    ui.with_native::<NodeGraph, _>(node, |g, cx| g.set_graph(graph, cx)).is_some()
}

/// A copy of the graph as the user left it.
pub fn graph(ui: &mut Ui, node: NodeId) -> Option<Graph> {
    ui.with_native::<NodeGraph, _>(node, |g, _| g.graph().clone())
}

/// A graph for tests and benchmarks: `count` nodes in rows, each wired to
/// nodes before it.
pub fn sample(count: usize) -> Graph {
    let mut g = Graph::default();
    let columns = (count as f32).sqrt().ceil().max(1.0) as usize;
    for i in 0..count {
        let (col, row) = (i % columns, i / columns);
        g.nodes.push(GraphNode {
            id: format!("n{i}"),
            title: format!("Node {i}"),
            x: 40.0 + col as f32 * 230.0 + (row % 2) as f32 * 30.0,
            y: 40.0 + row as f32 * 120.0 + (col % 3) as f32 * 12.0,
            inputs: vec!["a".into(), "b".into()],
            outputs: vec!["out".into()],
        });
        // to the node on the left and the one above
        if col > 0 {
            g.wires.push(Wire { from: (i - 1, 0), to: (i, 0) });
        }
        if row > 0 {
            g.wires.push(Wire { from: (i - columns, 0), to: (i, 1) });
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use renderfi::{Input, Modifiers, Region};

    const PAGE: &str = "<box style=\"padding: 20\"><node-graph id=\"g\" style=\"width: 600; height: 400\" \
        src=\"node noise 'Noise' 40 40 in: scale out: value; node mix 'Mix' 260 60 in: a b out: color; wire noise.value mix.a\"/></box>";

    fn setup() -> (Ui, NodeId) {
        let mut ui = Ui::with_threads(1);
        register(&mut ui).unwrap();
        let root = ui.load_markup(PAGE).unwrap();
        ui.set_root(root).unwrap();
        ui.update(640.0, 440.0);
        let g = ui.find("g").unwrap();
        (ui, g)
    }

    fn drag(ui: &mut Ui, from: (f32, f32), to: (f32, f32), button: PointerButton) -> Vec<renderfi::Action> {
        let mut out = ui.input(Input::PointerMove { x: from.0, y: from.1 });
        out.extend(ui.input(Input::PointerDown { x: from.0, y: from.1, button, mods: Modifiers::default() }));
        out.extend(ui.input(Input::PointerMove { x: (from.0 + to.0) * 0.5, y: (from.1 + to.1) * 0.5 }));
        out.extend(ui.input(Input::PointerMove { x: to.0, y: to.1 }));
        out.extend(ui.input(Input::PointerUp { x: to.0, y: to.1, button }));
        out
    }

    fn emitted(actions: &[renderfi::Action]) -> Vec<String> {
        actions.iter().filter(|a| a.event == "emit" && &*a.name != "graph.view").map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect()
    }

    #[test]
    fn parses_the_text_format() {
        let g = Graph::parse("node a 'First one' 10 20 in: x y out: z; node b out: q\n wire a.z b.q").unwrap_err();
        assert_eq!(g, "wire: no input 'b.q'");
        let g = Graph::parse("node a 'First one' 10 20 in: x y out: z; node b in: q\n wire a.z b.q").unwrap();
        assert_eq!(g.nodes[0], GraphNode { id: "a".into(), title: "First one".into(), x: 10.0, y: 20.0, inputs: vec!["x".into(), "y".into()], outputs: vec!["z".into()] });
        assert_eq!(g.nodes[1].title, "b");
        assert_eq!(g.wires, [Wire { from: (0, 0), to: (1, 0) }]);
        assert!(Graph::parse("edge a b").is_err());
    }

    #[test]
    fn drag_moves_nodes_and_connects_ports() {
        let (mut ui, g) = setup();
        // the widget's content box starts at (20, 20); "Noise" is at (40, 40)
        let acts = drag(&mut ui, (100.0, 70.0), (130.0, 110.0), PointerButton::Primary);
        assert_eq!(emitted(&acts), ["graph.select noise", "graph.move noise 70 80"]);
        // the moved node is on top now (last)
        let graph = graph(&mut ui, g).unwrap();
        assert_eq!(graph.nodes[1].id, "noise");
        assert_eq!(graph.wires, [Wire { from: (1, 0), to: (0, 0) }]);

        // from Noise's output (right edge, first row) to Mix's second input
        let noise_out = (20.0 + 70.0 + 150.0, 20.0 + 80.0 + 24.0 + 12.0);
        let mix_b = (20.0 + 260.0, 20.0 + 60.0 + 24.0 + 20.0 + 12.0);
        let acts = drag(&mut ui, noise_out, mix_b, PointerButton::Primary);
        assert_eq!(emitted(&acts), ["graph.connect noise.value -> mix.b"]);
        // pulling a connected input away takes the wire off
        let acts = drag(&mut ui, mix_b, (500.0, 300.0), PointerButton::Primary);
        assert_eq!(emitted(&acts), ["graph.disconnect noise.value -> mix.b"]);
        assert_eq!(super::graph(&mut ui, g).unwrap().wires.len(), 1);
    }

    #[test]
    fn middle_drag_pans_and_the_wheel_zooms_about_the_pointer() {
        let (mut ui, g) = setup();
        drag(&mut ui, (400.0, 300.0), (430.0, 280.0), PointerButton::Middle);
        ui.update(640.0, 440.0);
        assert_eq!((ui.get(g, "pan-x").unwrap(), ui.get(g, "pan-y").unwrap()), (Value::Float(30.0), Value::Float(-20.0)));
        // the graph point under the pointer stays under it
        let before = ui.with_native::<NodeGraph, _>(g, |w, _| w.to_graph(410.0, 260.0)).unwrap();
        ui.input(Input::Wheel { dx: 0.0, dy: -120.0 });
        ui.update(640.0, 440.0);
        let (after, zoom) = ui.with_native::<NodeGraph, _>(g, |w, _| (w.to_graph(410.0, 260.0), w.zoom)).unwrap();
        assert!(zoom > 1.3 && zoom < 1.4, "{zoom}");
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
        assert_eq!(ui.get(g, "zoom").unwrap(), Value::Float(zoom as f64));
        // a zoom set from outside (markup, a binding) is taken over
        ui.set(g, "zoom", 0.5).unwrap();
        ui.update(640.0, 440.0);
        assert_eq!(ui.with_native::<NodeGraph, _>(g, |w, _| w.zoom), Some(0.5));
    }

    #[test]
    fn keys_and_accessibility() {
        let (mut ui, g) = setup();
        let dump = ui.dump_accessibility();
        assert!(dump.contains("group \"Node graph\" [20 20 600x400]"), "{dump}");
        assert!(dump.contains("    group \"Noise\" [60 60 150x52] (select)"), "{dump}");
        assert!(dump.contains("      button \"output value\" value=\"mix.a\""), "{dump}");
        assert!(dump.contains("      button \"input a\" value=\"noise.value\""), "{dump}");
        // select through accessibility, delete with the keyboard
        assert!(ui.access_action(g, 2, "select"));
        assert_eq!(emitted(&ui.take_actions()), ["graph.select mix"]);
        ui.focus(Some(g));
        let acts = ui.input(Input::Key { key: Key::Delete, pressed: true, mods: Modifiers::default() });
        assert_eq!(emitted(&acts), ["graph.delete mix"]);
        let graph = graph(&mut ui, g).unwrap();
        assert_eq!((graph.nodes.len(), graph.wires.len()), (1, 0));
    }

    #[test]
    fn only_what_is_in_view_is_painted() {
        let (mut ui, g) = setup();
        set_graph(&mut ui, g, sample(2000));
        ui.render(640, 440, 1.0);
        let near = ui.native_stats(g).unwrap().commands;
        assert!(near < 400, "{near} commands for the few nodes in view");
        ui.with_native::<NodeGraph, _>(g, |w, cx| w.show_all(cx));
        ui.render(640, 440, 1.0);
        let all = ui.native_stats(g).unwrap().commands;
        assert!(all > 2000 * 5, "{all} commands for 2000 nodes");
    }

    #[test]
    fn tools_see_nodes_ports_and_wires() {
        let (mut ui, g) = setup();
        // no tool asks: the graph is never asked for its parts
        for _ in 0..5 {
            ui.update(640.0, 440.0);
            ui.render(640, 440, 1.0);
        }
        assert_eq!(ui.native_stats(g).unwrap().inspects, 0);

        let parts = ui.regions(g).unwrap();
        assert_eq!(parts.iter().map(|p| p.key()).collect::<Vec<_>>(), ["wire:mix.a", "node:noise", "node:mix"]);
        let view = ui.layout(g).unwrap().rect;
        Region::walk(&parts, "", &mut |path, p| {
            let r = p.rect;
            assert!(r.width > 0.0 && r.height > 0.0, "{path}: {r:?}");
            assert!(r.x >= view.x && r.y >= view.y && r.x + r.width <= view.x + view.width && r.y + r.height <= view.y + view.height, "{path}: {r:?} in {view:?}");
        });
        // the content box starts at (20, 20); "Noise" is at (40, 40), 150 wide, one row of ports
        let noise = Region::find(&parts, "node:noise").unwrap();
        assert_eq!((noise.rect, noise.label.as_str()), (Rect::new(60.0, 60.0, 150.0, 24.0 + 20.0 + 8.0), "Noise"));
        let ports: Vec<String> = Region::find(&parts, "node:mix").unwrap().children.iter().map(|p| p.key()).collect();
        assert_eq!(ports, ["port:in.a", "port:in.b", "port:out.color"]);
        let out = Region::find(&parts, "node:noise/port:out.value").unwrap();
        assert_eq!((out.prop("direction").unwrap().value.clone(), out.prop("wires").unwrap().value.clone()), (Value::from("out"), Value::from("mix.a")));
        let wire = Region::find(&parts, "wire:mix.a").unwrap();
        assert_eq!(wire.prop("from").unwrap().value, Value::from("noise.value"));
        // a point finds the part: the port dot sticks out of its node
        assert_eq!(ui.region_at(g, 210.0, 96.0).as_deref(), Some("node:noise/port:out.value"));
        assert_eq!(ui.region_at(g, 100.0, 70.0).as_deref(), Some("node:noise"));

        // a tool moves a node as a drag does: the same action
        ui.take_actions();
        ui.set_region_property(g, "node:noise", "x", Value::Float(100.0)).unwrap();
        assert_eq!(graph(&mut ui, g).unwrap().nodes[0].x, 100.0);
        assert_eq!(emitted(&ui.take_actions()), ["graph.move noise 100 40"]);
        assert!(ui.set_region_property(g, "node:noise", "title", Value::from("Other")).is_err(), "no way to rename");

        // hover and selection show as states
        ui.input(Input::PointerMove { x: 300.0, y: 90.0 });
        ui.input(Input::PointerDown { x: 300.0, y: 90.0, button: PointerButton::Primary, mods: Modifiers::default() });
        ui.input(Input::PointerUp { x: 300.0, y: 90.0, button: PointerButton::Primary });
        let parts = ui.regions(g).unwrap();
        let mix = Region::find(&parts, "node:mix").unwrap();
        assert!(mix.state.selected && mix.state.hover, "{:?}", mix.state);
        assert!(!Region::find(&parts, "node:noise").unwrap().state.selected);
    }
}
