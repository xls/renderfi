//! [`TimelineView`]: the UI of a [`Timeline`].
//!
//! The parts, each in its own file:
//! - `rows`: the layer list on the left and the lanes with bars and keys.
//! - `keys`: selecting, dragging and changing keyframes.
//! - `nav`: zoom, pan, the navigator, the playhead, the work area,
//!   markers, moving bars and scrolling while something is dragged.
//! - `clips`: waveforms and film strips.
//! - `graph`: the graph editor (value and speed graphs).

mod clips;
mod graph;
mod keys;
mod nav;
mod parts;
mod rows;

use rf_charts::TimeAxis;
use crate::edit::{Edit, Target};
use crate::model::Timeline;
use renderfi::{Action, Atom, Error, Input, Length, NodeId, Rect, Ui, atoms};
use rf_widgets::Widgets;
use rf_widgets::tree::{self, find_class, inside, screen_rect};
use std::collections::HashMap;

/// What the right side shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Layer bars, clips and keyframes (a dope sheet).
    Layers,
    /// The curves of the selected properties.
    Graph,
}

/// What the graph editor draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphKind {
    /// The value of each part of a property over time, with bezier handles.
    Value,
    /// The speed of each property over time (After Effects' speed graph):
    /// the handles set the speed and the influence of a key.
    Speed,
}

/// A switch of the whole timeline (the tool buttons above the list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// [`Timeline::hide_shy`].
    HideShy,
    /// [`Timeline::frame_blending`].
    FrameBlending,
    /// [`Timeline::motion_blur`].
    MotionBlur,
}

/// What the user did. The view has already changed the model.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The playhead moved to this frame.
    Playhead(f64),
    /// Keys moved, were added or removed, or changed their interpolation or handles.
    KeysChanged,
    /// Other keys, properties or tracks are selected.
    SelectionChanged,
    /// A value field changed a property (at the playhead).
    ValueChanged { track: usize, property: usize },
    /// A switch, the mode, the parent, the open state or the time of a track changed.
    TrackChanged(usize),
    WorkAreaChanged,
    /// A marker of the timeline moved.
    MarkersChanged,
    /// A switch of the timeline changed: [`Timeline::hide_shy`], ...
    SwitchChanged(Switch),
    /// Zoom or pan: see [`TimelineView::view_range`].
    ViewChanged,
    ModeChanged(Mode),
    GraphKindChanged(GraphKind),
    /// A finished change, for undo: keep it, and call [`Edit::revert`]
    /// and [`Edit::apply`] (then [`TimelineView::sync`]) for undo and redo.
    /// A drag is one edit, sent when it ends. See [`crate::edit`].
    Edit(Edit),
}

/// The fewest frames the view can show (the deepest zoom).
const MIN_SPAN: f64 = 10.0;

/// Property names of the widgets, looked up once.
struct Names {
    value: Atom,
    start: Atom,
    end: Atom,
    min: Atom,
    max: Atom,
    fps: Atom,
    step: Atom,
    precision: Atom,
    unit: Atom,
    tooltip: Atom,
}

/// The fixed nodes.
struct Nodes {
    root: NodeId,
    left: NodeId,
    names: NodeId,
    timecode: NodeId,
    frames: NodeId,
    status: NodeId,
    nav_thumb: NodeId,
    ruler: NodeId,
    strip_time: NodeId,
    work: NodeId,
    view: NodeId,
    lanes: NodeId,
    lane_col: NodeId,
    shades: [NodeId; 2],
    marquee: NodeId,
    zoom: NodeId,
    hscroll_thumb: NodeId,
    playhead: NodeId,
    menu: NodeId,
    mode_buttons: [NodeId; 2],
    snap: NodeId,
    /// The tool buttons for hide shy layers, frame blending and motion blur.
    switches: [NodeId; 3],
    /// The button that switches between the value and the speed graph.
    graph_kind: NodeId,
    /// Boxes as wide as the whole timeline at the current zoom.
    scaled: Vec<NodeId>,
    /// The flags of the timeline's markers.
    markers: Vec<NodeId>,
}

/// A drag that is running.
enum Drag {
    Keys(keys::KeyDrag),
    Marquee(keys::Marquee),
    Handle(graph::HandleDrag),
    /// The navigator or the scrollbar: the view when the drag began.
    View((f64, f64)),
    /// The work area when the drag began.
    Work((f64, f64)),
    /// A layer bar or clip: the track and its start when the drag began.
    Bar(usize, f64),
    /// A marker of the timeline: its index and time when the drag began.
    Marker(usize, f64),
    /// The pick whip of a track, and the row it points at.
    Whip(usize, Option<usize>),
}

