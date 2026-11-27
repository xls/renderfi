//! The graph editor: curves of properties on a canvas, with keys and
//! handles as nodes you can drag. It has two graphs:
//!
//! - **Value**: each value of a property (x, y, ...) over time. The
//!   handles are the bezier handles. On a continuous key (and on easy ease
//!   and auto bezier keys) the other handle turns with the dragged one;
//!   Alt breaks the tangent, so the handle moves alone.
//! - **Speed**: how fast each property changes, as in After Effects. A
//!   handle sits at the speed of a key's side and reaches as far as its
//!   influence: drag it up or down for the speed, sideways for the
//!   influence. Keys of continuous keys keep the same speed on both sides
//!   (Alt breaks that too).
//!
//! Which curves show: the selected properties; without any, the animated
//! properties of the selected tracks; without those, every animated
//! property in the list.
//!
//! The keys and handles sit in the "world" box, placed in percent: time
//! like everywhere, value inside the range the world box stands for. Zoom
//! and pan move and size only the world box. The curves are drawn again
//! on the canvas, which is a repaint and no layout.

use super::{Drag, Event, GraphKind, Mode, TimelineView};
use crate::axis::nice_step;
use crate::edit::Target;
use crate::model::{Ease, Handle, Interp, Property, Timeline};
use renderfi::canvas::Drawing;
use renderfi::{Action, Color, Error, Length, NodeId, Ui, atoms};
use rf_widgets::Widgets;
use rf_widgets::tree::{self, find_class};

/// Room between two value lines of the grid, at least (pixels).
const GRID_ROOM: f64 = 44.0;
/// Pixels between two points of a speed curve.
const SPEED_STEP: f32 = 3.0;

/// One curve: a value of a property, or (speed graph) a whole property.
pub(super) struct Curve {
    pub track: usize,
    pub prop: usize,
    /// Which value of the property (x, y, ...); 0 in the speed graph.
    pub dim: usize,
    /// Index into the curve colors.
    color: usize,
}

/// The node of a key on a curve.
pub(super) struct GraphKey {
    pub node: NodeId,
    pub curve: usize,
    pub id: u32,
}

/// The node at the end of a handle.
struct GraphHandle {
    node: NodeId,
    curve: usize,
    id: u32,
    out: bool,
}

/// A handle being dragged.
pub(super) struct HandleDrag {
    track: usize,
    prop: usize,
    dim: usize,
    id: u32,
    out: bool,
    /// The other handle follows (a continuous key, without Alt).
    link: bool,
    /// The bezier handle when the drag began (value graph).
    from: Handle,
    /// The speed and influence when the drag began (speed graph).
    ease: Option<Ease>,
    /// Frames to the other key.
    span: f64,
}

/// Colors of the drawing, read from the computed style of the color nodes.
#[derive(Clone, Copy, PartialEq, Default)]
struct Colors {
    grid: u32,
    axis: u32,
    handle: u32,
    curves: [u32; 6],
}

pub(super) struct Graph {
    pub kind: GraphKind,
    canvas: NodeId,
    world: NodeId,
    labels: NodeId,
    /// The name of the drawing.
    name: String,
    /// The nodes whose `color` the drawing uses: grid, axis, handle, six curves.
    color_nodes: [NodeId; 9],
    /// The values at the bottom and top edge.
    pub values: (f64, f64),
    /// The values the bottom and top of the world box stand for.
    world_values: (f64, f64),
    pub curves: Vec<Curve>,
    pub keys: Vec<GraphKey>,
    handles: Vec<GraphHandle>,
    label_nodes: Vec<NodeId>,
    /// The canvas must be drawn again.
    pub dirty: bool,
    /// Fit the curves into the view at the next sync.
    pub fit: bool,
    /// (width, height, colors) of the last drawing.
    drawn: Option<(f32, f32, Colors)>,
}

