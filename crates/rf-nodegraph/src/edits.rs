//! The edits of a graph: what the widget reports, and what the graph does
//! with them by default.
//!
//! The widget cannot change the tree (no native widget can). It reports
//! each edit as an action. [`GraphHook`] lives in the `Ui`, sees the
//! actions that `Ui::input` returns, and does the default for a graph
//! that is not `controlled`: it adds the edge, removes the nodes, pastes
//! the copies, and keeps the undo history. The app gets the same actions
//! either way.
//!
//! The history names nodes by their ids and keeps removed nodes as data
//! (type, properties, children). Undo of a delete makes the nodes again
//! from that data; a node that is not in the tree does not exist.

use crate::Shared;
use crate::graph::{Names, NodeGraph, word};
use renderfi::native::Viewport;
use renderfi::{Action, Atom, Input, Key, NodeId, Ui, UiHook, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// The action of a `graph-button` (its `on-click` and `on-key`): the hook
/// runs the button's command on its graph.
pub(crate) const BUTTON: &str = "graph:button";
/// The action of a pinch on a graph (its `on-pinch`): the hook zooms it.
pub(crate) const PINCH: &str = "graph:pinch";

/// A node that was dragged: where it was and where it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeMove {
    /// The id of the node.
    pub id: String,
    pub from: (f32, f32),
    pub to: (f32, f32),
}

/// One edit of a graph, read from an action ([`changes`]).
#[derive(Clone, Debug, PartialEq)]
pub enum GraphChange {
    /// `graph.move`: nodes were dragged.
    Move(Vec<NodeMove>),
    /// `graph.resize`: a node got a new size: old (w, h), new (w, h).
    Resize { id: String, from: (f32, f32), to: (f32, f32) },
    /// `graph.select`: the selection now: node ids and edge keys (`a.out->b.in`).
    Select(Vec<String>),
    /// `graph.connect`: a wire from an output port to an input port (`node.port`).
    Connect { from: String, to: String },
    /// `graph.reconnect`: the end of a wire was moved to another port.
    Reconnect { old: (String, String), new: (String, String) },
    /// `graph.delete`: node ids and edge keys to remove (the wires at a
    /// deleted node are in the list).
    Delete(Vec<String>),
    /// `graph.copy`: the ids of the copied nodes.
    Copy(Vec<String>),
    /// `graph.paste`: paste the copied nodes around this graph point.
    Paste { x: f32, y: f32 },
    /// `graph.undo` and `graph.redo`.
    Undo,
    Redo,
    /// `graph.view`: the user panned or zoomed.
    View(Viewport),
}

fn key_parts(key: &str) -> Option<(String, String)> {
    key.split_once("->").map(|(a, b)| (a.to_string(), b.to_string()))
}

impl GraphChange {
    /// Read an action's name and payload. `None`: not an edit of a graph.
    pub fn parse(name: &str, payload: &str) -> Option<GraphChange> {
        let words = || payload.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let nums = |s: &str| s.split_whitespace().map(|p| p.parse::<f32>().ok()).collect::<Option<Vec<f32>>>();
        Some(match name {
            "graph.move" => GraphChange::Move(
                payload
                    .split(';')
                    .filter_map(|part| {
                        let (id, rest) = part.trim().split_once(' ')?;
                        let n = nums(rest)?;
                        (n.len() == 4).then(|| NodeMove { id: id.to_string(), from: (n[0], n[1]), to: (n[2], n[3]) })
                    })
                    .collect(),
            ),
            "graph.resize" => {
                let (id, rest) = payload.split_once(' ')?;
                let n = nums(rest)?;
                if n.len() != 4 {
                    return None;
                }
                GraphChange::Resize { id: id.to_string(), from: (n[0], n[1]), to: (n[2], n[3]) }
            }
            "graph.select" => GraphChange::Select(words()),
            "graph.connect" => {
                let (from, to) = key_parts(payload.trim())?;
                GraphChange::Connect { from, to }
            }
            "graph.reconnect" => {
                let (old, new) = payload.trim().split_once(' ')?;
                GraphChange::Reconnect { old: key_parts(old)?, new: key_parts(new)? }
            }
            "graph.delete" => GraphChange::Delete(words()),
            "graph.copy" => GraphChange::Copy(words()),
            "graph.paste" => {
                let n = nums(payload)?;
                GraphChange::Paste { x: *n.first()?, y: *n.get(1)? }
            }
            "graph.undo" => GraphChange::Undo,
            "graph.redo" => GraphChange::Redo,
            "graph.view" => {
                let n = nums(payload)?;
                GraphChange::View(Viewport::new(*n.first()?, *n.get(1)?, *n.get(2)?))
            }
            _ => return None,
        })
    }
}

