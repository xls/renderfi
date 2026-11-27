//! The rows: the layer list on the left, and for each row a lane on the
//! right with its bar, clip or keyframes.
//!
//! All rows are made again when the list changes (a layer opens, the
//! search text changes). Everything else (keys, values, switches) is
//! updated in place.

use super::clips::{Film, Wave};
use super::{Drag, Event, TimelineView};
use crate::edit::Target;
use crate::icons::key_icon;
use crate::model::{BlendMode, LayerKind, Property, Timeline, Track, TrackKind, Vector};
use renderfi::{Action, Color, Error, Length, NodeId, Ui, atoms};
use rf_widgets::tree::{self, find_class};
use rf_widgets::{Widgets, check, number, select};

/// Row heights. The left row and its lane get the same one.
const LAYER_HEIGHT: f32 = 24.0;
const PROPERTY_HEIGHT: f32 = 22.0;
const AUDIO_HEIGHT: f32 = 62.0;
const VIDEO_HEIGHT: f32 = 82.0;
/// The line between two rows (the `gap` of the row lists in timeline.css).
const ROW_GAP: f32 = 1.0;

/// One row: a track, or a property of an open track.
pub(super) struct Row {
    pub track: usize,
    pub prop: Option<usize>,
    pub left: NodeId,
    pub lane: NodeId,
    /// Property rows: the key nodes, in key order.
    pub keys: Vec<NodeId>,
    /// Property rows: one number field per value.
    pub fields: Vec<NodeId>,
    /// Property rows: the key navigator's diamond, the stopwatch, the graph button.
    pub buttons: Option<[NodeId; 3]>,
    /// Track rows: the layer bar or the clip.
    pub bar: Option<NodeId>,
    /// The line from a connected clip up to the main clip.
    pub stem: Option<NodeId>,
    /// Clip rows: the title bar (its text stays in view).
    pub title: Option<NodeId>,
    /// Clip rows: the flags of the track's markers.
    pub markers: Vec<NodeId>,
    pub wave: Option<Wave>,
    pub film: Option<Film>,
    /// Clip rows: the level meter's bar.
    pub meter: Option<NodeId>,
}

const TRACK_HEAD: &str = r#"<box class="tl-row tl-track" on-click="timeline:row">
  <box class="tl-switches">
    <svg class="tl-switch tl-visible" src="tl-eye" on-click="timeline:visible" label="Visible"/>
    <svg class="tl-switch tl-audible" src="tl-audio" on-click="timeline:audible" label="Audible"/>
    <svg class="tl-switch tl-solo" src="tl-solo" on-click="timeline:solo" label="Solo"/>
    <svg class="tl-switch tl-locked" src="tl-lock" on-click="timeline:locked" label="Locked"/>
  </box>
  <box class="tl-label"/>
  <text class="tl-num"/>
  <svg class="tl-twirl" src="tl-twirl" on-click="timeline:twirl" label="Open"/>
  <svg class="tl-type"/>
  <box class="tl-name"><text/></box>"#;

const LAYER_TAIL: &str = r#"
  <svg class="tl-switch tl-shy" src="tl-shy" on-click="timeline:shy" label="Shy"/>
  <select class="tl-mode" on-change="timeline:mode" label="Mode"/>
  <checkbox class="tl-t" on-change="timeline:transparency" label="Preserve transparency"/>
  <select class="tl-matte" on-change="timeline:matte" label="Track matte"/>
  <svg class="tl-whip" src="tl-whip" on-drag="timeline:whip" label="Pick whip: drag onto a layer to make it the parent"/>
  <select class="tl-parent" on-change="timeline:parent" label="Parent"/>
</box>"#;

const CLIP_TAIL: &str = r#"
  <box class="tl-shy"/>
  <box class="tl-mode tl-meter"><box class="tl-meter-fill"/></box>
  <box class="tl-t"/><box class="tl-matte"/><box class="tl-whip"/><box class="tl-parent"/>
</box>"#;