impl Graph {
    pub(super) fn new(ui: &mut Ui, root: NodeId, id: u32) -> Result<Graph, Error> {
        let find = |ui: &Ui, class: &str| find_class(ui, root, class).ok_or(Error::InvalidArgument("the timeline markup misses a part"));
        let canvas = find(ui, "tl-graph-canvas")?;
        let name = format!("tl{id}-graph");
        ui.set(canvas, atoms::SRC, name.as_str())?;
        let mut color_nodes = [canvas; 9];
        for (node, class) in color_nodes.iter_mut().zip(["tl-c-grid", "tl-c-axis", "tl-c-handle", "tl-c-curve-0", "tl-c-curve-1", "tl-c-curve-2", "tl-c-curve-3", "tl-c-curve-4", "tl-c-curve-5"]) {
            *node = find(ui, class)?;
        }
        Ok(Graph {
            kind: GraphKind::Value,
            canvas,
            world: find(ui, "tl-graph-world")?,
            labels: find(ui, "tl-graph-labels")?,
            name,
            color_nodes,
            values: (0.0, 100.0),
            world_values: (0.0, 100.0),
            curves: Vec::new(),
            keys: Vec::new(),
            handles: Vec::new(),
            label_nodes: Vec::new(),
            dirty: true,
            fit: true,
            drawn: None,
        })
    }

    fn colors(&self, ui: &Ui) -> Colors {
        let c = |i: usize| ui.layout(self.color_nodes[i]).map_or(0xFF80_8080, |l| l.style.text.color);
        Colors { grid: c(0), axis: c(1), handle: c(2), curves: [c(3), c(4), c(5), c(6), c(7), c(8)] }
    }

    /// Where a value is in the world box, in percent from its top.
    fn percent(&self, value: f64) -> f32 {
        ((self.world_values.1 - value) / (self.world_values.1 - self.world_values.0) * 100.0) as f32
    }

    /// The height of key `i` of `prop` on the curve of value `dim`: its
    /// value, or in the speed graph the speed leaving it (arriving at the last key).
    pub(super) fn key_y(&self, prop: &Property, i: usize, dim: usize) -> f64 {
        match self.kind {
            GraphKind::Value => prop.keys()[i].value[dim],
            GraphKind::Speed => prop.ease(i, true).or_else(|| prop.ease(i, false)).map_or(0.0, |e| e.speed),
        }
    }

    /// Where the end of a handle of key `i` is: (frame, height). None when
    /// that side shows no handle.
    fn handle_point(&self, prop: &Property, i: usize, out: bool, dim: usize) -> Option<(f64, f64)> {
        let key = &prop.keys()[i];
        let side = if out { key.interp_out } else { key.interp_in };
        match self.kind {
            GraphKind::Value => {
                let h = prop.handle(i, out).filter(|_| has_handle(side))?;
                Some((key.time + h.dt[dim], key.value[dim] + h.dv[dim]))
            }
            GraphKind::Speed => {
                let e = prop.ease(i, out)?;
                let other = &prop.keys()[if out { i + 1 } else { i - 1 }];
                // a held part has no speed to shape
                if (if out { key.interp_out } else { other.interp_out }) == Interp::Hold {
                    return None;
                }
                Some((key.time + e.influence * (other.time - key.time), e.speed))
            }
        }
    }
}

/// Does this side of a key have a bezier handle to show?
fn has_handle(interp: Interp) -> bool {
    matches!(interp, Interp::Bezier | Interp::EasyEase | Interp::AutoBezier)
}

