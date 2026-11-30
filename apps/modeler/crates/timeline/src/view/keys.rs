//! Keyframes: selecting (click, Shift/Ctrl, a marquee box), dragging in
//! time with snapping, the interpolation menu, deleting, and the keys of
//! the keyboard. The same code serves the lanes and the graph editor.

use super::{Drag, Event, GraphKind, Mode, TimelineView};
use crate::edit::Target;
use crate::model::{Interp, Timeline, Vector};
use renderfi::{Action, Error, Key, Ui, atoms};
use rf_widgets::Widgets;
use rf_widgets::tree::{self, screen_rect};

/// Keys snap to the playhead, markers and the work area within this many pixels.
const SNAP_PIXELS: f64 = 7.0;

/// The selected keys being dragged.
pub(super) struct KeyDrag {
    /// (track, property, key id, time and value when the drag began)
    keys: Vec<(usize, usize, u32, f64, Vector)>,
    /// The time of the grabbed key when the drag began.
    grab_time: f64,
    /// In the graph: the curve (track, property, value index) whose keys
    /// also move up and down.
    curve: Option<(usize, usize, usize)>,
}

/// A selection box being dragged.
pub(super) struct Marquee {
    /// Where the drag began (window pixels).
    from: (f32, f32),
    /// Keys that were selected before (Shift or Ctrl adds to them).
    base: Vec<(usize, usize, u32)>,
}

/// The key of an action: track, property, key index, and in the graph
/// the value index of its curve.
type KeyTarget = (usize, usize, usize, Option<usize>);

impl TimelineView {
    /// The key an action is for: a key node of a lane, or in the graph
    /// the key the press was on.
    fn key_target(&self, ui: &Ui, model: &Timeline, a: &Action) -> Option<KeyTarget> {
        if a.node == self.graph.area {
            let (curve, id) = self.graph.grab?;
            let c = self.graph.curves.get(curve)?;
            let i = model.tracks.get(c.track)?.properties.get(c.prop)?.key_by_id(id)?;
            // in the speed graph keys move in time only
            return Some((c.track, c.prop, i, (self.graph.kind == GraphKind::Value).then_some(c.dim)));
        }
        let row = &self.rows[self.row_at(ui, a.node)?];
        Some((row.track, row.prop?, row.keys.iter().position(|&k| k == a.node)?, None))
    }

    /// A button went down on a key. Left: select it (Shift or Ctrl: add or
    /// take away). Right: select it and open the interpolation menu.
    pub(super) fn key_press(&mut self, ui: &mut Ui, widgets: &mut Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        let Some((t, p, i, _)) = self.key_target(ui, model, a) else { return Ok(()) };
        let selected = model.tracks[t].properties[p].keys()[i].selected;
        let add = a.mods.shift || a.mods.ctrl;
        use renderfi::PointerButton::{Primary, Secondary};
        match a.button {
            Primary if add => model.tracks[t].properties[p].keys_mut()[i].selected = !selected,
            // a selected key keeps the selection: the drag moves all of it
            Primary | Secondary if selected => {}
            Primary | Secondary => {
                model.select_all_keys(false);
                model.tracks[t].properties[p].keys_mut()[i].selected = true;
            }
            _ => return Ok(()),
        }
        self.key_selection_changed(ui, model)?;
        if a.button == Secondary {
            widgets.open_context_menu(ui, self.n.menu, a.x, a.y)?;
        }
        Ok(())
    }

    /// A click without a drag on one of several selected keys selects only it.
    pub(super) fn key_click(&mut self, ui: &mut Ui, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        let Some((t, p, i, _)) = self.key_target(ui, model, a) else { return Ok(()) };
        if a.mods.shift || a.mods.ctrl || model.selected_keys() < 2 {
            return Ok(());
        }
        model.select_all_keys(false);
        model.tracks[t].properties[p].keys_mut()[i].selected = true;
        self.key_selection_changed(ui, model)
    }

