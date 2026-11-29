//! Time navigation: zoom and pan (the wheel, the navigator bar, the zoom
//! slider, the scrollbar), the playhead, the work area, markers, moving
//! bars, and scrolling the view while something is dragged past its edge.
//!
//! Zoom and pan set `left` and `width` of the few `tl-scaled` boxes and
//! the range of the ruler. Nothing inside those boxes is touched.

use super::{Drag, Event, Mode, TimelineView};
use crate::edit::Target;
use crate::model::Timeline;
use renderfi::{Action, Error, Length, Ui, atoms};
use rf_widgets::Widgets;
use rf_widgets::tree::{self, screen_rect};

/// Zoom per pixel of wheel movement.
const WHEEL_ZOOM: f64 = 0.004;

impl TimelineView {
    /// Show the frames from `start` to `end`, as far as the axis allows.
    pub(super) fn set_view(&mut self, ui: &mut Ui, widgets: &Widgets, start: f64, end: f64) -> Result<(), Error> {
        let changed = self.axis.set_view(start, end);
        self.view_changed(ui, widgets, changed)
    }

    /// After the axis changed (or not): show it and tell the app.
    fn view_changed(&mut self, ui: &mut Ui, widgets: &Widgets, changed: bool) -> Result<(), Error> {
        if !changed {
            return Ok(());
        }
        self.graph.dirty = true;
        self.event(Event::ViewChanged);
        self.apply_view(ui, widgets)
    }

    /// Show the axis: the scaled boxes, the ruler, the navigator, the
    /// scrollbar and the zoom slider.
    pub(super) fn apply_view(&mut self, ui: &mut Ui, widgets: &Widgets) -> Result<(), Error> {
        let (left, width) = self.axis.content_box();
        let (left, width) = (Length::percent((left * 100.0) as f32), Length::percent((width * 100.0) as f32));
        for &n in &self.n.scaled {
            ui.set(n, atoms::LEFT, left)?;
            ui.set(n, atoms::WIDTH, width)?;
        }
        let (start, end) = self.axis.view();
        ui.set(self.n.ruler, self.a.start, start)?;
        ui.set(self.n.ruler, self.a.end, end)?;
        widgets.sync(ui, self.n.ruler)?;
        // the navigator and the scrollbar show the view inside the range
        let (at, length) = self.axis.thumb();
        for thumb in [self.n.nav_thumb, self.n.hscroll_thumb] {
            ui.set(thumb, atoms::LEFT, Length::percent((at * 100.0) as f32))?;
            ui.set(thumb, atoms::WIDTH, Length::percent((length * 100.0) as f32))?;
        }
        ui.set(self.n.zoom, self.a.value, self.axis.zoom_level())?;
        widgets.sync(ui, self.n.zoom)
    }

    /// Zoom by `factor` (below 1 zooms in), keeping `anchor` (a frame) in place.
    pub(super) fn zoom_by(&mut self, ui: &mut Ui, widgets: &Widgets, factor: f64, anchor: f64) -> Result<(), Error> {
        let changed = self.axis.zoom_by(factor, anchor);
        self.view_changed(ui, widgets, changed)
    }

    /// The zoom slider moved: zoom around the playhead when it is in
    /// view, else around the middle.
    pub(super) fn zoom_slider(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline) -> Result<(), Error> {
        let level = tree::number(ui, self.n.zoom, self.a.value);
        let (start, end) = self.axis.view();
        let anchor = if model.playhead >= start && model.playhead <= end { model.playhead } else { (start + end) / 2.0 };
        let changed = self.axis.set_zoom_level(level, anchor);
        self.view_changed(ui, widgets, changed)
    }