impl TimelineView {
    /// The graph editor's parts for tools (parts.rs): the curves, each
    /// with its keys and handles.
    pub(super) fn describe_graph(&self, ui: &Ui, model: &Timeline, view: renderfi::Rect, b: &mut renderfi::InspectBuilder) {
        let g = &self.graph;
        let rect = |n| tree::screen_rect(ui, n).unwrap_or_default();
        // (curves are drawn over the whole canvas: their keys say where they are)
        let canvas = tree::screen_rect(ui, g.canvas).unwrap_or(view);
        b.begin("graph", "", canvas);
        b.prop("kind", if g.kind == GraphKind::Value { "value" } else { "speed" });
        b.prop("value-bottom", g.values.0);
        b.prop("value-top", g.values.1);
        b.vars(&["--tl-grid", "--tl-axis"]);
        for (c, curve) in g.curves.iter().enumerate() {
            let Some(prop) = model.tracks.get(curve.track).and_then(|t| t.properties.get(curve.prop)) else { continue };
            b.begin("curve", c, canvas);
            b.label(&format!("{} {}", model.tracks[curve.track].name, super::parts::value_name(prop.dims, curve.dim)));
            b.prop("layer", curve.track as i64);
            b.prop("property", prop.name.as_str());
            b.prop("dim", curve.dim as i64);
            b.var(["--tl-curve-x", "--tl-curve-y", "--tl-curve-z", "--tl-curve-a", "--tl-curve-b", "--tl-curve-c"][curve.color % 6]);
            for key in g.keys.iter().filter(|k| k.curve == c) {
                let Some(k) = prop.key_by_id(key.id).map(|i| &prop.keys()[i]) else { continue };
                b.begin("key", key.id, rect(key.node));
                b.selected(k.selected);
                b.prop("time", k.time);
                b.prop("value", k.value[curve.dim]);
                b.end();
            }
            for h in g.handles.iter().filter(|h| h.curve == c) {
                b.begin("handle", format!("{}-{}", h.id, if h.out { "out" } else { "in" }), rect(h.node));
                b.prop("key", h.id as i64);
                b.prop("side", if h.out { "out" } else { "in" });
                if let Some(k) = prop.key_by_id(h.id).map(|i| &prop.keys()[i]) {
                    let handle = if h.out { k.handle_out } else { k.handle_in };
                    b.prop("dt", handle.dt[curve.dim]);
                    b.prop("dv", handle.dv[curve.dim]);
                }
                b.end();
            }
            b.end();
        }
        b.end();
    }

    /// Pick the curves to show.
    fn pick_curves(&self, model: &Timeline) -> Vec<Curve> {
        let shown = |pick: &dyn Fn(usize, &Property) -> bool| -> Vec<(usize, usize)> {
            self.rows.iter().filter_map(|r| Some((r.track, r.prop?))).filter(|&(t, p)| model.tracks[t].properties[p].animated() && pick(t, &model.tracks[t].properties[p])).collect()
        };
        let mut props = shown(&|_, p| p.selected);
        if props.is_empty() {
            props = shown(&|t, _| model.tracks[t].selected);
        }
        if props.is_empty() {
            props = shown(&|_, _| true);
        }
        let mut curves = Vec::new();
        let mut singles = 0;
        for (track, prop) in props {
            // the speed graph has one curve per property
            let dims = if self.graph.kind == GraphKind::Speed { 1 } else { model.tracks[track].properties[prop].dims };
            for dim in 0..dims {
                // x, y, z are red, green, blue; single curves take the other colors in turn
                let color = if dims > 1 { dim.min(2) } else { 3 + singles % 3 };
                curves.push(Curve { track, prop, dim, color });
            }
            singles += usize::from(dims == 1);
        }
        curves
    }

    /// Make the graph match the model: the curves to show, their key and
    /// handle nodes, and a new drawing. Does nothing while the layers show.
    pub(super) fn graph_sync(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        if self.mode != Mode::Graph {
            return Ok(());
        }
        let curves = self.pick_curves(model);
        // other curves than before: fit them into the view
        let same = curves.len() == self.graph.curves.len() && curves.iter().zip(&self.graph.curves).all(|(a, b)| (a.track, a.prop, a.dim) == (b.track, b.prop, b.dim));
        self.graph.curves = curves;
        if !same || self.graph.fit {
            self.graph_fit(model);
        }
        self.graph.fit = false;
        self.graph.dirty = true;
        self.place_world(ui)?;
        // key nodes
        let colors = self.graph.colors(ui);
        let world = self.graph.world;
        let mut keys = std::mem::take(&mut self.graph.keys);
        let mut handles = std::mem::take(&mut self.graph.handles);
        let (mut k, mut h) = (0, 0);
        for (ci, c) in self.graph.curves.iter().enumerate() {
            let prop = &model.tracks[c.track].properties[c.prop];
            for (i, key) in prop.keys().iter().enumerate() {
                if k == keys.len() {
                    keys.push(GraphKey { node: ui.add(Some(world), "tl-graph-key", "")?, curve: ci, id: key.id() });
                }
                let node = keys[k].node;
                keys[k] = GraphKey { node, curve: ci, id: key.id() };
                k += 1;
                ui.set(node, atoms::LEFT, Length::percent(self.percent(key.time)))?;
                ui.set(node, atoms::TOP, Length::percent(self.graph.percent(self.graph.key_y(prop, i, c.dim))))?;
                ui.set(node, atoms::BORDER_COLOR, Color(colors.curves[c.color]))?;
                ui.set(node, atoms::CHECKED, key.selected)?;
                // a selected key shows its handles
                for out in [false, true] {
                    let Some((time, y)) = self.graph.handle_point(prop, i, out, c.dim).filter(|_| key.selected) else { continue };
                    if h == handles.len() {
                        handles.push(GraphHandle { node: ui.add(Some(world), "tl-graph-handle", "")?, curve: ci, id: key.id(), out });
                    }
                    let node = handles[h].node;
                    handles[h] = GraphHandle { node, curve: ci, id: key.id(), out };
                    h += 1;
                    ui.set(node, atoms::LEFT, Length::percent(self.percent(time)))?;
                    ui.set(node, atoms::TOP, Length::percent(self.graph.percent(y)))?;
                }
            }
        }
        for extra in keys.drain(k..) {
            ui.destroy(extra.node)?;
        }
        for extra in handles.drain(h..) {
            ui.destroy(extra.node)?;
        }
        self.graph.keys = keys;
        self.graph.handles = handles;
        Ok(())
    }