/// The graph edits among the actions of `Ui::input`: the graph node and
/// what changed. A `controlled` graph does nothing itself: the app reads
/// the changes here and changes the tree (or its store).
pub fn changes(actions: &[Action]) -> Vec<(NodeId, GraphChange)> {
    actions.iter().filter(|a| a.event == "emit" && a.name.starts_with("graph.")).filter_map(|a| Some((a.node, GraphChange::parse(&a.name, a.payload.as_str().unwrap_or(""))?))).collect()
}

/// A node and what is below it, as data: its type, the properties that
/// are set, and its children. The inside of a component instance is made
/// by the component, so it is not kept.
struct Snap {
    ty: Arc<str>,
    props: Vec<(Atom, Value)>,
    children: Vec<Snap>,
}

fn snapshot(ui: &Ui, node: NodeId) -> Option<Snap> {
    let ctx = ui.context();
    let n = ctx.node(node)?;
    let ty = ctx.atom_name(ctx.registry().get(n.ty)?.name)?;
    let children = n.children.iter().filter(|&&c| ctx.node(c).is_some_and(|c| c.host == NodeId::NULL || c.host == n.host)).filter_map(|&c| snapshot(ui, c)).collect();
    Some(Snap { ty, props: n.props.clone(), children })
}

fn build(ui: &mut Ui, snap: &Snap, parent: Option<NodeId>) -> Option<NodeId> {
    let node = ui.add(parent, &snap.ty, "").ok()?;
    for (prop, value) in &snap.props {
        let _ = ui.set(node, *prop, value.clone());
    }
    for c in &snap.children {
        build(ui, c, Some(node));
    }
    Some(node)
}

/// A node or an edge of a graph that a step of the history added or
/// removed: its key (a node id, or `a.out->b.in`), its place among the
/// children of the graph, and its content while it is out of the tree.
struct Kept {
    key: String,
    index: usize,
    snap: Option<Snap>,
}

/// One step of the undo history. It names nodes by their ids, so it
/// holds when a node was removed and made again.
enum Entry {
    Move(Vec<NodeMove>),
    Resize(String, (f32, f32), (f32, f32)),
    Added(Vec<Kept>),
    Removed(Vec<Kept>),
    Rewire((String, String), (String, String)),
}

/// The undo history of one graph.
#[derive(Default)]
struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

/// How many steps a graph remembers.
const HISTORY_LIMIT: usize = 200;

/// The hook of the node graphs of one UI (see the module docs).
pub(crate) struct GraphHook {
    shared: Arc<Shared>,
    histories: HashMap<NodeId, History>,
    /// The nodes that `graph.copy` named last, and their graph.
    copied: Vec<Snap>,
    names: Option<Names>,
}

/// The `graph-node` child of `graph` with this id.
fn node_by_id(ui: &Ui, n: &Names, graph: NodeId, id: &str) -> Option<NodeId> {
    let ctx = ui.context();
    ctx.node(graph)?.children.iter().copied().find(|&c| n.is(ctx, c, n.t_node) && &*word(ctx, c, n.id) == id)
}

/// The `graph-edge` child of `graph` between these ports.
fn edge_by_key(ui: &Ui, n: &Names, graph: NodeId, from: &str, to: &str) -> Option<NodeId> {
    let ctx = ui.context();
    ctx.node(graph)?.children.iter().copied().find(|&c| n.is(ctx, c, n.t_edge) && &*word(ctx, c, n.from) == from && &*word(ctx, c, n.to) == to)
}

/// A node by its id, or an edge by its key.
fn by_key(ui: &Ui, n: &Names, graph: NodeId, key: &str) -> Option<NodeId> {
    match key.split_once("->") {
        Some((from, to)) => edge_by_key(ui, n, graph, from, to),
        None => node_by_id(ui, n, graph, key),
    }
}

