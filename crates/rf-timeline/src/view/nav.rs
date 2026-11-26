//! Time navigation: zoom and pan (the wheel, the navigator bar, the zoom
//! slider, the scrollbar), the playhead, the work area, and moving bars.
//!
//! Zoom and pan set `left` and `width` of the few `tl-scaled` boxes and
//! the range of the ruler. Nothing inside those boxes is touched.

use super::{Drag, Event, MIN_SPAN, Mode, TimelineView};
use crate::model::Timeline;
use renderfi::{Action, Error, Length, Ui, atoms};
use rf_widgets::Widgets;
use rf_widgets::tree::{self, screen_rect};

/// Zoom per pixel of wheel movement.
const WHEEL_ZOOM: f64 = 0.004;

impl TimelineView {
    /// Show the frames from `start` to `end`: at least `MIN_SPAN` frames,
    /// and never outside the range.
    pub(super) fn set_view(&mut self, ui: &mut Ui, widgets: &Widgets, start: f64, end: f64) -> Result<(), Error> {
        let (first, last) = self.range;
        let total = last - first;
        let span = (end - start).clamp(MIN_SPAN.min(total), total);
        let start = start.clamp(first, last - span);
        let old = self.view;
        self.view = (start, start + span);
        let left = Length::percent((-(start - first) / span * 100.0) as f32);
        let width = Length::percent((total / span * 100.0) as f32);
        for &n in &self.n.scaled {
            ui.set(n, atoms::LEFT, left)?;
            ui.set(n, atoms::WIDTH, width)?;
        }
        ui.set(self.n.ruler, self.a.start, start)?;
        ui.set(self.n.ruler, self.a.end, start + span)?;
        widgets.sync(ui, self.n.ruler)?;
        // the navigator and the scrollbar show the view inside the range
        for thumb in [self.n.nav_thumb, self.n.hscroll_thumb] {
            ui.set(thumb, atoms::LEFT, Length::percent(((start - first) / total * 100.0) as f32))?;
            ui.set(thumb, atoms::WIDTH, Length::percent((span / total * 100.0) as f32))?;
        }
        ui.set(self.n.zoom, self.a.value, self.zoom_of(span))?;
        widgets.sync(ui, self.n.zoom)?;
        if old != self.view {
            self.graph.dirty = true;
            self.event(Event::ViewChanged);
        }
        Ok(())
    }

    /// The zoom slider's value for a view of `span` frames: 0 shows
    /// everything, 1 is the deepest zoom. The scale is logarithmic.
    fn zoom_of(&self, span: f64) -> f64 {
        let total = self.range.1 - self.range.0;
        let deepest = (MIN_SPAN.min(total) / total).ln();
        if deepest == 0.0 { 0.0 } else { ((span / total).ln() / deepest).clamp(0.0, 1.0) }
    }

    /// Zoom by `factor` (below 1 zooms in), keeping `anchor` (a frame) in place.
    pub(super) fn zoom_by(&mut self, ui: &mut Ui, widgets: &Widgets, factor: f64, anchor: f64) -> Result<(), Error> {
        let (start, end) = self.view;
        let total = self.range.1 - self.range.0;
        let span = ((end - start) * factor).clamp(MIN_SPAN.min(total), total);
        // the anchor keeps its place between the edges
        let anchor = anchor.clamp(start, end);
        let start = anchor - (anchor - start) * span / (end - start);
        self.set_view(ui, widgets, start, start + span)
    }