    /// The selection of keys changed: the graph shows other handles.
    pub(super) fn graph_selection(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        self.graph_sync(ui, model)
    }

    /// Choose the value range so that all curves are in view, with some room.
    fn graph_fit(&mut self, model: &Timeline) {
        let speed = self.graph.kind == GraphKind::Speed;
        let ranges = self.graph.curves.iter().filter_map(|c| {
            let prop = &model.tracks[c.track].properties[c.prop];
            if speed { prop.speed_range() } else { prop.value_range(c.dim) }
        });
        // the speed graph always shows the zero line
        let start = if speed { (0.0, 0.0) } else { (f64::MAX, f64::MIN) };
        let (low, high) = ranges.fold(start, |r, v| (r.0.min(v.0), r.1.max(v.1)));
        let (low, high) = if low > high { (0.0, 100.0) } else { (low, high) };
        let room = if high > low { (high - low) * 0.14 } else { low.abs().max(1.0) * 0.5 };
        self.graph.values = (low - room, high + room);
        self.graph.world_values = self.graph.values;
    }

    /// Size the world box for the value range in view.
    fn place_world(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let (low, high) = self.graph.values;
        let (world_low, world_high) = self.graph.world_values;
        let span = high - low;
        ui.set(self.graph.world, atoms::TOP, Length::percent((-(world_high - high) / span * 100.0) as f32))?;
        ui.set(self.graph.world, atoms::HEIGHT, Length::percent(((world_high - world_low) / span * 100.0) as f32))
    }

    /// The wheel over the graph with Shift (pan the values) or Alt (zoom
    /// them around the pointer, `at` from 0 at the top to 1 at the bottom).
    pub(super) fn graph_wheel(&mut self, ui: &mut Ui, _model: &Timeline, dy: f64, at: f64, zoom: bool) -> Result<(), Error> {
        let (low, high) = self.graph.values;
        let span = high - low;
        self.graph.values = if zoom {
            let anchor = high - at * span;
            let new_span = span * (dy * 0.004).exp();
            let high = anchor + at * new_span;
            (high - new_span, high)
        } else {
            let by = -dy / self.view_rect(ui).height.max(1.0) as f64 * span;
            (low + by, high + by)
        };
        self.graph.dirty = true;
        self.place_world(ui)
    }