fn index_in(ui: &Ui, graph: NodeId, node: NodeId) -> usize {
    ui.context().node(graph).and_then(|g| g.children.iter().position(|c| *c == node)).unwrap_or(usize::MAX)
}

/// Take nodes and edges out of the graph, and keep what they were.
fn remove(ui: &mut Ui, n: &Names, graph: NodeId, items: &mut [Kept]) {
    // from the last to the first, so the indices hold when they come back
    for k in items.iter_mut().rev() {
        if let Some(node) = by_key(ui, n, graph, &k.key) {
            k.index = index_in(ui, graph, node);
            k.snap = snapshot(ui, node);
            let _ = ui.destroy(node);
        }
    }
}

/// Put them back where they were.
fn restore(ui: &mut Ui, graph: NodeId, items: &mut [Kept]) {
    for k in items.iter_mut() {
        if let Some(node) = k.snap.take().and_then(|snap| build(ui, &snap, None)) {
            let _ = ui.insert_child(graph, k.index, node);
        }
    }
}

fn run_entry(ui: &mut Ui, n: &Names, graph: NodeId, entry: &mut Entry, back: bool) {
    match entry {
        Entry::Move(nodes) => {
            for m in nodes.iter() {
                let (x, y) = if back { m.from } else { m.to };
                if let Some(node) = node_by_id(ui, n, graph, &m.id) {
                    let _ = ui.set(node, "x", x as f64);
                    let _ = ui.set(node, "y", y as f64);
                }
            }
        }
        Entry::Resize(id, from, to) => {
            let (w, h) = if back { *from } else { *to };
            if let Some(node) = node_by_id(ui, n, graph, id) {
                let _ = ui.set(node, "w", w as f64);
                let _ = ui.set(node, "h", h as f64);
            }
        }
        Entry::Added(items) if back => remove(ui, n, graph, items),
        Entry::Added(items) => restore(ui, graph, items),
        Entry::Removed(items) if back => restore(ui, graph, items),
        Entry::Removed(items) => remove(ui, n, graph, items),
        Entry::Rewire(old, new) => {
            let (now, then) = if back { (&*new, &*old) } else { (&*old, &*new) };
            if let Some(edge) = edge_by_key(ui, n, graph, &now.0, &now.1) {
                let _ = ui.set(edge, "from", then.0.clone());
                let _ = ui.set(edge, "to", then.1.clone());
            }
        }
    }
}

impl GraphHook {
    pub fn new(shared: Arc<Shared>) -> GraphHook {
        GraphHook { shared, histories: HashMap::new(), copied: Vec::new(), names: None }
    }

    fn names(&mut self, ui: &Ui) -> Names {
        self.names.get_or_insert_with(|| Names::new(ui.context())).clone()
    }