const PROPERTY_ROW: &str = r#"<box class="tl-row tl-prop" on-click="timeline:row">
  <box class="tl-switches tl-key-nav">
    <svg class="tl-nav-arrow" src="tl-prev" on-click="timeline:prev-key" label="Previous keyframe"/>
    <svg class="tl-nav-key" src="tl-nav-key" on-click="timeline:add-key" label="Add or remove a keyframe"/>
    <svg class="tl-nav-arrow" src="tl-next" on-click="timeline:next-key" label="Next keyframe"/>
  </box>
  <svg class="tl-stopwatch" src="tl-stopwatch" on-click="timeline:stopwatch" label="Animate"/>
  <svg class="tl-graph-btn" src="tl-graph" on-click="timeline:graph-prop" label="Show in the graph editor"/>
  <box class="tl-name"><text/></box>
  <box class="tl-values"/>
</box>"#;

fn row_height(track: &Track, prop: bool) -> f32 {
    match (&track.kind, prop) {
        (_, true) => PROPERTY_HEIGHT,
        (TrackKind::Layer(_), _) => LAYER_HEIGHT,
        (TrackKind::Audio(_), _) => AUDIO_HEIGHT,
        (TrackKind::Video(_), _) => VIDEO_HEIGHT,
    }
}

fn type_icon(kind: &TrackKind) -> &'static str {
    match kind {
        TrackKind::Layer(LayerKind::Text) => "tl-type-text",
        TrackKind::Layer(LayerKind::Shape) => "tl-type-shape",
        TrackKind::Layer(LayerKind::Solid) => "tl-type-solid",
        TrackKind::Layer(LayerKind::Null) => "tl-type-null",
        TrackKind::Layer(LayerKind::Camera) => "tl-type-camera",
        TrackKind::Layer(LayerKind::Footage) | TrackKind::Video(_) => "tl-type-footage",
        TrackKind::Audio(_) => "tl-type-audio",
    }
}

/// `color` with its red, green and blue moved towards black (`f` < 0) or
/// white (`f` > 0) by that part.
pub(super) fn tone(color: u32, f: f32) -> u32 {
    let ch = |shift: u32| {
        let c = (color >> shift & 0xFF) as f32;
        let to = if f < 0.0 { 0.0 } else { 255.0 };
        ((c + (to - c) * f.abs()).round() as u32).min(255) << shift
    };
    color & 0xFF00_0000 | ch(16) | ch(8) | ch(0)
}

fn part(ui: &Ui, root: NodeId, class: &str) -> Result<NodeId, Error> {
    find_class(ui, root, class).ok_or(Error::InvalidHandle)
}

fn add_option(ui: &mut Ui, select: NodeId, value: &str, text: &str) -> Result<(), Error> {
    let option = tree::add(ui, select, usize::MAX, "option", "")?;
    ui.set(option, "value", value)?;
    ui.set(option, atoms::TEXT, text)
}

impl TimelineView {
    /// Make the rows again: one per shown track, and one per property of
    /// an open track.
    pub(super) fn rebuild_rows(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline) -> Result<(), Error> {
        for list in [self.n.names, self.n.lane_col] {
            for c in tree::children(ui, list).to_vec() {
                ui.destroy(c)?;
            }
        }
        self.rows.clear();
        self.row_of.clear();
        self.register_images(ui, model);
        // the main clip: connected clips draw a line up to it
        let main = model.tracks.iter().position(|t| matches!(t.kind, TrackKind::Video(_)));
        let mut main_bottom = None;
        let mut y = 0.0;
        for (ti, track) in model.tracks.iter().enumerate() {
            let shy = model.hide_shy && track.shy;
            if shy || (!self.filter.is_empty() && !track.name.to_lowercase().contains(&self.filter)) {
                continue;
            }
            let stem = main_bottom.filter(|_| track.connected).map(|bottom: f32| y - bottom);
            self.add_track_row(ui, widgets, model, ti, stem)?;
            y += row_height(track, false) + ROW_GAP;
            if Some(ti) == main {
                // the line ends at the bottom of the main clip (2 px above the lane's bottom)
                main_bottom = Some(y - ROW_GAP - 3.0);
            }
            if track.expanded {
                for pi in 0..track.properties.len() {
                    self.add_property_row(ui, widgets, model, ti, pi)?;
                    y += PROPERTY_HEIGHT + ROW_GAP;
                }
            }
        }
        for (i, row) in self.rows.iter().enumerate() {
            self.row_of.insert(row.left, i);
            self.row_of.insert(row.lane, i);
        }
        for r in 0..self.rows.len() {
            self.sync_keys(ui, model, r)?;
        }
        self.sync_row_states(ui, model)?;
        self.sync_values(ui, widgets, model)
    }