    /// The zoom slider moved: zoom around the playhead when it is in
    /// view, else around the middle.
    pub(super) fn zoom_slider(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline) -> Result<(), Error> {
        let v = tree::number(ui, self.n.zoom, self.a.value);
        let total = self.range.1 - self.range.0;
        let span = total * (MIN_SPAN.min(total) / total).powf(v);
        let (start, end) = self.view;
        let anchor = if model.playhead >= start && model.playhead <= end { model.playhead } else { (start + end) / 2.0 };
        self.zoom_by(ui, widgets, span / (end - start), anchor)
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
            let anchor = self.frame_at(ui, x);
            self.zoom_by(ui, widgets, (dy as f64 * WHEEL_ZOOM).exp(), anchor)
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
            let frames = pan as f64 / self.pixels_per_frame(ui);
            let (start, end) = self.view;
            self.set_view(ui, widgets, start + frames, end + frames)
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
    /// never further than its rows reach (rows can go away).
    pub(super) fn sync_scroll(&mut self, ui: &mut Ui) {
        let y = ui.scroll_offset(self.n.names).1;
        ui.set_scroll_offset(self.n.names, 0.0, y);
        let y = ui.scroll_offset(self.n.names).1;
        if ui.scroll_offset(self.n.lanes) != (0.0, y) {
            ui.set_scroll_offset(self.n.lanes, 0.0, y);
        }
    }

    /// Dragging the navigator's thumb or the scrollbar pans; dragging an
    /// end of the navigator's thumb zooms.
    pub(super) fn nav_drag(&mut self, ui: &mut Ui, widgets: &Widgets, name: &str, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            self.drag = Some(Drag::View(self.view));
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
        let (first, last) = self.range;
        let frames = a.dx as f64 / bar as f64 * (last - first);
        let least = MIN_SPAN.min(last - first);
        match name {
            "nav-start" => self.set_view(ui, widgets, (start + frames).clamp(first, end - least), end),
            "nav-end" => self.set_view(ui, widgets, start, (end + frames).clamp(start + least, last)),
            _ => self.set_view(ui, widgets, start + frames, end + frames),
        }
    }

    /// A press on the navigator or the scrollbar beside the thumb: the
    /// view jumps there.
    pub(super) fn nav_jump(&mut self, ui: &mut Ui, widgets: &Widgets, a: &Action) -> Result<(), Error> {
        let Some(bar) = screen_rect(ui, a.node) else { return Ok(()) };
        let (first, last) = self.range;
        let middle = first + ((a.x - bar.x) / bar.width.max(1.0)) as f64 * (last - first);
        let half = (self.view.1 - self.view.0) / 2.0;
        self.set_view(ui, widgets, middle - half, middle + half)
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
        let (start, end) = self.view;
        if model.playhead < start {
            self.set_view(ui, widgets, model.playhead, model.playhead + end - start)?;
        } else if model.playhead > end {
            self.set_view(ui, widgets, model.playhead - (end - start), model.playhead)?;
        }
        self.apply_playhead(ui, widgets, model)
    }

    // ---- the work area ----------------------------------------------------

    pub(super) fn apply_work_area(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        let (left, right) = (self.percent(model.work_area.0), self.percent(model.work_area.1));
        ui.set(self.n.work, atoms::LEFT, Length::percent(left))?;
        ui.set(self.n.work, atoms::WIDTH, Length::percent(right - left))
    }

    /// Dragging the work area bar moves it; dragging an end changes it.
    pub(super) fn work_drag(&mut self, ui: &mut Ui, model: &mut Timeline, name: &str, a: &Action) -> Result<(), Error> {
        if a.event == "drag-start" {
            self.drag = Some(Drag::Work(model.work_area));
        }
        let Some(Drag::Work((from, to))) = self.drag else { return Ok(()) };
        if matches!(a.event, "drag-end" | "drag-cancel") {
            self.drag = None;
        }
        let frames = if a.event == "drag-cancel" { 0.0 } else { (a.dx as f64 / self.pixels_per_frame(ui)).round() };
        model.work_area = match name {
            "work-start" => ((from + frames).clamp(model.start, to - 1.0), to),
            "work-end" => (from, (to + frames).clamp(from + 1.0, model.end)),
            _ => {
                let frames = frames.clamp(model.start - from, model.end - to);
                (from + frames, to + frames)
            }
        };
        self.event(Event::WorkAreaChanged);
        self.apply_work_area(ui, model)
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
            }
        }
        let Some(Drag::Bar(ti, from)) = self.drag else { return Ok(()) };
        if matches!(a.event, "drag-end" | "drag-cancel") {
            self.drag = None;
        }
        let track = &model.tracks[ti];
        let length = track.end - track.start;
        let mut to = from;
        if a.event != "drag-cancel" {
            // the start snaps; the track stays inside the timeline when it fits
            let wanted = self.snap_frame(ui, model, from + a.dx as f64 / self.pixels_per_frame(ui));
            to = wanted.clamp(model.start, (model.end - length).max(model.start));
        }
        let by = to - track.start;
        if by == 0.0 {
            return Ok(());
        }
        model.tracks[ti].shift(by);
        self.event(Event::TrackChanged(ti));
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
}
