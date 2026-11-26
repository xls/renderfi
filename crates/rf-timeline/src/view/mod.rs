//! [`TimelineView`]: the UI of a [`Timeline`].
//!
//! The parts, each in its own file:
//! - `rows`: the layer list on the left and the lanes with bars and keys.
//! - `keys`: selecting, dragging and changing keyframes.
//! - `nav`: zoom, pan, the navigator, the playhead and the work area.
//! - `clips`: waveforms and film strips.
//! - `graph`: the graph editor.

mod clips;
mod graph;
mod keys;
mod nav;
mod rows;

use crate::model::Timeline;
use renderfi::{Action, Atom, Error, Input, Length, NodeId, Rect, Ui, atoms};
use rf_widgets::Widgets;
use rf_widgets::tree::{self, find_class, inside, screen_rect};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

/// What the right side shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Layer bars, clips and keyframes (a dope sheet).
    Layers,
    /// The value curves of the selected properties.
    Graph,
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
    /// Zoom or pan: see [`TimelineView::view_range`].
    ViewChanged,
    ModeChanged(Mode),
}

/// Makes the names of drawings and images different for every view.
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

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
    /// The frames at the left and right edge.
    view: (f64, f64),
    /// The frames the view can scroll over: the timeline and a small margin.
    range: (f64, f64),
    graph: graph::Graph,
    drag: Option<Drag>,
    events: Vec<Event>,
    /// Text of the search field, lower case.
    filter: String,
    /// Keys snap to the playhead, markers and the work area while dragged.
    snap: bool,
    /// Images given to the UI: (track, count), so they are set once.
    images: Vec<(usize, usize)>,
}

const SKELETON: &str = include_str!("skeleton.rfml");