/// The UI of one timeline. See the crate docs for how to use it.
pub struct TimelineView {
    id: u32,
    a: Names,
    n: Nodes,
    rows: Vec<rows::Row>,
    /// The row of a left or lane node.
    row_of: HashMap<NodeId, usize>,
    mode: Mode,
    /// The frames in view, inside the frames the view can scroll over
    /// (the timeline and a small margin).
    axis: TimeAxis,
    graph: graph::Graph,
    drag: Option<Drag>,
    /// The frame under the pointer when a drag in time began.
    drag_origin: f64,
    /// The last event of a drag in time, sent again while the view
    /// scrolls under a pointer past its edge.
    drag_action: Option<Action>,
    /// When the view last scrolled by itself (seconds, `Ui::now`).
    scroll_clock: Option<f64>,
    /// The change being made, for undo (sent as [`Event::Edit`] when done).
    edit: Option<Edit>,
    events: Vec<Event>,
    /// Text of the search field, lower case.
    filter: String,
    /// Keys snap to the playhead, markers and the work area while dragged.
    snap: bool,
    /// Images given to the UI: (track, count), so they are set once.
    images: Vec<(usize, usize)>,
    /// How far the rows were scrolled at the last `sync_scroll`.
    rows_y: f32,
}

const SKELETON: &str = include_str!("skeleton.rfml");