    /// The row a node is in.
    pub(super) fn row_at(&self, ui: &Ui, node: NodeId) -> Option<usize> {
        tree::ancestors(ui, node).find_map(|n| self.row_of.get(&n).copied())
    }

    fn new_row(&mut self, ui: &mut Ui, track: usize, prop: Option<usize>, left: NodeId, lane_class: &str, height: f32) -> Result<Row, Error> {
        ui.append_child(self.n.names, left)?;
        let lane = tree::add(ui, self.n.lane_col, usize::MAX, "box", lane_class)?;
        for n in [left, lane] {
            ui.set(n, atoms::HEIGHT, height)?;
        }
        Ok(Row { track, prop, left, lane, keys: Vec::new(), fields: Vec::new(), buttons: None, bar: None, title: None, stem: None, markers: Vec::new(), wave: None, film: None, meter: None })
    }

    fn add_track_row(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline, ti: usize, stem: Option<f32>) -> Result<(), Error> {
        let track = &model.tracks[ti];
        let layer = matches!(track.kind, TrackKind::Layer(_));
        let markup = format!("{TRACK_HEAD}{}", if layer { LAYER_TAIL } else { CLIP_TAIL });
        let left = ui.load_markup(&markup).map_err(|_| Error::InvalidArgument("timeline row markup"))?;
        let mut row = self.new_row(ui, ti, None, left, "tl-lane tl-track", row_height(track, false))?;
        // the left side
        for (class, on) in [("tl-visible", track.visible), ("tl-audible", track.audible), ("tl-solo", track.solo), ("tl-locked", track.locked)] {
            ui.set(part(ui, left, class)?, atoms::CHECKED, on)?;
        }
        ui.set(part(ui, left, "tl-label")?, atoms::BACKGROUND_COLOR, Color(track.label))?;
        ui.set(part(ui, left, "tl-num")?, atoms::TEXT, (ti + 1).to_string())?;
        let twirl = part(ui, left, "tl-twirl")?;
        ui.set(twirl, atoms::SRC, if track.expanded { "tl-twirl-open" } else { "tl-twirl" })?;
        ui.set_class(twirl, "tl-empty", track.properties.is_empty())?;
        ui.set(part(ui, left, "tl-type")?, atoms::SRC, type_icon(&track.kind))?;
        ui.set(tree::part(ui, part(ui, left, "tl-name")?, 0)?, atoms::TEXT, track.name.as_str())?;
        if layer {
            ui.set(part(ui, left, "tl-shy")?, atoms::CHECKED, track.shy)?;
            let mode = part(ui, left, "tl-mode")?;
            for m in BlendMode::ALL {
                add_option(ui, mode, m.name(), m.name())?;
            }
            ui.set(mode, self.a.value, track.mode.name())?;
            let (matte, parent) = (part(ui, left, "tl-matte")?, part(ui, left, "tl-parent")?);
            add_option(ui, matte, "", "No Matte")?;
            add_option(ui, parent, "", "None")?;
            for (oi, other) in model.tracks.iter().enumerate().filter(|(oi, o)| *oi != ti && matches!(o.kind, TrackKind::Layer(_))) {
                let (value, text) = (oi.to_string(), format!("{}. {}", oi + 1, other.name));
                add_option(ui, matte, &value, &text)?;
                add_option(ui, parent, &value, &text)?;
            }
            let index = |i: Option<usize>| i.map(|i| i.to_string()).unwrap_or_default();
            ui.set(matte, self.a.value, index(track.matte))?;
            ui.set(parent, self.a.value, index(track.parent))?;
            let t = part(ui, left, "tl-t")?;
            ui.set(t, atoms::CHECKED, track.preserve_transparency)?;
            for n in [mode, matte, parent, t] {
                widgets.sync(ui, n)?;
            }
        } else {
            row.meter = Some(part(ui, left, "tl-meter-fill")?);
        }
        // the lane: a bar, or a clip
        let lane = row.lane;
        let bar = tree::add(ui, lane, usize::MAX, "box", if layer { "tl-bar" } else { "tl-clip" })?;
        ui.set(bar, atoms::ON_CLICK, "timeline:row")?;
        ui.set(bar, atoms::ON_DRAG, "timeline:bar")?;
        if layer {
            ui.set(bar, atoms::BACKGROUND_COLOR, Color(tone(track.label, 0.08)))?;
            ui.set(bar, atoms::BACKGROUND_GRADIENT_TO, Color(tone(track.label, -0.08)))?;
        } else {
            // a title bar in the label color, a darker body, a lighter waveform
            ui.set(bar, atoms::BACKGROUND_COLOR, Color(tone(track.label, -0.5)))?;
            ui.set(bar, atoms::BORDER_COLOR, Color(tone(track.label, 0.12)))?;
            let title = tree::add(ui, bar, usize::MAX, "box", "tl-clip-title")?;
            ui.set(title, atoms::BACKGROUND_COLOR, Color(track.label))?;
            tree::icon(ui, title, 0, type_icon(&track.kind), "")?;
            let name = tree::add(ui, title, usize::MAX, "text", "")?;
            ui.set(name, atoms::TEXT, track.name.as_str())?;
            row.title = Some(title);
            if let TrackKind::Video(_) = track.kind {
                row.film = Some(Film::new(tree::add(ui, bar, usize::MAX, "box", "tl-film")?));
            }
            if track.audio().is_some() {
                let canvas = tree::add(ui, bar, usize::MAX, "canvas", if row.film.is_some() { "tl-wave tl-small" } else { "tl-wave" })?;
                let name = format!("tl{}-wave{ti}", self.id);
                ui.set(canvas, atoms::SRC, name.as_str())?;
                ui.set(canvas, atoms::COLOR, Color(tone(track.label, 0.45)))?;
                row.wave = Some(Wave::new(canvas, name));
            }
            if let Some(height) = stem.filter(|h| *h > 0.0) {
                let stem = tree::add(ui, lane, usize::MAX, "box", "tl-stem")?;
                ui.set(stem, atoms::TOP, -height)?;
                ui.set(stem, atoms::HEIGHT, height + 3.0)?;
                row.stem = Some(stem);
            }
            for m in &track.markers {
                let flag = tree::add(ui, lane, usize::MAX, "svg", "tl-clip-marker")?;
                ui.set(flag, atoms::SRC, "tl-marker")?;
                ui.set(flag, atoms::COLOR, Color(m.color))?;
                row.markers.push(flag);
            }
        }
        row.bar = Some(bar);
        self.rows.push(row);
        self.place_track(ui, model, self.rows.len() - 1)
    }