    /// Dragging the end of a handle shapes the curve; that side becomes a
    /// bezier. Value graph: the handle follows the pointer. Speed graph: up
    /// and down is the speed, sideways the influence.
    pub(super) fn handle_drag(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            let Some(h) = self.graph.handles.iter().find(|h| h.node == a.node) else { return Ok(()) };
            let Some(c) = self.graph.curves.get(h.curve) else { return Ok(()) };
            let prop = &model.tracks[c.track].properties[c.prop];
            let (Some(i), out) = (prop.key_by_id(h.id), h.out) else { return Ok(()) };
            let (Some(from), ease) = (prop.handle(i, out), prop.ease(i, out)) else { return Ok(()) };
            let span = prop.keys()[if out { i + 1 } else { i - 1 }].time - prop.keys()[i].time;
            // Alt breaks the tangent, as in After Effects
            let link = !a.mods.alt && prop.linked(i);
            let drag = HandleDrag { track: c.track, prop: c.prop, dim: c.dim, id: h.id, out, link, from, ease, span };
            self.begin_edit(model, "timeline.undo.change-handle", &[Target::Property(c.track, c.prop)]);
            self.drag = Some(Drag::Handle(drag));
        }
        let Some(Drag::Handle(d)) = &self.drag else { return Ok(()) };
        let (track, prop_index) = (d.track, d.prop);
        if a.event == "drag-cancel" {
            self.drag = None;
            self.cancel_edit(model);
        } else {
            let frames = self.drag_frames(ui, a);
            let value = -(a.dy as f64) / self.view_rect(ui).height.max(1.0) as f64 * (self.graph.values.1 - self.graph.values.0);
            let prop = &mut model.tracks[track].properties[prop_index];
            let Some(i) = prop.key_by_id(d.id) else { return Ok(()) };
            match (self.graph.kind, d.ease) {
                (GraphKind::Speed, Some(e)) => {
                    // the influence grows when the handle moves away from its key
                    let influence = e.influence + frames / d.span;
                    prop.set_ease(i, d.out, Ease { speed: e.speed + value, influence }, d.link);
                }
                _ => prop.set_handle(i, d.out, d.dim, (d.from.dt[d.dim] + frames, d.from.dv[d.dim] + value), d.link),
            }
            if a.event == "drag-end" {
                self.drag = None;
                self.end_edit(model);
            }
        }
        self.event(Event::KeysChanged);
        self.keys_changed(ui, widgets, model, &[(track, prop_index)])
    }

    /// Draw the grid, the curves and the handle lines if something
    /// changed (keys, the view, the size, the theme). True if it drew.
    pub(super) fn graph_frame(&mut self, ui: &mut Ui, model: &Timeline) -> bool {
        if self.mode != Mode::Graph {
            return false;
        }
        let Some((w, h)) = ui.layout(self.graph.canvas).map(|l| (l.content.width, l.content.height)).filter(|s| s.0 > 0.0 && s.1 > 0.0) else { return false };
        let colors = self.graph.colors(ui);
        if !self.graph.dirty && self.graph.drawn == Some((w, h, colors)) {
            return false;
        }
        self.graph.dirty = false;
        self.graph.drawn = Some((w, h, colors));
        let (start, end) = self.axis.view();
        let (low, high) = self.graph.values;
        let x = |frame: f64| ((frame - start) / (end - start)) as f32 * w;
        let y = |value: f64| ((high - value) / (high - low)) as f32 * h;
        let mut d = Drawing::new();
        // time lines where the ruler has its labels
        let (major, _) = rf_widgets::ruler::steps(ui, self.n.ruler).unwrap_or((10.0, 1));
        let mut frame = (start.max(model.start) / major).ceil() * major;
        while frame <= end.min(model.end) {
            d.move_to(x(frame).round() + 0.5, 0.0).line_to(x(frame).round() + 0.5, h);
            frame += major;
        }
        // value lines at round numbers, and their labels
        let step = nice_step((high - low) * GRID_ROOM / h as f64);
        let mut lines = Vec::new();
        let mut value = (low / step).ceil() * step;
        while value <= high {
            if value.abs() > step * 1e-6 {
                d.move_to(0.0, y(value).round() + 0.5).line_to(w, y(value).round() + 0.5);
            }
            lines.push(value);
            value += step;
        }
        d.stroke(colors.grid, 1.0);
        d.move_to(0.0, y(0.0).round() + 0.5).line_to(w, y(0.0).round() + 0.5).stroke(colors.axis, 1.0);
        // the curves
        for c in &self.graph.curves {
            let prop = &model.tracks[c.track].properties[c.prop];
            match self.graph.kind {
                GraphKind::Value => value_path(&mut d, prop, c.dim, (start, end), w, &x, &y),
                GraphKind::Speed => speed_path(&mut d, prop, (start, end), w, &x, &y),
            }
            d.stroke(colors.curves[c.color], 1.6);
        }
        // the lines from selected keys to their handles
        let mut any = false;
        for handle in &self.graph.handles {
            let Some(c) = self.graph.curves.get(handle.curve) else { continue };
            let prop = &model.tracks[c.track].properties[c.prop];
            let Some(i) = prop.key_by_id(handle.id) else { continue };
            let Some((time, to)) = self.graph.handle_point(prop, i, handle.out, c.dim) else { continue };
            // the speed graph: a level line at the speed of that side
            let from = if self.graph.kind == GraphKind::Speed { to } else { prop.keys()[i].value[c.dim] };
            d.move_to(x(prop.keys()[i].time), y(from)).line_to(x(time), y(to));
            any = true;
        }
        if any {
            d.stroke(colors.handle, 1.0);
        }
        ui.set_drawing(&self.graph.name, &d);
        let r = self.value_labels(ui, &lines, step, &y);
        debug_assert!(r.is_ok(), "graph labels: {r:?}");
        true
    }

    /// The numbers at the left of the value lines.
    fn value_labels(&mut self, ui: &mut Ui, lines: &[f64], step: f64, y: &dyn Fn(f64) -> f32) -> Result<(), Error> {
        while self.graph.label_nodes.len() > lines.len() {
            ui.destroy(self.graph.label_nodes.pop().unwrap())?;
        }
        while self.graph.label_nodes.len() < lines.len() {
            let label = tree::add(ui, self.graph.labels, usize::MAX, "text", "tl-graph-label")?;
            self.graph.label_nodes.push(label);
        }
        // as many digits as the step needs
        let digits = (-step.log10().floor()).max(0.0) as usize;
        for (&node, &value) in self.graph.label_nodes.iter().zip(lines) {
            // no room above a line at the very top
            tree::show(ui, node, y(value) >= 14.0)?;
            ui.set(node, atoms::TOP, y(value).round())?;
            ui.set(node, atoms::TEXT, format!("{:.*}", digits, value + 0.0))?;
        }
        Ok(())
    }
}