impl TimelineView {
    /// Build the timeline inside `node` (a `<timeline>` from markup, or
    /// any empty box) and show `model`. Call [`crate::register`] before.
    pub fn new(ui: &mut Ui, widgets: &Widgets, node: NodeId, model: &Timeline) -> Result<TimelineView, Error> {
        // the node's number makes the names of this view's drawings, images
        // and ids different from those of other timelines in the same UI
        let id = node.index().unwrap_or(0) as u32;
        // the splitter finds the left side by id
        let markup = SKELETON.replace("{id}", &id.to_string());
        let inner = ui.load_markup(&markup).map_err(|_| Error::InvalidArgument("the timeline markup does not load: call Widgets::install and timeline::register first"))?;
        // the skeleton's root only wraps the parts
        for part in tree::children(ui, inner).to_vec() {
            ui.append_child(node, part)?;
        }
        ui.destroy(inner)?;
        ui.add_class(node, "tl")?;
        let find = |ui: &Ui, class: &str| find_class(ui, node, class).ok_or(Error::InvalidArgument("the timeline markup misses a part"));
        let atom = |name: &str| ui.context().intern(name);
        let a = Names {
            value: atom("value"),
            start: atom("start"),
            end: atom("end"),
            min: atom("min"),
            max: atom("max"),
            fps: atom("fps"),
            step: atom("step"),
            precision: atom("precision"),
            unit: atom("unit"),
            tooltip: atom("tooltip"),
        };
        let mut scaled = Vec::new();
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            if ui.has_class(n, "tl-scaled") {
                scaled.push(n);
            }
            stack.extend(tree::children(ui, n));
        }
        let n = Nodes {
            root: node,
            left: find(ui, "tl-left")?,
            names: find(ui, "tl-names")?,
            timecode: find(ui, "tl-timecode")?,
            frames: find(ui, "tl-frames")?,
            status: find(ui, "tl-status")?,
            nav_thumb: find(ui, "tl-nav-thumb")?,
            ruler: find(ui, "tl-ruler")?,
            strip_time: find(ui, "tl-strip-time")?,
            work: find(ui, "tl-work")?,
            view: find(ui, "tl-view")?,
            lanes: find(ui, "tl-lanes")?,
            lane_col: find(ui, "tl-lane-col")?,
            shades: [find(ui, "tl-shade-before")?, find(ui, "tl-shade-after")?],
            marquee: find(ui, "tl-marquee")?,
            zoom: find(ui, "tl-zoom")?,
            hscroll_thumb: find(ui, "tl-hscroll-thumb")?,
            playhead: find(ui, "tl-playhead")?,
            menu: find(ui, "tl-key-menu")?,
            mode_buttons: [find(ui, "tl-mode-layers")?, find(ui, "tl-mode-graph")?],
            snap: find(ui, "tl-snap-btn")?,
            switches: [find(ui, "tl-shy-btn")?, find(ui, "tl-blend-btn")?, find(ui, "tl-blur-btn")?],
            graph_kind: find(ui, "tl-graph-kind")?,
            scaled,
            markers: Vec::new(),
        };
        tree::show(ui, n.marquee, false)?;
        // tools ask the view for its parts (parts.rs)
        ui.set_region_host(node, true);
        let graph = graph::Graph::new(ui, node, id)?;
        let mut view = TimelineView {
            id,
            a,
            n,
            rows: Vec::new(),
            row_of: HashMap::new(),
            mode: Mode::Layers,
            axis: Self::axis_of(model),
            graph,
            drag: None,
            drag_origin: 0.0,
            drag_action: None,
            scroll_clock: None,
            edit: None,
            events: Vec::new(),
            filter: String::new(),
            snap: true,
            images: Vec::new(),
            rows_y: 0.0,
        };
        view.sync(ui, widgets, model)?;
        view.show_mode(ui)?;
        Ok(view)
    }

    // ---- the app's side ---------------------------------------------------

    /// Show the model again after the app changed it (tracks, keys,
    /// times, markers, selection). The zoom and the scroll place stay.
    pub fn sync(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline) -> Result<(), Error> {
        let (first, last) = Self::axis_of(model).range();
        self.axis.set_range(first, last);
        ui.set(self.n.ruler, self.a.min, model.start)?;
        ui.set(self.n.ruler, self.a.max, model.end)?;
        ui.set(self.n.ruler, self.a.fps, model.fps)?;
        self.rebuild_rows(ui, widgets, model)?;
        self.sync_markers(ui, model)?;
        self.apply_range(ui, model)?;
        self.apply_view(ui, widgets)?;
        self.apply_work_area(ui, model)?;
        self.apply_playhead(ui, widgets, model)?;
        self.sync_switches(ui, model)?;
        self.graph_sync(ui, model)
    }

    /// Show a new playhead frame of the model (playback, a frame field of
    /// the app). Much cheaper than [`TimelineView::sync`].
    pub fn set_playhead(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, frame: f64) -> Result<(), Error> {
        model.set_playhead(frame);
        self.apply_playhead(ui, widgets, model)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Switch between the layers and the graph editor.
    pub fn set_mode(&mut self, ui: &mut Ui, model: &Timeline, mode: Mode) -> Result<(), Error> {
        if mode == self.mode {
            return Ok(());
        }
        self.mode = mode;
        self.show_mode(ui)?;
        self.graph.fit = true;
        self.graph_sync(ui, model)?;
        self.events.push(Event::ModeChanged(mode));
        Ok(())
    }

    pub fn graph_kind(&self) -> GraphKind {
        self.graph.kind
    }

    /// Show the value or the speed graph in the graph editor.
    pub fn set_graph_kind(&mut self, ui: &mut Ui, model: &Timeline, kind: GraphKind) -> Result<(), Error> {
        if kind == self.graph.kind {
            return Ok(());
        }
        self.graph.kind = kind;
        ui.set(self.n.graph_kind, atoms::CHECKED, kind == GraphKind::Speed)?;
        self.graph.fit = true;
        self.graph_sync(ui, model)?;
        self.events.push(Event::GraphKindChanged(kind));
        Ok(())
    }

    /// The frames at the left and right edge of the view.
    pub fn view_range(&self) -> (f64, f64) {
        self.axis.view()
    }

    /// The time axis: the part in view inside the whole range.
    pub fn axis(&self) -> &TimeAxis {
        &self.axis
    }

    /// Zoom and pan: show the frames from `start` to `end`.
    pub fn set_view_range(&mut self, ui: &mut Ui, widgets: &Widgets, start: f64, end: f64) -> Result<(), Error> {
        self.set_view(ui, widgets, start, end)
    }

    /// The text in the bottom bar, like "Frame Render Time 5ms".
    pub fn set_status(&mut self, ui: &mut Ui, text: &str) -> Result<(), Error> {
        ui.set(self.n.status, atoms::TEXT, text)
    }

    /// What the user did since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// The node the timeline was built in.
    pub fn node(&self) -> NodeId {
        self.n.root
    }

    // ---- events -----------------------------------------------------------

    /// Feed one input event: the wheel over the timeline zooms and pans;
    /// everything else goes to `Widgets::input`, and the timeline's
    /// actions are handled. Returns the actions for the app.
    pub fn input(&mut self, ui: &mut Ui, widgets: &mut Widgets, model: &mut Timeline, event: Input) -> Vec<Action> {
        if let Input::PointerMove { x, y } = event {
            let r = self.graph_hover(ui, model, x, y);
            debug_assert!(r.is_ok(), "graph hover: {r:?}");
        }
        if let Input::Wheel { dx, dy } | Input::Scroll { dx, dy, .. } = event
            && !widgets.popup_open()
            && self.wheel(ui, widgets, model, dx, dy)
        {
            return Vec::new();
        }
        widgets.input(ui, event).into_iter().filter(|a| !self.handle(ui, widgets, model, a)).collect()
    }

    /// Handle an action from `Widgets::input` (only needed when you do not
    /// use [`TimelineView::input`]). Returns true if it was an action of
    /// this timeline; the app should then ignore it.
    pub fn handle(&mut self, ui: &mut Ui, widgets: &mut Widgets, model: &mut Timeline, a: &Action) -> bool {
        let Some(name) = a.name.strip_prefix(crate::ACTION_PREFIX) else { return false };
        if !inside(ui, a.node, self.n.root) {
            return false;
        }
        let r = self.dispatch(ui, widgets, model, name, a);
        debug_assert!(r.is_ok(), "timeline action {}/{}: {r:?}", a.name, a.event);
        true
    }

    fn dispatch(&mut self, ui: &mut Ui, widgets: &mut Widgets, model: &mut Timeline, name: &str, a: &Action) -> Result<(), Error> {
        let drag = matches!(a.event, "drag-start" | "drag" | "drag-end" | "drag-cancel");
        // drags in time follow the pointer's frame, so the view may scroll under them
        // (in the graph: a drag of the key the press was on)
        let graph_key = name == "graph" && self.graph.grab.is_some();
        let in_time = drag && (graph_key || matches!(name, "key" | "graph-handle" | "bar" | "work" | "work-start" | "work-end" | "marker"));
        if in_time && a.event == "drag-start" {
            self.drag_origin = self.frame_at(ui, a.x - a.dx);
        }
        let r = self.dispatch_action(ui, widgets, model, name, a, drag);
        if in_time {
            let running = self.drag.is_some() && matches!(a.event, "drag-start" | "drag");
            self.drag_action = running.then(|| a.clone());
        }
        r
    }

    fn dispatch_action(&mut self, ui: &mut Ui, widgets: &mut Widgets, model: &mut Timeline, name: &str, a: &Action, drag: bool) -> Result<(), Error> {
        match (name, a.event) {
            ("keyboard", "key") => self.keyboard(ui, widgets, model, a),
            // the bars
            ("scrub", "change") => {
                let frame = tree::number(ui, self.n.ruler, self.a.value);
                self.move_playhead(ui, widgets, model, frame)
            }
            ("zoom", "change") => self.zoom_slider(ui, widgets, model),
            ("search", "change") => {
                self.filter = tree::string(ui, a.node, atoms::TEXT).to_lowercase();
                self.rebuild_rows(ui, widgets, model)?;
                self.graph_sync(ui, model)
            }
            ("mode-layers", "click") => self.set_mode(ui, model, Mode::Layers),
            ("mode-graph", "click") => self.set_mode(ui, model, Mode::Graph),
            ("toggle-modes", "click") => ui.toggle_class(self.n.left, "tl-hide-modes").map(|_| ()),
            ("tool", "click") => ui.set(a.node, atoms::CHECKED, !tree::flag(ui, a.node, atoms::CHECKED)),
            ("hide-shy", "click") => self.toggle_switch(ui, widgets, model, Switch::HideShy),
            ("frame-blending", "click") => self.toggle_switch(ui, widgets, model, Switch::FrameBlending),
            ("motion-blur", "click") => self.toggle_switch(ui, widgets, model, Switch::MotionBlur),
            ("graph-kind", "click") => {
                let kind = if self.graph.kind == GraphKind::Value { GraphKind::Speed } else { GraphKind::Value };
                self.set_graph_kind(ui, model, kind)
            }
            ("snap", "click") => {
                self.snap = !self.snap;
                ui.set(self.n.snap, atoms::CHECKED, self.snap)
            }
            ("fit", "click") => {
                self.graph.fit = true;
                self.graph_sync(ui, model)
            }
            ("nav" | "nav-start" | "nav-end", _) if drag => self.nav_drag(ui, widgets, name, a),
            ("nav-jump", "press") if a.button == renderfi::PointerButton::Primary && a.target == a.node => self.nav_jump(ui, widgets, a),
            ("work" | "work-start" | "work-end", _) if drag => self.work_drag(ui, model, name, a),
            ("marker", _) if drag => self.marker_drag(ui, model, a),
            // rows
            ("row", "click") => self.row_click(ui, model, a),
            ("twirl", "click" | "double-click") => self.twirl(ui, widgets, model, a),
            ("visible" | "audible" | "solo" | "locked" | "shy", "click") => self.switch(ui, widgets, model, name, a),
            ("whip", _) if drag => self.whip_drag(ui, widgets, model, a),
            ("mode" | "matte" | "parent" | "transparency", "change") => self.track_choice(ui, model, name, a),
            ("value", "change") => self.value_changed(ui, widgets, model, a),
            ("stopwatch" | "add-key" | "prev-key" | "next-key" | "graph-prop", "click") => self.prop_button(ui, widgets, model, name, a),
            ("bar", _) if drag => self.bar_drag(ui, widgets, model, a),
            // keys
            ("key", "press") => self.key_press(ui, widgets, model, a),
            ("key", "click") => self.key_click(ui, model, a),
            ("key", _) if drag => self.key_drag(ui, widgets, model, a),
            // the keys of the graph are drawn: the press finds the one under the pointer
            ("graph", "press") => self.graph_press(ui, widgets, model, a),
            ("graph", "click") if self.graph.grab.is_some() => self.key_click(ui, model, a),
            ("graph", _) if drag && self.graph.grab.is_some() => self.key_drag(ui, widgets, model, a),
            ("graph-handle", _) if drag => self.handle_drag(ui, widgets, model, a),
            ("lanes" | "graph", "click") => self.background_click(ui, model, a),
            ("lanes" | "graph", _) if drag => self.marquee_drag(ui, model, a),
            ("delete-keys", "click") => self.delete_keys(ui, widgets, model),
            (n, "click") if n.starts_with("interp-") => self.interp_command(ui, widgets, model, n),
            _ => Ok(()),
        }
    }

    // ---- frames -----------------------------------------------------------

    /// Call once per frame after `Ui::update` and `Widgets::frame`: the
    /// waveforms, film strips and curves follow the zoom, the size and the
    /// theme, and while keys, a clip, the work area or the playhead are
    /// dragged past the edge of the view, the view scrolls (the model
    /// changes with it). Returns true if something changed: draw another
    /// frame.
    pub fn frame(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline) -> bool {
        let before = ui.context().paint_version();
        let scrolled = self.auto_scroll(ui, widgets, model);
        self.sync_scroll(ui);
        let mut drawn = self.clips_frame(ui, model);
        drawn |= self.graph_frame(ui, model);
        drawn |= self.parts_frame(ui, widgets, model);
        scrolled || drawn || ui.context().paint_version() != before
    }

    // ---- time and pixels --------------------------------------------------

    /// The axis of a model: its frames, all in view, and a small margin
    /// after the end. There is no margin before the start: the view never
    /// shows time before it.
    fn axis_of(model: &Timeline) -> TimeAxis {
        let margin = model.duration() * 0.012;
        TimeAxis::new(model.start, model.end + margin, MIN_SPAN)
    }

    /// Where a frame is inside a `tl-scaled` box, in percent of its width.
    fn percent(&self, frame: f64) -> f32 {
        (self.axis.fraction(frame) * 100.0) as f32
    }

    /// The part of the window that shows time: lanes or graph.
    fn view_rect(&self, ui: &Ui) -> Rect {
        screen_rect(ui, self.n.view).unwrap_or(Rect::new(0.0, 0.0, 1000.0, 300.0))
    }

    fn pixels_per_frame(&self, ui: &Ui) -> f64 {
        self.axis.pixels_per_unit(self.view_rect(ui).width as f64)
    }

    /// The frame at window x (also outside the view).
    fn frame_at(&self, ui: &Ui, x: f32) -> f64 {
        let view = self.view_rect(ui);
        self.axis.position_at((x - view.x) as f64, view.width as f64)
    }

    /// Frames from where a drag in time began to the pointer now. It
    /// follows the view when it zooms or scrolls during the drag.
    fn drag_frames(&self, ui: &Ui, a: &Action) -> f64 {
        self.frame_at(ui, a.x) - self.drag_origin
    }

    /// The window x of a frame.
    fn x_of(&self, view: Rect, frame: f64) -> f32 {
        view.x + self.axis.pixel_of(frame, view.width as f64) as f32
    }

    /// Place everything that depends on the timeline's first and last frame.
    fn apply_range(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        let [before, after] = self.n.shades;
        ui.set(before, atoms::WIDTH, Length::percent(self.percent(model.start)))?;
        ui.set(after, atoms::LEFT, Length::percent(self.percent(model.end)))
    }

    /// Show the layers or the graph.
    fn show_mode(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let graph = self.mode == Mode::Graph;
        ui.set_class(self.n.view, "tl-show-graph", graph)?;
        ui.set(self.n.mode_buttons[0], atoms::CHECKED, !graph)?;
        ui.set(self.n.mode_buttons[1], atoms::CHECKED, graph)
    }

    /// The flags of the timeline's markers, in the strip under the ruler.
    fn sync_markers(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        while self.n.markers.len() > model.markers.len() {
            ui.destroy(self.n.markers.pop().unwrap())?;
        }
        while self.n.markers.len() < model.markers.len() {
            let flag = tree::add(ui, self.n.strip_time, usize::MAX, "button", "tl-marker")?;
            tree::icon(ui, flag, 0, "tl-marker", "")?;
            ui.set(flag, atoms::ON_DRAG, "timeline:marker")?;
            self.n.markers.push(flag);
        }
        for (i, m) in model.markers.iter().enumerate() {
            self.place_marker(ui, model, i)?;
            ui.set(self.n.markers[i], atoms::COLOR, renderfi::Color(m.color))?;
            ui.set(self.n.markers[i], self.a.tooltip, m.name.as_str())?;
        }
        Ok(())
    }

    /// Put the flag of marker `i` at its time.
    fn place_marker(&mut self, ui: &mut Ui, model: &Timeline, i: usize) -> Result<(), Error> {
        ui.set(self.n.markers[i], atoms::LEFT, Length::percent(self.percent(model.markers[i].time)))
    }

    fn event(&mut self, e: Event) {
        // one of a kind per batch is enough
        if self.events.last() != Some(&e) {
            self.events.push(e);
        }
    }

    // ---- undo -------------------------------------------------------------

    /// A change of these parts begins (a click, or the start of a drag).
    fn begin_edit(&mut self, model: &Timeline, label: &'static str, targets: &[Target]) {
        self.edit = Some(Edit::begin(label, model, targets));
    }

    /// The change is done: send it for undo, unless it changed nothing.
    fn end_edit(&mut self, model: &Timeline) {
        if let Some(mut edit) = self.edit.take() {
            edit.finish(model);
            if !edit.is_noop() {
                self.events.push(Event::Edit(edit));
            }
        }
    }

    /// Escape during a drag: put back what the drag changed.
    fn cancel_edit(&mut self, model: &mut Timeline) {
        if let Some(edit) = self.edit.take() {
            edit.revert(model);
        }
    }

    // ---- the switches of the whole timeline -------------------------------

    fn sync_switches(&mut self, ui: &mut Ui, model: &Timeline) -> Result<(), Error> {
        for (&node, on) in self.n.switches.iter().zip([model.hide_shy, model.frame_blending, model.motion_blur]) {
            ui.set(node, atoms::CHECKED, on)?;
        }
        Ok(())
    }

    /// A tool button: hide shy layers, frame blending, motion blur.
    fn toggle_switch(&mut self, ui: &mut Ui, widgets: &Widgets, model: &mut Timeline, switch: Switch) -> Result<(), Error> {
        let label = match switch {
            Switch::HideShy => "timeline.undo.hide-shy",
            Switch::FrameBlending => "timeline.undo.frame-blending",
            Switch::MotionBlur => "timeline.undo.motion-blur",
        };
        self.begin_edit(model, label, &[Target::Timeline]);
        let flag = match switch {
            Switch::HideShy => &mut model.hide_shy,
            Switch::FrameBlending => &mut model.frame_blending,
            Switch::MotionBlur => &mut model.motion_blur,
        };
        *flag = !*flag;
        self.end_edit(model);
        self.events.push(Event::SwitchChanged(switch));
        self.sync_switches(ui, model)?;
        if switch == Switch::HideShy {
            self.rebuild_rows(ui, widgets, model)?;
            self.graph_sync(ui, model)?;
        }
        Ok(())
    }
}