    /// Put the bar or clip of a track row at its time (also its line and markers).
    pub(super) fn place_track(&mut self, ui: &mut Ui, model: &Timeline, r: usize) -> Result<(), Error> {
        let row = &self.rows[r];
        let track = &model.tracks[row.track];
        let (left, right) = (self.percent(track.start), self.percent(track.end));
        if let Some(bar) = row.bar {
            ui.set(bar, atoms::LEFT, Length::percent(left))?;
            ui.set(bar, atoms::WIDTH, Length::percent(right - left))?;
        }
        if let Some(stem) = row.stem {
            ui.set(stem, atoms::LEFT, Length::calc(left, 5.0))?;
        }
        for (&flag, m) in row.markers.iter().zip(&track.markers) {
            ui.set(flag, atoms::LEFT, Length::percent(self.percent(m.time)))?;
        }
        Ok(())
    }

    fn add_property_row(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline, ti: usize, pi: usize) -> Result<(), Error> {
        let prop = &model.tracks[ti].properties[pi];
        let left = ui.load_markup(PROPERTY_ROW).map_err(|_| Error::InvalidArgument("timeline row markup"))?;
        let mut row = self.new_row(ui, ti, Some(pi), left, "tl-lane tl-prop", PROPERTY_HEIGHT)?;
        ui.set(tree::part(ui, part(ui, left, "tl-name")?, 0)?, atoms::TEXT, prop.name.as_str())?;
        row.buttons = Some([part(ui, left, "tl-nav-key")?, part(ui, left, "tl-stopwatch")?, part(ui, left, "tl-graph-btn")?]);
        let values = part(ui, left, "tl-values")?;
        for _ in 0..prop.dims {
            let field = tree::add(ui, values, usize::MAX, "number-field", "tl-value")?;
            ui.set(field, atoms::ON_CHANGE, "timeline:value")?;
            ui.set(field, self.a.step, prop.step)?;
            ui.set(field, self.a.precision, prop.precision as i64)?;
            ui.set(field, self.a.unit, prop.unit.as_str())?;
            ui.set(field, self.a.min, prop.min)?;
            ui.set(field, self.a.max, prop.max)?;
            widgets.sync(ui, field)?;
            row.fields.push(field);
        }
        self.rows.push(row);
        Ok(())
    }