    /// Add copies of the copied nodes, with their middle at `at`, and of
    /// the wires between them. Returns the keys of what was added.
    fn paste(&mut self, ui: &mut Ui, n: &Names, graph: NodeId, at: (f32, f32)) -> Vec<Kept> {
        let value = |s: &Snap, prop| s.props.iter().find(|(a, _)| *a == prop).map(|(_, v)| v.clone());
        let number = |s: &Snap, prop| match value(s, prop) {
            Some(Value::Float(v)) => v as f32,
            Some(Value::Int(v)) => v as f32,
            _ => 0.0,
        };
        let text = |s: &Snap, prop| match value(s, prop) {
            Some(Value::String(v)) => v.to_string(),
            _ => String::new(),
        };
        let nodes: Vec<&Snap> = self.copied.iter().filter(|s| &*s.ty != "graph-edge").collect();
        if nodes.is_empty() {
            return Vec::new();
        }
        // the corner of the copied nodes goes to `at`, a step further each time
        let x0 = nodes.iter().map(|s| number(s, n.x)).fold(f32::INFINITY, f32::min);
        let y0 = nodes.iter().map(|s| number(s, n.y)).fold(f32::INFINITY, f32::min);
        let shift = (at.0 - x0, at.1 - y0);
        // new ids: the old one with a number that is free
        let taken: Vec<Arc<str>> = ui.context().node(graph).map_or(Vec::new(), |g| g.children.iter().map(|&c| word(ui.context(), c, n.id)).collect());
        let mut renamed: HashMap<String, String> = HashMap::new();
        let mut added = Vec::new();
        let selected: Vec<NodeId> = ui.context().node(graph).map_or(Vec::new(), |g| g.children.iter().copied().filter(|&c| crate::graph::flag(ui.context(), c, n.selected)).collect());
        for s in selected {
            let _ = ui.set(s, "selected", false);
        }
        for s in &nodes {
            let old = text(s, n.id);
            let new_id = (2..).map(|i| format!("{old}-{i}")).find(|id| !taken.iter().any(|t| &**t == id.as_str()) && !renamed.values().any(|v| v == id)).unwrap_or_default();
            let Some(copy) = build(ui, s, Some(graph)) else { continue };
            let _ = ui.set(copy, "id", new_id.as_str());
            let _ = ui.set(copy, "x", (number(s, n.x) + shift.0) as f64);
            let _ = ui.set(copy, "y", (number(s, n.y) + shift.1) as f64);
            let _ = ui.set(copy, "selected", true);
            added.push(Kept { key: new_id.clone(), index: index_in(ui, graph, copy), snap: None });
            renamed.insert(old, new_id);
        }
        // the wires between the copied nodes are copied too
        let port = |name: &str| -> Option<String> {
            let (node, port) = name.rsplit_once('.').unwrap_or((name, ""));
            Some(format!("{}.{}", renamed.get(node)?, port))
        };
        for s in self.copied.iter().filter(|s| &*s.ty == "graph-edge") {
            let (Some(from), Some(to)) = (port(&text(s, n.from)), port(&text(s, n.to))) else { continue };
            if let Some(copy) = build(ui, s, Some(graph)) {
                let _ = ui.set(copy, "from", from.as_str());
                let _ = ui.set(copy, "to", to.as_str());
                let _ = ui.set(copy, "selected", false);
                added.push(Kept { key: format!("{from}->{to}"), index: index_in(ui, graph, copy), snap: None });
            }
        }
        added
    }

    /// Do the default for the graph edits among `actions` (graphs that
    /// are `controlled` are left alone).
    pub fn apply(&mut self, ui: &mut Ui, actions: &[Action]) {
        if !actions.iter().any(|a| a.event == "emit" && a.name.starts_with("graph.")) {
            return;
        }
        let n = self.names(ui);
        for (graph, change) in changes(actions) {
            if matches!(ui.get(graph, "controlled"), Ok(Value::Bool(true))) {
                continue;
            }
            let entry = match change {
                GraphChange::Move(nodes) => Some(Entry::Move(nodes)),
                GraphChange::Resize { id, from, to } => Some(Entry::Resize(id, from, to)),
                GraphChange::Connect { from, to } => ui.add(Some(graph), "graph-edge", "").ok().map(|e| {
                    let _ = ui.set(e, "from", from.as_str());
                    let _ = ui.set(e, "to", to.as_str());
                    Entry::Added(vec![Kept { key: format!("{from}->{to}"), index: index_in(ui, graph, e), snap: None }])
                }),
                GraphChange::Reconnect { old, new } => edge_by_key(ui, &n, graph, &old.0, &old.1).map(|e| {
                    let _ = ui.set(e, "from", new.0.as_str());
                    let _ = ui.set(e, "to", new.1.as_str());
                    Entry::Rewire(old, new)
                }),
                GraphChange::Delete(items) => {
                    let mut kept: Vec<Kept> = items.iter().filter_map(|key| Some(Kept { key: key.clone(), index: index_in(ui, graph, by_key(ui, &n, graph, key)?), snap: None })).collect();
                    kept.sort_by_key(|k| k.index);
                    kept.dedup_by_key(|k| k.index);
                    remove(ui, &n, graph, &mut kept);
                    (!kept.is_empty()).then_some(Entry::Removed(kept))
                }
                GraphChange::Copy(ids) => {
                    // the nodes as they are now, and the wires between them
                    let inside = |name: &str| ids.iter().any(|id| id == name.rsplit_once('.').map_or(name, |p| p.0));
                    let ctx = ui.context();
                    let edges: Vec<NodeId> = ctx.node(graph).map_or(Vec::new(), |g| g.children.iter().copied().filter(|&c| n.is(ctx, c, n.t_edge) && inside(&word(ctx, c, n.from)) && inside(&word(ctx, c, n.to))).collect());
                    let nodes = ids.iter().filter_map(|id| node_by_id(ui, &n, graph, id));
                    self.copied = nodes.chain(edges).filter_map(|node| snapshot(ui, node)).collect();
                    None
                }
                GraphChange::Paste { x, y } => {
                    let added = self.paste(ui, &n, graph, (x, y));
                    (!added.is_empty()).then_some(Entry::Added(added))
                }
                GraphChange::Undo => {
                    self.undo(ui, graph);
                    None
                }
                GraphChange::Redo => {
                    self.redo(ui, graph);
                    None
                }
                GraphChange::Select(_) | GraphChange::View(_) => None,
            };
            if let Some(entry) = entry {
                let h = self.histories.entry(graph).or_default();
                h.redo.clear();
                h.undo.push(entry);
                if h.undo.len() > HISTORY_LIMIT {
                    h.undo.remove(0);
                }
            }
        }
    }