/// The value curve of value `dim`: flat before the first key and after the
/// last one, the bezier segments between.
fn value_path(d: &mut Drawing, prop: &Property, dim: usize, (start, end): (f64, f64), w: f32, x: &dyn Fn(f64) -> f32, y: &dyn Fn(f64) -> f32) {
    let keys = prop.keys();
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else { return };
    d.move_to(x(first.time).min(0.0), y(first.value[dim])).line_to(x(first.time), y(first.value[dim]));
    for i in 0..keys.len() - 1 {
        let Some(s) = prop.segment(i) else { continue };
        let (t, v) = s.points(dim);
        if s.t1 < start || s.t0 > end {
            // out of view: only go to its end
            d.move_to(x(t[3]), y(v[3]));
        } else if s.hold {
            d.line_to(x(t[3]), y(v[0])).line_to(x(t[3]), y(v[3]));
        } else {
            d.cubic_to(x(t[1]), y(v[1]), x(t[2]), y(v[2]), x(t[3]), y(v[3]));
        }
    }
    d.line_to(x(last.time).max(w), y(last.value[dim]));
}

/// The speed curve of a property: zero outside the keys, sampled every few
/// pixels inside each segment in view. The speed can jump at a key (a
/// broken tangent, a hold): the line goes straight up or down there.
fn speed_path(d: &mut Drawing, prop: &Property, (start, end): (f64, f64), w: f32, x: &dyn Fn(f64) -> f32, y: &dyn Fn(f64) -> f32) {
    let keys = prop.keys();
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else { return };
    d.move_to(x(first.time).min(0.0), y(0.0)).line_to(x(first.time), y(0.0));
    for i in 0..keys.len() - 1 {
        let Some(s) = prop.segment(i).filter(|s| s.t1 >= start && s.t0 <= end) else { continue };
        let (from, to) = (s.t0.max(start), s.t1.min(end));
        let steps = ((x(to) - x(from)) / SPEED_STEP).ceil().clamp(1.0, 2000.0) as usize;
        for k in 0..=steps {
            let t = from + (to - from) * k as f64 / steps as f64;
            let p = (x(t), y(prop.speed_of(&s.velocity(t, prop.dims))));
            if k == 0 && s.t0 < start { d.move_to(p.0, p.1) } else { d.line_to(p.0, p.1) };
        }
    }
    d.line_to(x(last.time), y(0.0)).line_to(x(last.time).max(w), y(0.0));
}