impl TimelineView {
    /// Build the timeline inside `node` (a `<timeline>` from markup, or
    /// any empty box) and show `model`. Call [`crate::register`] before.
    pub fn new(ui: &mut Ui, widgets: &Widgets, node: NodeId, model: &Timeline) -> Result<TimelineView, Error> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        // the splitter finds the left side by id
        let markup = SKELETON.replace("{id}", &id.to_string());
        let inner = ui.load_markup(&markup).map_err(|_| Error::InvalidArgument("the timeline markup does not load: call rf_widgets::register and rf_timeline::register first"))?;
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
            scaled,
            markers: Vec::new(),
        };
        tree::show(ui, n.marquee, false)?;
        let graph = graph::Graph::new(ui, node, id)?;
        let mut view = TimelineView {
            id,
            a,
            n,
            rows: Vec::new(),
            row_of: HashMap::new(),
            mode: Mode::Layers,
            view: (model.start, model.end),
            range: (model.start, model.end),
            graph,
            drag: None,
            events: Vec::new(),
            filter: String::new(),
            snap: true,
            images: Vec::new(),
        };
        view.range = view.range_of(model);
        view.view = view.range;
        view.sync(ui, widgets, model)?;
        view.show_mode(ui)?;
        Ok(view)
    }

    // ---- the app's side ---------------------------------------------------

    /// Show the model again after the app changed it (tracks, keys,
    /// times, markers, selection). The zoom and the scroll place stay.
    pub fn sync(&mut self, ui: &mut Ui, widgets: &Widgets, model: &Timeline) -> Result<(), Error> {
        self.range = self.range_of(model);
        ui.set(self.n.ruler, self.a.min, model.start)?;
        ui.set(self.n.ruler, self.a.max, model.end)?;
        ui.set(self.n.ruler, self.a.fps, model.fps)?;
        self.rebuild_rows(ui, widgets, model)?;
        self.sync_markers(ui, model)?;
        self.apply_range(ui, model)?;
        let (start, end) = self.view;
        self.set_view(ui, widgets, start, end)?;
        self.apply_work_area(ui, model)?;
        self.apply_playhead(ui, widgets, model)?;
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

    /// The frames at the left and right edge of the view.
    pub fn view_range(&self) -> (f64, f64) {
        self.view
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
        if let Input::Wheel { dx, dy } = event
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
            ("snap", "click") => {
                self.snap = !self.snap;
                ui.set(self.n.snap, atoms::CHECKED, self.snap)
            }
            ("fit", "click") => {
                self.graph.fit = true;
                self.graph_sync(ui, model)
            }
            ("nav" | "nav-start" | "nav-end", _) if drag => self.nav_drag(ui, widgets, name, a),
            ("nav-jump", "press") if a.button == 0 && a.target == a.node => self.nav_jump(ui, widgets, a),
            ("work" | "work-start" | "work-end", _) if drag => self.work_drag(ui, model, name, a),
            // rows
            ("row", "click") => self.row_click(ui, model, a),
            ("twirl", "click" | "double-click") => self.twirl(ui, widgets, model, a),
            ("visible" | "audible" | "solo" | "locked", "click") => self.switch(ui, model, name, a),
            ("mode" | "matte" | "parent" | "transparency", "change") => self.track_choice(ui, model, name, a),
            ("value", "change") => self.value_changed(ui, widgets, model, a),
            ("stopwatch" | "add-key" | "prev-key" | "next-key" | "graph-prop", "click") => self.prop_button(ui, widgets, model, name, a),
            ("bar", _) if drag => self.bar_drag(ui, widgets, model, a),
            // keys
            ("key" | "graph-key", "press") => self.key_press(ui, widgets, model, a),
            ("key" | "graph-key", "click") => self.key_click(ui, model, a),
            ("key" | "graph-key", _) if drag => self.key_drag(ui, widgets, model, a),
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
    /// theme. Returns true if something changed: draw another frame.
    pub fn frame(&mut self, ui: &mut Ui, model: &Timeline) -> bool {
        let before = ui.context().paint_version();
        self.sync_scroll(ui);
        let mut drawn = self.clips_frame(ui, model);
        drawn |= self.graph_frame(ui, model);
        drawn || ui.context().paint_version() != before
    }

    // ---- time and pixels --------------------------------------------------

    fn range_of(&self, model: &Timeline) -> (f64, f64) {
        let margin = model.duration() * 0.012;
        (model.start - margin, model.end + margin)
    }

    /// Where a frame is inside a `tl-scaled` box, in percent of its width.
    fn percent(&self, frame: f64) -> f32 {
        ((frame - self.range.0) / (self.range.1 - self.range.0) * 100.0) as f32
    }

    /// The part of the window that shows time: lanes or graph.
    fn view_rect(&self, ui: &Ui) -> Rect {
        screen_rect(ui, self.n.view).unwrap_or(Rect::new(0.0, 0.0, 1000.0, 300.0))
    }

    fn pixels_per_frame(&self, ui: &Ui) -> f64 {
        (self.view_rect(ui).width.max(1.0) as f64) / (self.view.1 - self.view.0)
    }

    /// The frame at a window x (not rounded).
    fn frame_at(&self, ui: &Ui, x: f32) -> f64 {
        let r = self.view_rect(ui);
        self.view.0 + ((x - r.x) / r.width.max(1.0)) as f64 * (self.view.1 - self.view.0)
    }

    /// The window x of a frame.
    fn x_of(&self, view: Rect, frame: f64) -> f32 {
        view.x + ((frame - self.view.0) / (self.view.1 - self.view.0)) as f32 * view.width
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
            self.n.markers.push(flag);
        }
        for (&flag, m) in self.n.markers.iter().zip(&model.markers) {
            ui.set(flag, atoms::LEFT, Length::percent(self.percent(m.time)))?;
            ui.set(flag, atoms::COLOR, renderfi::Color(m.color))?;
            ui.set(flag, self.a.tooltip, m.name.as_str())?;
        }
        Ok(())
    }

    fn event(&mut self, e: Event) {
        // one of a kind per batch is enough
        if self.events.last() != Some(&e) {
            self.events.push(e);
        }
    }
}
