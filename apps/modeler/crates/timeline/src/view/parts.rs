//! The timeline's parts for tools (the inspector, `rf-inspect`, tests).
//!
//! The timeline is a *part host* (see `renderfi::regions`): it is made of
//! nodes, but a node says nothing about the keyframe it shows. When a tool
//! asks, [`TimelineView::frame`] describes what is in view with the model
//! at hand: the ruler, the playhead, the work area, the markers, each
//! layer with its bar, waveform, film strip and property lanes, the keys
//! in view, and in the graph editor the curves with their keys and
//! handles. The left side of a layer's row (switches, name, mode, track
//! matte, parent) is made of real nodes: each one is a part that holds
//! its node, so tools show the node under the layer and a pick on it
//! gets the node. Changes from tools are made like the user's (with an
//! [`Event::Edit`] for undo). Nothing of this runs while no tool asks.

use super::{Event, TimelineView};
use crate::edit::Target;
use crate::model::{BlendMode, Interp, Timeline, Track, TrackKind};
use renderfi::{Error, InspectBuilder, NodeId, RegionEdit, Ui, Value};
use rf_widgets::Widgets;
use rf_widgets::tree::{find_class, screen_rect};

/// The ease words of a key side, as tools name them.
pub(super) const EASES: [&str; 5] = ["linear", "bezier", "easy-ease", "hold", "auto-bezier"];

fn ease_word(i: Interp) -> &'static str {
    EASES[Interp::ALL.iter().position(|&k| k == i).unwrap_or(0)]
}

/// The undo label of a change of ease.
fn ease_label(i: Interp) -> &'static str {
    match i {
        Interp::Linear => "timeline.undo.linear",
        Interp::EasyEase => "timeline.undo.easy-ease",
        Interp::Hold => "timeline.undo.hold",
        Interp::AutoBezier => "timeline.undo.auto-bezier",
        Interp::Bezier => "timeline.undo.change-handle",
    }
}

/// The left side of the row of layer `ti` (`left`): each switch, the label
/// color, the number, the twirl, the type icon, the name, and for a layer
/// the mode, preserve transparency, the track matte, the pick whip and the
/// parent. Each is a part that holds its real node.
fn describe_head(ui: &Ui, left: NodeId, model: &Timeline, ti: usize, b: &mut InspectBuilder) {
    let track = &model.tracks[ti];
    let layer = matches!(track.kind, TrackKind::Layer(_));
    // begin a part for the node of class `class` in the row (false: no such node)
    let begin = |b: &mut InspectBuilder, kind: &str, id: &str, class: &str| {
        let Some(node) = find_class(ui, left, class) else { return false };
        b.begin(kind, id, screen_rect(ui, node).unwrap_or_default());
        b.node(node);
        true
    };
    let switches = [("visible", track.visible), ("audible", track.audible), ("solo", track.solo), ("locked", track.locked)];
    for (name, on) in switches.into_iter().chain(layer.then_some(("shy", track.shy))) {
        if begin(b, "switch", name, &format!("tl-{name}")) {
            b.edit("on", on);
            b.end();
        }
    }
    if begin(b, "label", "", "tl-label") {
        b.prop("color", Value::Color(track.label));
        b.end();
    }
    if begin(b, "number", "", "tl-num") {
        b.prop("index", ti as i64 + 1);
        b.end();
    }
    if begin(b, "twirl", "", "tl-twirl") {
        b.prop("open", track.expanded);
        b.end();
    }
    if begin(b, "icon", "", "tl-type") {
        b.end();
    }
    if begin(b, "name", "", "tl-name") {
        b.label(&track.name);
        b.prop("text", track.name.as_str());
        b.end();
    }
    if !layer {
        if begin(b, "meter", "", "tl-meter") {
            b.end();
        }
        return;
    }
    if begin(b, "mode", "", "tl-mode") {
        let names: Vec<&str> = BlendMode::ALL.iter().map(|m| m.name()).collect();
        b.choice("mode", track.mode.name(), &names, false);
        b.end();
    }
    if begin(b, "preserve-transparency", "", "tl-t") {
        b.prop("on", track.preserve_transparency);
        b.end();
    }
    // the layer another one points at: "3. Name", or "" for none
    let other = |i: Option<usize>| i.and_then(|i| model.tracks.get(i).map(|t: &Track| format!("{}. {}", i + 1, t.name))).unwrap_or_default();
    if begin(b, "track-matte", "", "tl-matte") {
        b.prop("layer", other(track.matte).as_str());
        b.end();
    }
    if begin(b, "pick-whip", "", "tl-whip") {
        b.end();
    }
    if begin(b, "parent", "", "tl-parent") {
        b.prop("layer", other(track.parent).as_str());
        b.end();
    }
}