    /// The wheel over the timeline. Over the time side: it pans; with
    /// Ctrl it zooms at the pointer; with Shift it scrolls the rows (in
    /// the graph: the values; with Alt it zooms the values). Over the
    /// layer list it scrolls the rows. Returns false if the pointer is
    /// not over the timeline.
    pub(super) fn wheel(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline, dx: f32, dy: f32) -> bool {
        let (Some((x, y)), Some(root)) = (ui.pointer(), screen_rect(ui, self.n.root)) else { return false };
        if x < root.x || y < root.y || x >= root.x + root.width || y >= root.y + root.height {
            return false;
        }
        let view = self.view_rect(ui);
        let mods = ui.modifiers();
        let graph = self.mode == Mode::Graph;
        let r = if x < view.x {
            self.scroll_rows(ui, dy);
            Ok(())
        } else if mods.ctrl {
            let changed = self.axis.zoom_at((x - view.x) as f64, view.width as f64, (dy as f64 * WHEEL_ZOOM).exp());
            self.view_changed(ui, widgets, changed)
        } else if graph && (mods.alt || mods.shift) {
            let at = ((y - view.y) / view.height.max(1.0)) as f64;
            self.graph_wheel(ui, model, dy as f64, at, mods.alt)
        } else if mods.shift {
            self.scroll_rows(ui, dy);
            Ok(())
        } else {
            // a wheel has only dy; a touchpad pans with dx and scrolls with dy
            let (pan, scroll) = if dx != 0.0 { (dx, dy) } else { (dy, 0.0) };
            self.scroll_rows(ui, scroll);
            let changed = self.axis.pan_pixels(pan as f64, view.width as f64);
            self.view_changed(ui, widgets, changed)
        };
        debug_assert!(r.is_ok(), "timeline wheel: {r:?}");
        true
    }

    /// Scroll the layer list and the lanes together.
    fn scroll_rows(&mut self, ui: &mut Ui, dy: f32) {
        if dy != 0.0 {
            let y = ui.scroll_offset(self.n.names).1 + dy;
            ui.set_scroll_offset(self.n.names, 0.0, y);
            self.sync_scroll(ui);
        }
    }

    /// The lanes are always as far down as the layer list, and the list
    /// never further than its rows reach (rows can go away). Either one's
    /// scroll bar can move them: the one that moved since the last call leads.
    pub(super) fn sync_scroll(&mut self, ui: &mut Ui) {
        let lanes = ui.scroll_offset(self.n.lanes).1;
        let y = if lanes != self.rows_y { lanes } else { ui.scroll_offset(self.n.names).1 };
        ui.set_scroll_offset(self.n.names, 0.0, y);
        let y = ui.scroll_offset(self.n.names).1;
        if ui.scroll_offset(self.n.lanes) != (0.0, y) {
            ui.set_scroll_offset(self.n.lanes, 0.0, y);
        }
        self.rows_y = y;
    }