    /// Make the key nodes of a property row match its keys: how many,
    /// where, which icon, selected or not.
    pub(super) fn sync_keys(&mut self, ui: &mut Ui, model: &Timeline, r: usize) -> Result<(), Error> {
        let Some(pi) = self.rows[r].prop else { return Ok(()) };
        let keys = model.tracks[self.rows[r].track].properties[pi].keys();
        let lane = self.rows[r].lane;
        while self.rows[r].keys.len() > keys.len() {
            ui.destroy(self.rows[r].keys.pop().unwrap())?;
        }
        while self.rows[r].keys.len() < keys.len() {
            let node = ui.add(Some(lane), "tl-key", "")?;
            self.rows[r].keys.push(node);
        }
        for (&node, k) in self.rows[r].keys.iter().zip(keys) {
            ui.set(node, atoms::LEFT, Length::percent(self.percent(k.time)))?;
            ui.set(node, atoms::SRC, key_icon(k.interp_in, k.interp_out))?;
            ui.set(node, atoms::CHECKED, k.selected)?;
        }
        Ok(())
    }

    /// The rows of a property (one, unless the list is filtered away).
    pub(super) fn rows_of(&self, track: usize, prop: usize) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().enumerate().filter(move |(_, r)| r.track == track && r.prop == Some(prop)).map(|(i, _)| i)
    }

    /// Show the keys of these properties again (after keys moved or changed).
    pub(super) fn sync_props(&mut self, ui: &mut Ui, model: &Timeline, props: &[(usize, usize)]) -> Result<(), Error> {
        for &(t, p) in props {
            for r in self.rows_of(t, p).collect::<Vec<_>>() {
                self.sync_keys(ui, model, r)?;
            }
        }
        Ok(())
    }

    /// Show which keys are selected (paint only).
    pub(super) fn sync_key_selection(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        for row in &self.rows {
            let Some(pi) = row.prop else { continue };
            for (&node, k) in row.keys.iter().zip(model.tracks[row.track].properties[pi].keys()) {
                ui.set(node, atoms::CHECKED, k.selected)?;
            }
        }
        self.graph_selection(ui, model)
    }

    /// Show which tracks and properties are selected, and which
    /// properties are animated (paint only).
    pub(super) fn sync_row_states(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        for row in &self.rows {
            let track = &model.tracks[row.track];
            let prop = row.prop.map(|pi| &track.properties[pi]);
            let selected = prop.map_or(track.selected, |p| p.selected);
            for n in [row.left, row.lane] {
                ui.set(n, atoms::CHECKED, selected)?;
            }
            if let (Some(p), Some([_, stopwatch, graph])) = (prop, row.buttons) {
                ui.set(stopwatch, atoms::CHECKED, p.animated())?;
                ui.set(graph, atoms::CHECKED, p.selected)?;
            }
        }
        Ok(())
    }

    /// Show the values at the playhead: the value fields, the key
    /// navigator and the level meters.
    pub(super) fn sync_values(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline) -> Result<(), Error> {
        for row in &self.rows {
            let track = &model.tracks[row.track];
            if let (Some(pi), Some([nav_key, ..])) = (row.prop, row.buttons) {
                let prop = &track.properties[pi];
                let v = prop.evaluate(model.playhead);
                for (d, &field) in row.fields.iter().enumerate() {
                    if tree::number(ui, field, self.a.value) != v[d] {
                        ui.set(field, self.a.value, v[d])?;
                        widgets.sync(ui, field)?;
                    }
                }
                ui.set(nav_key, atoms::CHECKED, prop.key_at(model.playhead).is_some())?;
            }
            if let (Some(meter), Some(audio)) = (row.meter, track.audio()) {
                // the loudest sample of the frame under the playhead
                let per_frame = audio.sample_rate / model.fps;
                let at = (model.playhead - track.start) * per_frame;
                let inside = model.playhead >= track.start && model.playhead <= track.end && track.audible;
                let (lo, hi) = if inside { audio.min_max(at.max(0.0) as usize, (at + per_frame).max(0.0) as usize) } else { (0.0, 0.0) };
                let level = lo.abs().max(hi.abs()).min(1.0);
                ui.set(meter, atoms::WIDTH, Length::percent((level * 100.0).round()))?;
            }
        }
        Ok(())
    }

    // ---- the left side's buttons ------------------------------------------

    /// A click on a row (or its bar): select the track or the property.
    /// Ctrl or Shift adds to the selection.
    pub(super) fn row_click(&mut self, ui: &mut Ui, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
        let (ti, pi) = (self.rows[r].track, self.rows[r].prop);
        let add = a.mods.ctrl || a.mods.shift;
        if !add {
            for (i, t) in model.tracks.iter_mut().enumerate() {
                t.selected = i == ti;
                for (j, p) in t.properties.iter_mut().enumerate() {
                    p.selected = i == ti && Some(j) == pi;
                }
            }
        } else if let Some(pi) = pi {
            let p = &mut model.tracks[ti].properties[pi];
            p.selected = !p.selected;
        } else {
            model.tracks[ti].selected = !model.tracks[ti].selected;
        }
        self.selection_changed(ui, model)
    }

    /// After tracks or properties were selected: show it, here and in the graph.
    pub(super) fn selection_changed(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        self.sync_row_states(ui, model)?;
        self.event(Event::SelectionChanged);
        self.graph_sync(ui, model)
    }

    /// The arrow of a track: show or hide its properties.
    pub(super) fn twirl(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
        let ti = self.rows[r].track;
        if model.tracks[ti].properties.is_empty() {
            return Ok(());
        }
        model.tracks[ti].expanded = !model.tracks[ti].expanded;
        self.event(Event::TrackChanged(ti));
        self.rebuild_rows(ui, widgets, model)?;
        self.graph_sync(ui, model)
    }

    /// The eye, audio, solo, lock and shy switches.
    pub(super) fn switch(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, name: &str, a: &Action) -> Result<(), Error> {
        let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
        let ti = self.rows[r].track;
        let Some((label, _)) = switch_flag(&mut model.tracks[ti], name) else { return Ok(()) };
        self.begin_edit(model, label, &[Target::Track(ti)]);
        let Some((_, flag)) = switch_flag(&mut model.tracks[ti], name) else { return Ok(()) };
        *flag = !*flag;
        ui.set(a.node, atoms::CHECKED, *flag)?;
        self.end_edit(model);
        self.event(Event::TrackChanged(ti));
        if name == "shy" && model.hide_shy {
            // the layer leaves the list
            self.rebuild_rows(ui, widgets, model)?;
            self.graph_sync(ui, model)?;
        }
        Ok(())
    }

    /// The Mode, Track Matte and Parent lists and the T switch.
    pub(super) fn track_choice(&mut self, ui: &mut Ui, model: &mut Timeline, name: &str, a: &Action) -> Result<(), Error> {
        let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
        let ti = self.rows[r].track;
        let label = match name {
            "mode" => "timeline.undo.blending-mode",
            "matte" => "timeline.undo.track-matte",
            "parent" => "timeline.undo.parent",
            _ => "timeline.undo.preserve-transparency",
        };
        self.begin_edit(model, label, &[Target::Track(ti)]);
        let track = &mut model.tracks[ti];
        let index = |ui: &Ui| select::value(ui, a.node).parse::<usize>().ok();
        match name {
            "mode" => track.mode = BlendMode::from_name(&select::value(ui, a.node)).unwrap_or_default(),
            "matte" => track.matte = index(ui),
            "parent" => track.parent = index(ui),
            _ => track.preserve_transparency = check::checked(ui, a.node),
        }
        self.end_edit(model);
        self.event(Event::TrackChanged(ti));
        Ok(())
    }

    /// The pick whip: drag from a layer's whip onto another layer to make
    /// that layer its parent. The row under the pointer lights up.
    pub(super) fn whip_drag(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
            self.drag = Some(Drag::Whip(self.rows[r].track, None));
        }
        let Some(Drag::Whip(ti, shown)) = self.drag else { return Ok(()) };
        // the layer row under the pointer that can be the parent
        let target = self.rows.iter().position(|row| {
            let ok = row.prop.is_none() && row.track != ti && matches!(model.tracks[row.track].kind, TrackKind::Layer(_)) && !is_ancestor(model, ti, row.track);
            ok && [row.left, row.lane].iter().filter_map(|&n| tree::screen_rect(ui, n)).any(|rect| a.y >= rect.y && a.y < rect.y + rect.height && a.x >= rect.x && a.x < rect.x + rect.width)
        });
        let target = target.filter(|_| a.event != "drag-cancel");
        if shown != target {
            for (r, on) in [(shown, false), (target, true)] {
                if let Some(r) = r {
                    ui.set_class(self.rows[r].left, "tl-whip-target", on)?;
                }
            }
        }
        if !matches!(a.event, "drag-end" | "drag-cancel") {
            self.drag = Some(Drag::Whip(ti, target));
            return Ok(());
        }
        self.drag = None;
        if let Some(r) = target.filter(|_| a.event == "drag-end") {
            ui.set_class(self.rows[r].left, "tl-whip-target", false)?;
            self.set_parent(ui, widgets, model, ti, Some(self.rows[r].track))?;
        }
        Ok(())
    }

    /// Give track `ti` a parent (also shown in its Parent list).
    pub(super) fn set_parent(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, ti: usize, parent: Option<usize>) -> Result<(), Error> {
        if model.tracks[ti].parent == parent {
            return Ok(());
        }
        self.begin_edit(model, "timeline.undo.parent", &[Target::Track(ti)]);
        model.tracks[ti].parent = parent;
        self.end_edit(model);
        self.event(Event::TrackChanged(ti));
        for row in self.rows.iter().filter(|r| r.track == ti && r.prop.is_none()) {
            let Some(list) = find_class(ui, row.left, "tl-parent") else { continue };
            ui.set(list, self.a.value, parent.map(|p| p.to_string()).unwrap_or_default())?;
            widgets.sync(ui, list)?;
        }
        Ok(())
    }

    /// A value field changed: an animated property gets a key at the
    /// playhead (or its key there changes), a plain one a new value.
    pub(super) fn value_changed(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
        let (ti, Some(pi)) = (self.rows[r].track, self.rows[r].prop) else { return Ok(()) };
        let Some(d) = self.rows[r].fields.iter().position(|&f| f == a.node) else { return Ok(()) };
        let playhead = model.playhead;
        // a field being dragged sends many of these: they share a merge key
        self.begin_edit(model, "timeline.undo.change-value", &[Target::Property(ti, pi)]);
        let prop = &mut model.tracks[ti].properties[pi];
        let mut v = prop.evaluate(playhead);
        v[d] = number::value(ui, a.node);
        set_value(prop, playhead, v);
        self.end_edit(model);
        self.event(Event::ValueChanged { track: ti, property: pi });
        self.keys_changed(ui, widgets, model, &[(ti, pi)])
    }

    /// The buttons of a property row.
    pub(super) fn prop_button(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, name: &str, a: &Action) -> Result<(), Error> {
        let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
        let (ti, Some(pi)) = (self.rows[r].track, self.rows[r].prop) else { return Ok(()) };
        let playhead = model.playhead;
        let prop = &model.tracks[ti].properties[pi];
        let now = prop.evaluate(playhead);
        match name {
            "prev-key" | "next-key" => {
                let to = if name == "prev-key" { prop.prev_key_time(playhead) } else { prop.next_key_time(playhead) };
                return match to {
                    Some(frame) => self.move_playhead(ui, widgets, model, frame),
                    None => Ok(()),
                };
            }
            "graph-prop" => {
                model.tracks[ti].properties[pi].selected = !prop.selected;
                return self.selection_changed(ui, model);
            }
            _ => {}
        }
        let label = match name {
            "stopwatch" if prop.animated() => "timeline.undo.stop-animating",
            "add-key" if prop.key_at(playhead).is_some() => "timeline.undo.remove-keyframe",
            _ => "timeline.undo.add-keyframe",
        };
        self.begin_edit(model, label, &[Target::Property(ti, pi)]);
        let prop = &mut model.tracks[ti].properties[pi];
        match name {
            // the stopwatch: start animating with a key here, or stop and keep the value
            "stopwatch" if prop.animated() => prop.clear_keys(now),
            // the diamond: a key here, or none
            "add-key" if prop.key_at(playhead).is_some() => {
                let i = prop.key_at(playhead).unwrap();
                prop.remove_key(i);
                if !prop.animated() {
                    prop.value = now;
                }
            }
            _ => {
                prop.set_key(playhead, now);
            }
        }
        self.end_edit(model);
        self.event(Event::KeysChanged);
        self.keys_changed(ui, widgets, model, &[(ti, pi)])
    }

    /// After keys of these properties changed: show keys, values, states and curves.
    pub(super) fn keys_changed(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline, props: &[(usize, usize)]) -> Result<(), Error> {
        self.sync_props(ui, model, props)?;
        self.sync_row_states(ui, model)?;
        self.sync_values(ui, widgets, model)?;
        self.graph_sync(ui, model)
    }
}