/// The name of value `d` of a property with `dims` values: `value`, or
/// `value.x`, `value.y`...
pub(super) fn value_name(dims: usize, d: usize) -> String {
    if dims == 1 { "value".into() } else { format!("value.{}", ["x", "y", "z", "w"].get(d).copied().unwrap_or("v")) }
}

/// The value index a property name of a key names.
fn value_index(dims: usize, name: &str) -> Option<usize> {
    (0..dims).find(|&d| value_name(dims, d) == name)
}

impl TimelineView {
    /// Give a tool the parts and take its changes. Called by `frame`:
    /// two cheap tests while no tool asks.
    pub(super) fn parts_frame(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline) -> bool {
        let root = self.n.root;
        let edits = ui.take_region_edits(root);
        let mut changed = false;
        for e in edits {
            // (a change that cannot be made is dropped: the tool sees the parts as they are)
            changed |= self.part_edit(ui, widgets, model, &e).is_ok();
        }
        if ui.regions_wanted(root) {
            ui.put_regions(root, |ui, b| self.describe(ui, model, b));
        }
        changed
    }

    /// Every part in view.
    fn describe(&self, ui: &Ui, model: &Timeline, b: &mut InspectBuilder) {
        let rect = |n| screen_rect(ui, n).unwrap_or_default();
        let view = self.view_rect(ui);
        let (first, last) = self.axis.view();
        // the ruler, the playhead, the work area, the markers
        b.begin("ruler", "", rect(self.n.ruler));
        b.prop("start", model.start);
        b.prop("end", model.end);
        b.prop("fps", model.fps);
        b.prop("view-start", first);
        b.prop("view-end", last);
        b.vars(&["--tl-header", "--tl-line", "--rf-fg", "--rf-muted"]);
        b.end();
        b.begin("playhead", "", rect(self.n.playhead));
        b.edit("frame", model.playhead);
        b.prop("timecode", model.timecode(model.playhead));
        b.vars(&["--tl-accent"]);
        b.end();
        b.begin("work-area", "", rect(self.n.work));
        b.edit("start", model.work_area.0);
        b.edit("end", model.work_area.1);
        b.vars(&["--tl-work"]);
        b.end();
        for (i, (m, &node)) in model.markers.iter().zip(&self.n.markers).enumerate() {
            b.begin("marker", i, rect(node));
            b.label(&m.name);
            b.edit("time", m.time);
            b.prop("color", Value::Color(m.color));
            b.end();
        }
        // the layers, in list order, with their lanes and keys
        for (r, row) in self.rows.iter().enumerate() {
            if row.prop.is_some() {
                continue;
            }
            let ti = row.track;
            let track = &model.tracks[ti];
            b.begin("layer", ti, rect(row.left));
            b.label(&track.name);
            b.selected(track.selected);
            b.prop("index", ti as i64 + 1);
            b.prop("kind", match &track.kind {
                TrackKind::Layer(_) => "layer",
                TrackKind::Video(_) => "video",
                TrackKind::Audio(_) => "audio",
            });
            b.edit("start", track.start);
            b.prop("end", track.end);
            for (name, on) in [("visible", track.visible), ("audible", track.audible), ("solo", track.solo), ("locked", track.locked), ("shy", track.shy)] {
                b.edit(name, on);
            }
            b.prop("expanded", track.expanded);
            b.vars(&["--tl-row", "--tl-row-selected"]);
            describe_head(ui, row.left, model, ti, b);
            if let Some(bar) = row.bar {
                b.begin("bar", "", rect(bar));
                b.prop("start", track.start);
                b.prop("end", track.end);
                b.vars(&["--tl-accent"]);
                b.end();
            }
            if let Some(wave) = &row.wave {
                b.begin("waveform", "", rect(wave.canvas));
                if let Some(a) = track.audio() {
                    b.prop("seconds", a.seconds());
                    b.prop("sample-rate", a.sample_rate);
                }
                b.end();
            }
            if let (Some(film), TrackKind::Video(v)) = (&row.film, &track.kind) {
                b.begin("film-strip", "", rect(film.strip));
                b.prop("pictures", v.thumbnails.len() as i64);
                b.end();
            }
            for (k, &node) in row.markers.iter().enumerate() {
                if let Some(m) = track.markers.get(k) {
                    b.begin("marker", k, rect(node));
                    b.label(&m.name);
                    b.prop("time", m.time);
                    b.end();
                }
            }
            // the lanes of the open layer: the rows after it with a property
            for lane in self.rows[r + 1..].iter().take_while(|l| l.track == ti && l.prop.is_some()) {
                let pi = lane.prop.unwrap_or(0);
                let prop = &track.properties[pi];
                b.begin("lane", pi, rect(lane.lane));
                b.label(&prop.name);
                b.selected(prop.selected);
                b.prop("layer", ti as i64);
                b.prop("property", prop.name.as_str());
                b.prop("keys", prop.keys().len() as i64);
                let now = prop.evaluate(model.playhead);
                for (d, v) in now.iter().enumerate().take(prop.dims) {
                    b.prop(&value_name(prop.dims, d), *v);
                }
                b.vars(&["--tl-lane", "--tl-lane-prop", "--tl-lane-selected"]);
                for (key, &node) in prop.keys().iter().zip(&lane.keys) {
                    if key.time < first || key.time > last {
                        continue;
                    }
                    b.begin("key", key.id(), rect(node));
                    b.selected(key.selected);
                    b.prop("layer", ti as i64);
                    b.prop("property", prop.name.as_str());
                    b.edit("time", key.time);
                    for (d, v) in key.value.iter().enumerate().take(prop.dims) {
                        b.edit(&value_name(prop.dims, d), *v);
                    }
                    b.choice("ease-in", ease_word(key.interp_in), &EASES, true);
                    b.choice("ease-out", ease_word(key.interp_out), &EASES, true);
                    b.vars(&["--tl-key", "--tl-key-selected", "--tl-key-picked"]);
                    b.end();
                }
                b.end();
            }
            b.end();
        }
        if self.mode == super::Mode::Graph {
            self.describe_graph(ui, model, view, b);
        }
    }