    /// Dragging the navigator's thumb or the scrollbar pans; dragging an
    /// end of the navigator's thumb zooms.
    pub(super) fn nav_drag(&mut self, ui: &mut Ui, widgets: &Widgets, name: &str, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            self.drag = Some(Drag::View(self.axis.view()));
        }
        let Some(Drag::View((start, end))) = self.drag else { return Ok(()) };
        if matches!(a.event, "drag-end" | "drag-cancel") {
            self.drag = None;
        }
        if a.event == "drag-cancel" {
            return self.set_view(ui, widgets, start, end);
        }
        // the bar the thumb is in stands for the whole range
        let thumb = if name == "nav" { a.node } else { tree::parent(ui, a.node).unwrap_or(a.node) };
        let bar = tree::parent(ui, thumb).and_then(|b| screen_rect(ui, b)).map_or(1.0, |r| r.width.max(1.0));
        let (first, last) = self.axis.range();
        let frames = a.dx as f64 / bar as f64 * self.axis.total();
        let least = self.axis.least_span();
        match name {
            "nav-start" => self.set_view(ui, widgets, (start + frames).min(end - least).max(first), end),
            "nav-end" => self.set_view(ui, widgets, start, (end + frames).max(start + least).min(last)),
            _ => self.set_view(ui, widgets, start + frames, end + frames),
        }
    }

    /// A press on the navigator or the scrollbar beside the thumb: the
    /// view jumps there.
    pub(super) fn nav_jump(&mut self, ui: &mut Ui, widgets: &Widgets, a: &Action) -> Result<(), Error> {
        let Some(((x, _), (width, _))) = tree::local_point(ui, a.node, a.x, a.y) else { return Ok(()) };
        let middle = self.axis.range().0 + (x / width.max(1.0)) as f64 * self.axis.total();
        let changed = self.axis.center_on(middle);
        self.view_changed(ui, widgets, changed)
    }

    // ---- the playhead -----------------------------------------------------

    /// Show the model's playhead: the line, the time code, the ruler and
    /// the values at that frame.
    pub(super) fn apply_playhead(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline) -> Result<(), Error> {
        ui.set(self.n.playhead, atoms::LEFT, Length::percent(self.percent(model.playhead)))?;
        ui.set(self.n.timecode, atoms::TEXT, model.timecode(model.playhead))?;
        ui.set(self.n.frames, atoms::TEXT, format!("{:05} ({:.2} fps)", model.playhead, model.fps))?;
        if tree::number(ui, self.n.ruler, self.a.value) != model.playhead {
            ui.set(self.n.ruler, self.a.value, model.playhead)?;
            widgets.sync(ui, self.n.ruler)?;
        }
        self.sync_values(ui, widgets, model)
    }

    /// The user moves the playhead: tell the app, and keep it in view.
    pub(super) fn move_playhead(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, frame: f64) -> Result<(), Error> {
        if !model.set_playhead(frame) {
            return Ok(());
        }
        self.event(Event::Playhead(model.playhead));
        let changed = self.axis.reveal(model.playhead);
        self.view_changed(ui, widgets, changed)?;
        self.apply_playhead(ui, widgets, model)
    }

    // ---- the work area and markers ----------------------------------------

    pub(super) fn apply_work_area(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        let (left, right) = (self.percent(model.work_area.0), self.percent(model.work_area.1));
        ui.set(self.n.work, atoms::LEFT, Length::percent(left))?;
        ui.set(self.n.work, atoms::WIDTH, Length::percent(right - left))
    }

    /// Dragging the work area bar moves it; dragging an end changes it.
    pub(super) fn work_drag(&mut self, ui: &mut Ui, model: &mut Timeline, name: &str, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            self.drag = Some(Drag::Work(model.work_area));
            self.begin_edit(model, "timeline.undo.work-area", &[Target::Timeline]);
        }
        let Some(Drag::Work((from, to))) = self.drag else { return Ok(()) };
        let frames = if a.event == "drag-cancel" { 0.0 } else { self.drag_frames(ui, a).round() };
        model.work_area = match name {
            // max and min, not clamp: a work area of one frame at the start
            // or the end has its lower bound above its upper one
            "work-start" => ((from + frames).min(to - 1.0).max(model.start), to),
            "work-end" => (from, (to + frames).max(from + 1.0).min(model.end)),
            _ => {
                let frames = frames.max(model.start - from).min(model.end - to);
                (from + frames, to + frames)
            }
        };
        self.drag_done(model, a);
        self.event(Event::WorkAreaChanged);
        self.apply_work_area(ui, model)
    }

    /// At the end of a drag: no drag any more, and the change is done
    /// (after Escape the drag has already put everything back).
    pub(super) fn drag_done(&mut self, model: &Timeline, a: &Action) {
        if matches!(a.event, "drag-end" | "drag-cancel") {
            self.drag = None;
            self.end_edit(model);
        }
    }

    /// Dragging a marker flag moves the marker to another frame.
    pub(super) fn marker_drag(&mut self, ui: &mut Ui, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            let Some(i) = self.n.markers.iter().position(|&m| m == a.node).filter(|&i| i < model.markers.len()) else { return Ok(()) };
            self.drag = Some(Drag::Marker(i, model.markers[i].time));
            self.begin_edit(model, "timeline.undo.move-marker", &[Target::Timeline]);
        }
        let Some(Drag::Marker(i, from)) = self.drag else { return Ok(()) };
        let frames = if a.event == "drag-cancel" { 0.0 } else { self.drag_frames(ui, a) };
        model.markers[i].time = model.clamp(from + frames);
        self.drag_done(model, a);
        self.event(Event::MarkersChanged);
        self.place_marker(ui, model, i)
    }

    // ---- bars and clips ---------------------------------------------------

    /// Dragging a layer bar or a clip moves the track in time, with its
    /// keys and markers. Locked tracks stay.
    pub(super) fn bar_drag(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            let Some(r) = self.row_at(ui, a.node) else { return Ok(()) };
            let ti = self.rows[r].track;
            if !model.tracks[ti].locked {
                self.drag = Some(Drag::Bar(ti, model.tracks[ti].start));
                let props = (0..model.tracks[ti].properties.len()).map(|p| Target::Property(ti, p));
                let targets: Vec<Target> = std::iter::once(Target::Track(ti)).chain(props).collect();
                self.begin_edit(model, "timeline.undo.move-layer", &targets);
            }
        }
        let Some(Drag::Bar(ti, from)) = self.drag else { return Ok(()) };
        let track = &model.tracks[ti];
        let length = track.end - track.start;
        let mut to = from;
        if a.event != "drag-cancel" {
            // the start snaps; the track stays inside the timeline when it fits
            let wanted = self.snap_frame(ui, model, from + self.drag_frames(ui, a));
            to = wanted.clamp(model.start, (model.end - length).max(model.start));
        }
        let by = to - track.start;
        if by != 0.0 {
            model.tracks[ti].shift(by);
            self.event(Event::TrackChanged(ti));
        }
        self.drag_done(model, a);
        if by == 0.0 {
            return Ok(());
        }
        let mut props = Vec::new();
        for r in 0..self.rows.len() {
            if self.rows[r].track == ti {
                match self.rows[r].prop {
                    Some(p) => props.push((ti, p)),
                    None => self.place_track(ui, model, r)?,
                }
            }
        }
        self.keys_changed(ui, widgets, model, &props)
    }

    /// A drag in time: keys, a handle, a clip, the work area or a marker.
    pub(super) fn time_drag(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, name: &str, a: &Action) -> Result<(), Error> {
        match name {
            "key" | "graph-key" => self.key_drag(ui, widgets, model, a),
            "graph-handle" => self.handle_drag(ui, widgets, model, a),
            "bar" => self.bar_drag(ui, widgets, model, a),
            "work" | "work-start" | "work-end" => self.work_drag(ui, model, name, a),
            "marker" => self.marker_drag(ui, model, a),
            _ => Ok(()),
        }
    }

    // ---- scrolling while dragging -----------------------------------------

    /// While keys, a clip, the work area, a marker or the playhead are
    /// dragged and the pointer is past the left or right edge of the view,
    /// the view scrolls, faster the further out the pointer is, and the
    /// drag follows the frame under the pointer. True if it scrolled.
    pub(super) fn auto_scroll(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline) -> bool {
        let scrub = ui.dragging() == Some(self.n.ruler);
        let pointer = ui.pointer().filter(|_| scrub || self.drag_action.is_some());
        let view = self.view_rect(ui);
        let over = pointer.map_or(0.0, |(x, _)| if x < view.x { x - view.x } else { (x - view.x - view.width).max(0.0) });
        let Some((x, _)) = pointer.filter(|_| over != 0.0) else {
            self.scroll_clock = None;
            return false;
        };
        let now = ui.now();
        let dt = self.scroll_clock.map_or(0.0, |t| (now - t).clamp(0.0, 0.1));
        self.scroll_clock = Some(now);
        let pixels = over.signum() as f64 * (over.abs() as f64 * AUTO_SCROLL_PER_PIXEL + AUTO_SCROLL_BASE) * dt;
        if !self.axis.pan_pixels(pixels, view.width as f64) {
            return false;
        }
        let r = self.view_changed(ui, widgets, true).and_then(|_| {
            if scrub {
                // the playhead goes to the frame at the edge
                let frame = self.frame_at(ui, x.clamp(view.x, view.x + view.width));
                return self.move_playhead(ui, widgets, model, frame);
            }
            let Some(mut a) = self.drag_action.take() else { return Ok(()) };
            (a.event, a.x) = ("drag", x);
            let name = a.name.strip_prefix(crate::ACTION_PREFIX).unwrap_or_default().to_string();
            let r = self.time_drag(ui, widgets, model, &name, &a);
            self.drag_action = self.drag.is_some().then_some(a);
            r
        });
        debug_assert!(r.is_ok(), "timeline auto scroll: {r:?}");
        true
    }
}

/// Scrolling while dragging past the edge of the view: pixels per second
/// at the edge, and more per pixel the pointer is further out.
const AUTO_SCROLL_BASE: f64 = 60.0;
const AUTO_SCROLL_PER_PIXEL: f64 = 10.0;