    /// A click on a `graph-button` (or Enter or Space while it has the
    /// focus) runs its command on the graph it is in. A pinch zooms the
    /// graph about the middle of the fingers.
    fn graph_action(&mut self, ui: &mut Ui, a: &Action) {
        let n = self.names(ui);
        if &*a.name == PINCH {
            let graph = a.node;
            let Some(content) = ui.layout(graph).map(|l| l.content) else { return };
            let Some((x, y)) = ui.screen_point_to_node(graph, a.x, a.y) else { return };
            let scale = match a.payload {
                Value::Float(v) => v as f32,
                _ => 1.0,
            };
            ui.with_native::<NodeGraph, _>(graph, |g, cx| g.pinch(cx, x - content.x, y - content.y, a.event, scale));
            return;
        }
        let run = match a.event {
            "click" => true,
            "key" => matches!(a.key, Some(Key::Enter) | Some(Key::Char(' '))),
            _ => false,
        };
        if !run {
            return;
        }
        let ctx = ui.context();
        let command = word(ctx, a.node, n.do_);
        let mut cur = ctx.node(a.node).and_then(|x| x.parent);
        while let Some(c) = cur {
            if n.is(ctx, c, n.t_graph) {
                ui.with_native::<NodeGraph, _>(c, |g, cx| g.run(cx, &command));
                return;
            }
            cur = ctx.node(c).and_then(|x| x.parent);
        }
    }

    pub fn undo(&mut self, ui: &mut Ui, graph: NodeId) -> bool {
        let n = self.names(ui);
        let Some(h) = self.histories.get_mut(&graph) else { return false };
        let Some(mut entry) = h.undo.pop() else { return false };
        run_entry(ui, &n, graph, &mut entry, true);
        h.redo.push(entry);
        true
    }

    pub fn redo(&mut self, ui: &mut Ui, graph: NodeId) -> bool {
        let n = self.names(ui);
        let Some(h) = self.histories.get_mut(&graph) else { return false };
        let Some(mut entry) = h.redo.pop() else { return false };
        run_entry(ui, &n, graph, &mut entry, false);
        h.undo.push(entry);
        true
    }
}

impl UiHook for GraphHook {
    fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<Action>> {
        if self.shared.graphs.lock().unwrap().is_empty() {
            return None;
        }
        // the event goes on; then the edits the graphs report are done
        let mut actions = ui.input(input.clone());
        if actions.iter().any(|a| &*a.name == BUTTON || &*a.name == PINCH) {
            // the buttons and pinches of graphs: the graph does them, the
            // app gets what the graph reports
            let (mine, rest): (Vec<Action>, Vec<Action>) = actions.into_iter().partition(|a| &*a.name == BUTTON || &*a.name == PINCH);
            actions = rest;
            for a in &mine {
                self.graph_action(ui, a);
            }
            actions.extend(ui.take_actions());
        }
        self.apply(ui, &actions);
        Some(actions)
    }

    fn updated(&mut self, ui: &mut Ui) {
        if !self.shared.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let graphs = self.shared.graphs.lock().unwrap().clone();
        for g in graphs {
            ui.with_native::<NodeGraph, _>(g, |w, cx| w.settle(cx));
        }
    }
}

/// Do the default for graph edits that did not come out of `Ui::input`:
/// the actions of `Ui::take_actions` after a command run from code.
pub fn apply(ui: &mut Ui, actions: &[Action]) {
    ui.with_hook::<GraphHook, _>(|h, ui| h.apply(ui, actions));
}