    /// A change a tool asked for, made as the user's: one undo step.
    ///
    /// A layer's switch changes as `layer:N` with the switch's name, or as
    /// its own part `layer:N/switch:NAME` with `on`.
    fn part_edit(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, e: &RegionEdit) -> Result<(), Error> {
        let num = || e.value.as_f32().map(f64::from).ok_or(Error::InvalidArgument("a number is needed"));
        match (e.path.kind(), e.name.as_str()) {
            ("playhead", "frame") => return self.move_playhead(ui, widgets, model, num()?),
            ("work-area", side @ ("start" | "end")) => {
                self.begin_edit(model, "timeline.undo.work-area", &[Target::Timeline]);
                let v = model.clamp(num()?);
                let (a, z) = model.work_area;
                model.work_area = if side == "start" { (v.min(z), z) } else { (a, v.max(a)) };
                self.end_edit(model);
                self.events.push(Event::WorkAreaChanged);
            }
            ("marker", "time") if e.path.id("layer").is_none() => {
                let i = e.path.index("marker").filter(|&i| i < model.markers.len()).ok_or(Error::InvalidArgument("no such marker"))?;
                self.begin_edit(model, "timeline.undo.move-marker", &[Target::Timeline]);
                model.markers[i].time = model.clamp(num()?);
                self.end_edit(model);
                self.events.push(Event::MarkersChanged);
            }
            (kind @ ("layer" | "switch"), name) => {
                let ti = e.path.index("layer").filter(|&t| t < model.tracks.len()).ok_or(Error::InvalidArgument("no such layer"))?;
                let name = match (kind, name) {
                    ("switch", "on") => e.path.id("switch").unwrap_or(""),
                    ("switch", _) => return Err(Error::InvalidArgument("a switch has only 'on'")),
                    _ => name,
                };
                if name == "start" {
                    self.begin_edit(model, "timeline.undo.move-layer", &[Target::Track(ti)]);
                    let by = num()? - model.tracks[ti].start;
                    model.tracks[ti].shift(by);
                } else {
                    let on = e.value == Value::Bool(true);
                    let (label, _) = super::rows::switch_flag(&mut model.tracks[ti], name).ok_or(Error::InvalidArgument("not a switch"))?;
                    self.begin_edit(model, label, &[Target::Track(ti)]);
                    if let Some((_, flag)) = super::rows::switch_flag(&mut model.tracks[ti], name) {
                        *flag = on;
                    }
                }
                self.end_edit(model);
                self.events.push(Event::TrackChanged(ti));
            }
            ("key", name) => {
                let (ti, pi) = (e.path.index("layer").ok_or(Error::InvalidArgument("no layer"))?, e.path.index("lane").ok_or(Error::InvalidArgument("no lane"))?);
                let id: u32 = e.path.id("key").and_then(|k| k.parse().ok()).ok_or(Error::InvalidArgument("no key"))?;
                let prop = model.tracks.get(ti).and_then(|t| t.properties.get(pi)).ok_or(Error::InvalidArgument("no such lane"))?;
                let k = prop.key_by_id(id).ok_or(Error::InvalidArgument("no such key"))?;
                let dims = prop.dims;
                let label = match name {
                    "time" => "timeline.undo.move-keyframes",
                    "ease-in" | "ease-out" => {
                        let word = e.value.as_str().unwrap_or("");
                        ease_label(Interp::ALL[EASES.iter().position(|w| *w == word).ok_or(Error::InvalidArgument("not an ease"))?])
                    }
                    _ if value_index(dims, name).is_some() => "timeline.undo.change-value",
                    _ => return Err(Error::InvalidArgument("the key has no such property")),
                };
                self.begin_edit(model, label, &[Target::Property(ti, pi)]);
                let prop = &mut model.tracks[ti].properties[pi];
                match name {
                    "time" => {
                        let to = num()?;
                        // (keys stay one per frame: a key already there is replaced)
                        prop.keys_mut()[k].time = to;
                        prop.sort_and_merge_keys();
                    }
                    "ease-in" | "ease-out" => {
                        let word = e.value.as_str().unwrap_or("");
                        let interp = Interp::ALL[EASES.iter().position(|w| *w == word).unwrap_or(0)];
                        let key = &mut prop.keys_mut()[k];
                        if name == "ease-in" { key.interp_in = interp } else { key.interp_out = interp }
                    }
                    _ => {
                        let d = value_index(dims, name).unwrap_or(0);
                        prop.keys_mut()[k].value[d] = num()?;
                    }
                }
                self.end_edit(model);
                self.events.push(Event::KeysChanged);
            }
            _ => return Err(Error::InvalidArgument("the timeline does not change this")),
        }
        self.sync(ui, widgets, model)
    }
}