/// A switch of a track by name (visible, audible, solo, locked, shy):
/// its undo label and the flag.
pub(super) fn switch_flag<'a>(track: &'a mut Track, name: &str) -> Option<(&'static str, &'a mut bool)> {
    Some(match name {
        "visible" => ("timeline.undo.video-switch", &mut track.visible),
        "audible" => ("timeline.undo.audio-switch", &mut track.audible),
        "solo" => ("timeline.undo.solo-switch", &mut track.solo),
        "shy" => ("timeline.undo.shy-switch", &mut track.shy),
        "locked" => ("timeline.undo.lock-switch", &mut track.locked),
        _ => return None,
    })
}

/// True if `track` is `of` or one of its parents, grandparents...: then
/// `track` cannot be the parent of `of` (that would make a loop).
fn is_ancestor(model: &Timeline, of: usize, track: usize) -> bool {
    let mut at = Some(track);
    for _ in 0..=model.tracks.len() {
        match at {
            Some(t) if t == of => return true,
            Some(t) => at = model.tracks.get(t).and_then(|t| t.parent),
            None => return false,
        }
    }
    true
}

/// Give an animated property a key with `v` at `time`; a plain one the value.
fn set_value(prop: &mut Property, time: f64, v: Vector) {
    if prop.animated() {
        prop.set_key(time, v);
    } else {
        prop.value = v;
    }
}
