//! The graph editor: the value curves of properties on a canvas, with
//! keys and bezier handles as nodes you can drag.
//!
//! Which curves show: the selected properties; without any, the animated
//! properties of the selected tracks; without those, every animated
//! property in the list.
//!
//! The keys and handles sit in the "world" box, placed in percent: time
//! like everywhere, value inside the range the world box stands for. Zoom
//! and pan move and size only the world box. The curves are drawn again
//! on the canvas, which is a repaint and no layout.

use super::{Drag, Event, Mode, TimelineView};
use crate::model::{Handle, Interp, Property, Timeline};
use renderfi::canvas::Drawing;
use renderfi::{Action, Color, Error, Length, NodeId, Ui, atoms};
use rf_widgets::Widgets;
use rf_widgets::tree::{self, find_class};

/// Room between two value lines of the grid, at least (pixels).
const GRID_ROOM: f64 = 44.0;

/// One curve: a value of a property.
pub(super) struct Curve {
    pub track: usize,
    pub prop: usize,
    /// Which value of the property (x, y, ...).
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

/// The node at the end of a bezier handle.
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
    /// The handle when the drag began.
    from: Handle,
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
}

/// Does this side of a key have a handle to show?
fn has_handle(interp: Interp) -> bool {
    matches!(interp, Interp::Bezier | Interp::EasyEase | Interp::AutoBezier)
}

/// A round number near `raw` and not below it: 1, 2 or 5 times a power of ten.
fn nice_step(raw: f64) -> f64 {
    let power = 10f64.powf(raw.max(1e-9).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * power).find(|s| *s >= raw).unwrap_or(10.0 * power)
}

impl TimelineView {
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
            let dims = model.tracks[track].properties[prop].dims;
            for dim in 0..dims {
                // x, y, z are red, green, blue; single values take the other colors in turn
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
                ui.set(node, atoms::TOP, Length::percent(self.graph.percent(key.value[c.dim])))?;
                ui.set(node, atoms::BORDER_COLOR, Color(colors.curves[c.color]))?;
                ui.set(node, atoms::CHECKED, key.selected)?;
                // a selected key shows its handles
                for out in [false, true] {
                    let side = if out { key.interp_out } else { key.interp_in };
                    let Some(handle) = prop.handle(i, out).filter(|_| key.selected && has_handle(side)) else { continue };
                    if h == handles.len() {
                        handles.push(GraphHandle { node: ui.add(Some(world), "tl-graph-handle", "")?, curve: ci, id: key.id(), out });
                    }
                    let node = handles[h].node;
                    handles[h] = GraphHandle { node, curve: ci, id: key.id(), out };
                    h += 1;
                    ui.set(node, atoms::LEFT, Length::percent(self.percent(key.time + handle.dt)))?;
                    ui.set(node, atoms::TOP, Length::percent(self.graph.percent(key.value[c.dim] + handle.dv[c.dim])))?;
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
        let ranges = self.graph.curves.iter().filter_map(|c| model.tracks[c.track].properties[c.prop].value_range(c.dim));
        let (low, high) = ranges.fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v.0), r.1.max(v.1)));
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

    /// Dragging the end of a handle shapes the curve. The side becomes a
    /// bezier with its own handle.
    pub(super) fn handle_drag(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            let Some(h) = self.graph.handles.iter().find(|h| h.node == a.node) else { return Ok(()) };
            let Some(c) = self.graph.curves.get(h.curve) else { return Ok(()) };
            let prop = &mut model.tracks[c.track].properties[c.prop];
            let Some(i) = prop.key_by_id(h.id) else { return Ok(()) };
            // keeps the shape: the handle it had becomes its own
            if h.out { prop.set_interp(i, None, Some(Interp::Bezier)) } else { prop.set_interp(i, Some(Interp::Bezier), None) }
            let key = &prop.keys()[i];
            let from = if h.out { key.handle_out } else { key.handle_in };
            self.drag = Some(Drag::Handle(HandleDrag { track: c.track, prop: c.prop, dim: c.dim, id: h.id, out: h.out, from }));
        }
        let Some(Drag::Handle(d)) = &self.drag else { return Ok(()) };
        let (track, prop_index, dim, id, out, from) = (d.track, d.prop, d.dim, d.id, d.out, d.from);
        if matches!(a.event, "drag-end" | "drag-cancel") {
            self.drag = None;
        }
        let mut handle = from;
        if a.event != "drag-cancel" {
            let view = self.view_rect(ui);
            handle.dt += a.dx as f64 / self.pixels_per_frame(ui);
            handle.dv[dim] -= a.dy as f64 / view.height.max(1.0) as f64 * (self.graph.values.1 - self.graph.values.0);
        }
        // an out handle points forward in time, an in handle back
        handle.dt = if out { handle.dt.max(0.0) } else { handle.dt.min(0.0) };
        let prop = &mut model.tracks[track].properties[prop_index];
        let Some(i) = prop.key_by_id(id) else { return Ok(()) };
        let key = &mut prop.keys_mut()[i];
        if out {
            key.handle_out = handle;
        } else {
            key.handle_in = handle;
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
            let keys = prop.keys();
            let (Some(first), Some(last)) = (keys.first(), keys.last()) else { continue };
            // flat before the first key and after the last one
            d.move_to(x(first.time).min(0.0), y(first.value[c.dim])).line_to(x(first.time), y(first.value[c.dim]));
            for i in 0..keys.len() - 1 {
                let Some(s) = prop.segment(i) else { continue };
                let (v0, v1) = (s.v0[c.dim], s.v1[c.dim]);
                if s.t1 < start || s.t0 > end {
                    // out of view: only go to its end
                    d.move_to(x(s.t1), y(v1));
                } else if s.hold {
                    d.line_to(x(s.t1), y(v0)).line_to(x(s.t1), y(v1));
                } else {
                    d.cubic_to(x(s.t0 + s.out.dt), y(v0 + s.out.dv[c.dim]), x(s.t1 + s.inn.dt), y(v1 + s.inn.dv[c.dim]), x(s.t1), y(v1));
                }
            }
            d.line_to(x(last.time).max(w), y(last.value[c.dim]));
            d.stroke(colors.curves[c.color], 1.6);
        }
        // the lines from selected keys to their handles
        let mut any = false;
        for handle in &self.graph.handles {
            let Some(c) = self.graph.curves.get(handle.curve) else { continue };
            let prop = &model.tracks[c.track].properties[c.prop];
            let Some(i) = prop.key_by_id(handle.id) else { continue };
            let (Some(off), key) = (prop.handle(i, handle.out), &prop.keys()[i]) else { continue };
            d.move_to(x(key.time), y(key.value[c.dim])).line_to(x(key.time + off.dt), y(key.value[c.dim] + off.dv[c.dim]));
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