    /// A click on the empty part of the lanes or the graph: select no key.
    pub(super) fn background_click(&mut self, ui: &mut Ui, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.mods.shift || a.mods.ctrl || !model.select_all_keys(false) {
            return Ok(());
        }
        self.key_selection_changed(ui, model)
    }

    fn key_selection_changed(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        self.event(Event::SelectionChanged);
        self.sync_key_selection(ui, model)
    }

    /// A whole frame near `frame`. With snapping on, the playhead, a
    /// marker or an end of the work area wins when it is a few pixels away.
    pub(super) fn snap_frame(&self, ui: &Ui, model: &Timeline, frame: f64) -> f64 {
        let mut best = (frame.round(), if self.snap { SNAP_PIXELS / self.pixels_per_frame(ui) } else { 0.0 });
        let points = [model.playhead, model.work_area.0, model.work_area.1].into_iter().chain(model.markers.iter().map(|m| m.time));
        for point in points {
            if (point - frame).abs() < best.1 {
                best = (point, (point - frame).abs());
            }
        }
        best.0
    }

    /// Dragging a key moves all selected keys in time. In the graph the
    /// keys of the grabbed curve also move in value.
    pub(super) fn key_drag(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            let Some((t, p, i, dim)) = self.key_target(ui, model, a) else { return Ok(()) };
            let keys: Vec<_> = model.properties().flat_map(|(t, p, prop)| prop.keys().iter().filter(|k| k.selected).map(move |k| (t, p, k.id(), k.time, k.value))).collect();
            let grab_time = model.tracks[t].properties[p].keys()[i].time;
            let mut targets: Vec<Target> = keys.iter().map(|k| Target::Property(k.0, k.1)).collect();
            targets.dedup();
            self.begin_edit(model, "timeline.undo.move-keyframes", &targets);
            self.drag = Some(Drag::Keys(KeyDrag { keys, grab_time, curve: dim.map(|d| (t, p, d)) }));
        }
        let Some(Drag::Keys(drag)) = self.drag.take() else { return Ok(()) };
        // how far, in frames and in value; Escape puts everything back
        let (mut frames, mut value) = (0.0, 0.0);
        if a.event != "drag-cancel" {
            let to = drag.grab_time + self.drag_frames(ui, a);
            frames = self.snap_frame(ui, model, to) - drag.grab_time;
            // every key stays inside the timeline
            let (first, last) = drag.keys.iter().fold((f64::MAX, f64::MIN), |r, k| (r.0.min(k.3), r.1.max(k.3)));
            frames = frames.clamp(model.start - first, (model.end - last).max(model.start - first));
            value = -(a.dy as f64) / self.view_rect(ui).height.max(1.0) as f64 * (self.graph.values.1 - self.graph.values.0);
        }
        let done = matches!(a.event, "drag-end" | "drag-cancel");
        let mut props: Vec<(usize, usize)> = Vec::new();
        for &(t, p, id, time, v) in &drag.keys {
            let prop = &mut model.tracks[t].properties[p];
            let (min, max) = (prop.min, prop.max);
            let Some(i) = prop.key_by_id(id) else { continue };
            let key = &mut prop.keys_mut()[i];
            key.time = time + frames;
            if let Some((ct, cp, d)) = drag.curve
                && (ct, cp) == (t, p)
            {
                key.value[d] = (v[d] + value).max(min).min(max);
            }
            if !props.contains(&(t, p)) {
                props.push((t, p));
            }
        }
        for &(t, p) in &props {
            let prop = &mut model.tracks[t].properties[p];
            // at the end a moved key replaces a key it landed on
            if done { prop.sort_and_merge_keys() } else { prop.sort_keys() }
        }
        if done {
            self.end_edit(model);
        } else {
            self.drag = Some(Drag::Keys(drag));
        }
        self.event(Event::KeysChanged);
        self.keys_changed(ui, widgets, model, &props)
    }

    /// Dragging on the empty part of the lanes or the graph: a box that
    /// selects the keys inside it.
    pub(super) fn marquee_drag(&mut self, ui: &mut Ui, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            let keep = a.mods.shift || a.mods.ctrl;
            let base = model.properties().flat_map(|(t, p, prop)| prop.keys().iter().filter(|k| keep && k.selected).map(move |k| (t, p, k.id()))).collect();
            self.drag = Some(Drag::Marquee(Marquee { from: (a.x - a.dx, a.y - a.dy), base }));
        }
        let Some(Drag::Marquee(m)) = &self.drag else { return Ok(()) };
        let view = self.view_rect(ui);
        // the box, inside the view
        let (x0, x1) = (m.from.0.min(a.x).max(view.x), m.from.0.max(a.x).min(view.x + view.width));
        let (y0, y1) = (m.from.1.min(a.y).max(view.y), m.from.1.max(a.y).min(view.y + view.height));
        // where each shown key is: the lanes or the curves
        let mut inside: Vec<(usize, usize, u32)> = m.base.clone();
        if self.mode == Mode::Graph {
            let (low, high) = self.graph.values;
            for c in &self.graph.curves {
                let prop = &model.tracks[c.track].properties[c.prop];
                for (i, k) in prop.keys().iter().enumerate() {
                    let x = self.x_of(view, k.time);
                    let y = view.y + ((high - self.graph.key_y(prop, i, c.dim)) / (high - low)) as f32 * view.height;
                    if x >= x0 && x <= x1 && y >= y0 && y <= y1 {
                        inside.push((c.track, c.prop, k.id()));
                    }
                }
            }
        } else {
            for row in &self.rows {
                let (Some(p), Some(lane)) = (row.prop, screen_rect(ui, row.lane)) else { continue };
                if lane.y + lane.height < y0 || lane.y > y1 {
                    continue;
                }
                for k in model.tracks[row.track].properties[p].keys() {
                    let x = self.x_of(view, k.time);
                    if x >= x0 && x <= x1 {
                        inside.push((row.track, p, k.id()));
                    }
                }
            }
        }
        for (t, track) in model.tracks.iter_mut().enumerate() {
            for (p, prop) in track.properties.iter_mut().enumerate() {
                for k in prop.keys_mut() {
                    k.selected = inside.contains(&(t, p, k.id()));
                }
            }
        }
        let box_ = self.n.marquee;
        if matches!(a.event, "drag-end" | "drag-cancel") {
            self.drag = None;
            tree::show(ui, box_, false)?;
        } else {
            ui.set(box_, atoms::LEFT, x0 - view.x)?;
            ui.set(box_, atoms::TOP, y0 - view.y)?;
            ui.set(box_, atoms::WIDTH, (x1 - x0).max(0.0))?;
            ui.set(box_, atoms::HEIGHT, (y1 - y0).max(0.0))?;
            tree::show(ui, box_, true)?;
        }
        self.key_selection_changed(ui, model)
    }

    /// Run `change` on every property with selected keys, then show the
    /// result. `label` names the change for undo.
    fn change_selected(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, label: &'static str, change: impl Fn(&mut crate::model::Property)) -> Result<(), Error> {
        let props: Vec<(usize, usize)> = model.properties().filter(|(_, _, p)| p.keys().iter().any(|k| k.selected)).map(|(t, p, _)| (t, p)).collect();
        if props.is_empty() {
            return Ok(());
        }
        let targets: Vec<Target> = props.iter().map(|&(t, p)| Target::Property(t, p)).collect();
        self.begin_edit(model, label, &targets);
        for &(t, p) in &props {
            change(&mut model.tracks[t].properties[p]);
        }
        self.end_edit(model);
        self.event(Event::KeysChanged);
        self.keys_changed(ui, widgets, model, &props)
    }

    /// An entry of the key menu (or its shortcut): `interp-linear`,
    /// `interp-ease`, `interp-ease-in`, `interp-ease-out`, `interp-hold`,
    /// `interp-auto`.
    pub(super) fn interp_command(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, name: &str) -> Result<(), Error> {
        let (interp_in, interp_out, label) = match name {
            "interp-linear" => (Some(Interp::Linear), Some(Interp::Linear), "timeline.undo.linear"),
            "interp-ease" => (Some(Interp::EasyEase), Some(Interp::EasyEase), "timeline.undo.easy-ease"),
            "interp-ease-in" => (Some(Interp::EasyEase), None, "timeline.undo.easy-ease-in"),
            "interp-ease-out" => (None, Some(Interp::EasyEase), "timeline.undo.easy-ease-out"),
            "interp-hold" => (None, Some(Interp::Hold), "timeline.undo.hold"),
            "interp-auto" => (Some(Interp::AutoBezier), Some(Interp::AutoBezier), "timeline.undo.auto-bezier"),
            _ => return Ok(()),
        };
        self.change_selected(ui, widgets, model, label, |prop| {
            prop.set_interp_selected(interp_in, interp_out);
        })
    }

    pub(super) fn delete_keys(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline) -> Result<(), Error> {
        self.change_selected(ui, widgets, model, "timeline.undo.delete-keyframes", |prop| {
            prop.remove_selected();
        })
    }

    /// A key pressed while the timeline has the focus.
    pub(super) fn keyboard(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        let Some(key) = &a.key else { return Ok(()) };
        let step = if a.mods.shift { 10.0 } else { 1.0 };
        let playhead = model.playhead;
        // the key before or after the playhead, over all shown properties
        let neighbour = |model: &Timeline, rows: &[super::rows::Row], next: bool| {
            let times = rows.iter().filter_map(|r| {
                let prop = &model.tracks[r.track].properties[r.prop?];
                if next { prop.next_key_time(playhead) } else { prop.prev_key_time(playhead) }
            });
            if next { times.reduce(f64::min) } else { times.reduce(f64::max) }
        };
        match key {
            Key::Delete | Key::Backspace => self.delete_keys(ui, widgets, model),
            // F9 as in After Effects: easy ease; Shift: in; Ctrl+Shift: out
            Key::F(9) if a.mods.ctrl && a.mods.shift => self.interp_command(ui, widgets, model, "interp-ease-out"),
            Key::F(9) if a.mods.shift => self.interp_command(ui, widgets, model, "interp-ease-in"),
            Key::F(9) => self.interp_command(ui, widgets, model, "interp-ease"),
            Key::Left | Key::PageUp => self.move_playhead(ui, widgets, model, playhead - step),
            Key::Right | Key::PageDown => self.move_playhead(ui, widgets, model, playhead + step),
            Key::Home => self.move_playhead(ui, widgets, model, model.start),
            Key::End => self.move_playhead(ui, widgets, model, model.end),
            Key::Char('j') | Key::Char('k') => match neighbour(model, &self.rows, *key == Key::Char('k')) {
                Some(frame) => self.move_playhead(ui, widgets, model, frame),
                None => Ok(()),
            },
            Key::Char('a') if a.mods.ctrl => {
                // every key of the shown properties
                for r in &self.rows {
                    if let Some(p) = r.prop {
                        model.tracks[r.track].properties[p].keys_mut().iter_mut().for_each(|k| k.selected = true);
                    }
                }
                self.key_selection_changed(ui, model)
            }
            Key::Char('=') | Key::Char('+') => self.zoom_by(ui, widgets, 0.7, playhead),
            Key::Char('-') => self.zoom_by(ui, widgets, 1.0 / 0.7, playhead),
            Key::Char('f') => {
                self.graph.fit = true;
                self.graph_sync(ui, model)
            }
            _ => Ok(()),
        }
    }
}
