//! rf-profiler: a viewer for `rf-trace`, made with renderfi, that lives in
//! the app it measures.
//!
//! ```no_run
//! use renderfi::{Input, Ui};
//! let mut ui = Ui::new();
//! // ... the app's own UI ...
//! let mut profiler = rf_profiler::Profiler::new(&mut ui).unwrap();
//! // in the event loop, before the app looks at an input event:
//! # let input = Input::PointerLeave;
//! if profiler.event(&mut ui, &input) {
//!     // the profiler used it (its shortcut, or it is open over the app)
//! }
//! // once per loop turn, before `ui.needs_render`:
//! let redraw = profiler.frame(&mut ui);
//! ```
//!
//! Ctrl+Shift+P opens it over the app ([`Options::hotkey`]). With
//! [`Profiler::mount`] it is a panel inside a node of the app instead (a
//! dock panel); then give it the app's actions with [`Profiler::handle`].
//!
//! # What it shows
//!
//! - **Frame bars**: the last frames as bars of CPU time (colored by the
//!   120 and 60 fps budgets) and GPU time. A click selects a frame, a drag
//!   a range. A click on the one selected frame follows the newest again.
//! - **Flame chart** of the selected frames: one lane per thread, the GPU
//!   lane, and the viewer's own lane. Ctrl+wheel zooms at the pointer, a
//!   drag pans, the wheel scrolls the lanes, Shift+wheel pans. Hover shows
//!   name, duration, self time and thread. A click makes all zones of that
//!   name stand out.
//! - **Zone table**: count, total, average, max and self time per zone
//!   name. A click on a title sorts, the filter box narrows, a click on a
//!   row makes its zones stand out in the flame chart.
//! - **Counters**: one small graph per counter.
//! - **Pause**, **Capture** (freeze the last seconds), **Save** and
//!   **Load** (binary captures), **Export JSON** (Chrome trace events, for
//!   Perfetto).
//!
//! # Cost
//!
//! Tracing is on only while the viewer is open (or always, with
//! [`Options::background`]); closed, the profiler costs one branch per
//! call. The viewer's own work (gathering records, painting its widgets,
//! its input) runs on a trace lane called "profiler" of kind
//! `LaneKind::Tool`: it shows in the flame chart, and the frame bars leave
//! it out of the app's CPU time.
//!
//! # Parts
//!
//! - [`flame`]: the flame chart drawing and hit testing over any
//!   [`flame::FlameSource`] and an `rf_timeline::TimeAxis`. Reusable.
//! - [`model`]: frames, selection, table rows. No UI.
//! - `widgets`: the four native widgets (`profiler-bars`, `profiler-flame`,
//!   `profiler-table`, `profiler-counters`).

pub mod flame;
pub mod model;
mod widgets;

pub use model::{Column, FrameStat, Hit, ZoneStat};

/// Where the frame bars are: the index of the first bar on show and the
/// width of a bar, for `count` bars in a widget `width` pixels wide.
pub fn bar_layout(count: usize, width: f32) -> (usize, f32) {
    widgets::Bars::fit(count, width)
}

use model::Model;
use renderfi::{Action, Error, Input, Key, Modifiers, NodeId, Ui, atoms};
use rf_trace::{Capture, Lane, LaneKind};
use rf_widgets::Widgets;
use rf_widgets::tree::{find_class, show};
use std::sync::{Arc, Mutex};
use widgets::{Shared, tool_scope};

/// The default look: `ui.set_stylesheet("rf-profiler", STYLE)` (done by
/// [`Profiler::new`]). It uses the theme variables of rf-widgets.
pub const STYLE: &str = include_str!("profiler.css");

/// Every action with this prefix belongs to [`Profiler::handle`].
pub const ACTION_PREFIX: &str = "rf-profiler:";

/// Seconds between two refreshes of the live view. The view is not
/// refreshed with every frame, so that watching costs the app little.
const REFRESH: f64 = 0.1;

const MARKUP: &str = r##"
<box class="pf-outer">
  <box class="pf-window">
    <box class="pf-bar">
      <text class="pf-title">Profiler</text>
      <box class="pf-dot"/>
      <text class="pf-state">live</text>
      <button class="pf-btn pf-pause" on-click="rf-profiler:pause"><text class="pf-pause-text">Pause</text></button>
      <button class="pf-btn" on-click="rf-profiler:capture"><text>Capture</text></button>
      <box class="pf-sep"/>
      <input class="pf-field pf-path" text="capture.rftrace"/>
      <button class="pf-btn" on-click="rf-profiler:save"><text>Save</text></button>
      <button class="pf-btn" on-click="rf-profiler:load"><text>Load</text></button>
      <button class="pf-btn" on-click="rf-profiler:export"><text>Export JSON</text></button>
      <text class="pf-status"></text>
      <box class="pf-grow"/>
      <text class="pf-hint">Ctrl+wheel zooms · drag pans · click a bar or a zone</text>
      <button class="pf-btn pf-close" on-click="rf-profiler:close"><text>×</text></button>
    </box>
    <box class="pf-label"><text class="pf-name">Frames</text><text>CPU and GPU time per frame; click to select, drag for a range</text></box>
    <profiler-bars class="pf-bars"/>
    <box class="pf-rule"/>
    <time-ruler class="pf-ruler" format="time" fps="1000000000" start="0" end="1"/>
    <profiler-flame class="pf-flame"/>
    <box class="pf-rule"/>
    <box class="pf-bottom">
      <box class="pf-pane pf-zones">
        <box class="pf-label"><text class="pf-name">Zones</text><text class="pf-scope">in the frames on show</text><box class="pf-grow"/><input class="pf-field pf-filter" placeholder="Filter" on-change="rf-profiler:filter"/></box>
        <profiler-table class="pf-table"/>
      </box>
      <box class="pf-divider"/>
      <box class="pf-pane pf-graphs">
        <box class="pf-label"><text class="pf-name">Counters</text><text>over the frames above</text></box>
        <profiler-counters class="pf-counters"/>
      </box>
    </box>
  </box>
</box>"##;

/// A key with its modifiers.
#[derive(Clone, Debug, PartialEq)]
pub struct Hotkey {
    pub key: Key,
    pub mods: Modifiers,
}

/// How a profiler behaves.
#[derive(Clone, Debug)]
pub struct Options {
    /// Opens and closes the viewer. Default: Ctrl+Shift+P. `None`: no shortcut.
    pub hotkey: Option<Hotkey>,
    /// Seconds of trace to keep.
    pub keep_seconds: f64,
    /// Record also while the viewer is closed, so that opening it shows
    /// what just happened. Costs about 15 ns per zone all the time.
    /// Default: only when the environment variable `RF_PROFILE` is `1`.
    pub background: bool,
    /// The file name in the path field.
    pub path: String,
    /// Open the viewer at the first [`Profiler::frame`]. Default: when
    /// `RF_PROFILE` is `open` (which also records from the start).
    pub open_at_start: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            hotkey: Some(Hotkey { key: Key::Char('p'), mods: Modifiers { ctrl: true, shift: true, ..Modifiers::default() } }),
            keep_seconds: 10.0,
            background: std::env::var("RF_PROFILE").is_ok_and(|v| v == "1" || v == "open"),
            path: "capture.rftrace".into(),
            open_at_start: std::env::var("RF_PROFILE").is_ok_and(|v| v == "open"),
        }
    }
}

/// The nodes of the viewer.
#[derive(Clone, Copy)]
struct Nodes {
    outer: NodeId,
    bars: NodeId,
    flame: NodeId,
    table: NodeId,
    counters: NodeId,
    ruler: NodeId,
    dot: NodeId,
    state: NodeId,
    pause_text: NodeId,
    status: NodeId,
    path: NodeId,
}

/// The profiler of one `Ui`. See the crate text.
pub struct Profiler {
    shared: Arc<Shared>,
    options: Options,
    nodes: Option<Nodes>,
    /// The node the viewer is a panel of. `None`: an overlay over the app.
    parent: Option<NodeId>,
    open: bool,
    paused: bool,
    /// The model version the nodes show.
    seen: u64,
    /// `Ui::now` of the last refresh of the live view.
    refreshed: f64,
    status: String,
    /// Only to keep the ruler's ticks in line (`Widgets::sync`); the
    /// app's own `Widgets`, if it has one, is not needed.
    ruler_sync: Widgets,
}

impl Profiler {
    /// A profiler with the default options. Registers its node types and
    /// its stylesheet (and the rf-widgets types, if the app has not).
    pub fn new(ui: &mut Ui) -> Result<Profiler, Error> {
        Profiler::with_options(ui, Options::default())
    }

    pub fn with_options(ui: &mut Ui, options: Options) -> Result<Profiler, Error> {
        if rf_widgets::tree::type_id(ui, "time-ruler").is_err() {
            rf_widgets::register(ui)?;
        }
        let shared = Arc::new(Shared { model: Mutex::new(Model::new(options.keep_seconds)), lane: Mutex::new(Lane::new("profiler", LaneKind::Tool)) });
        widgets::register(ui, &shared)?;
        ui.set_stylesheet("rf-profiler", STYLE).map_err(|_| Error::InvalidArgument("the profiler stylesheet does not parse"))?;
        if options.background {
            rf_trace::set_enabled(true);
        }
        let ruler_sync = Widgets::new(ui)?;
        Ok(Profiler { shared, options, nodes: None, parent: None, open: false, paused: false, seen: u64::MAX, refreshed: f64::MIN, status: String::new(), ruler_sync })
    }

    /// Show the viewer as a panel inside `parent` (a dock panel, a side
    /// bar) instead of over the whole app. It fills `parent`. The app's
    /// input then reaches it through the `Ui` as usual; pass the actions
    /// to [`Profiler::handle`].
    pub fn mount(&mut self, ui: &mut Ui, parent: NodeId) -> Result<(), Error> {
        if let Some(n) = self.nodes.take() {
            ui.destroy(n.outer)?;
        }
        self.parent = Some(parent);
        self.open(ui)
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// True when the viewer lies over the app and takes all input.
    pub fn is_modal(&self) -> bool {
        self.open && self.parent.is_none()
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    fn build(&mut self, ui: &mut Ui) -> Result<Nodes, Error> {
        if let Some(n) = self.nodes.filter(|n| ui.context().node(n.outer).is_some()) {
            return Ok(n);
        }
        let outer = ui.load_markup(MARKUP).map_err(|_| Error::InvalidArgument("the profiler markup does not load"))?;
        let parent = self.parent.or(ui.context().root()).ok_or(Error::InvalidArgument("the UI has no root node to show the profiler in"))?;
        ui.add_class(outer, if self.parent.is_some() { "pf-docked" } else { "pf-backdrop" })?;
        ui.append_child(parent, outer)?;
        let part = |class: &str| find_class(ui, outer, class).ok_or(Error::InvalidArgument("a part of the profiler is missing"));
        let nodes = Nodes {
            outer,
            bars: part("pf-bars")?,
            flame: part("pf-flame")?,
            table: part("pf-table")?,
            counters: part("pf-counters")?,
            ruler: part("pf-ruler")?,
            dot: part("pf-dot")?,
            state: part("pf-state")?,
            pause_text: part("pf-pause-text")?,
            status: part("pf-status")?,
            path: part("pf-path")?,
        };
        ui.set(nodes.path, atoms::TEXT, self.options.path.as_str())?;
        self.ruler_sync.sync(ui, nodes.ruler)?;
        self.nodes = Some(nodes);
        Ok(nodes)
    }

    /// Show the viewer and start recording.
    pub fn open(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let nodes = self.build(ui)?;
        show(ui, nodes.outer, true)?;
        if !self.open {
            self.open = true;
            if !rf_trace::enabled() {
                // nothing was recorded while closed: start a new picture
                self.shared.model().collector.clear();
                rf_trace::set_enabled(true);
            }
            self.seen = u64::MAX;
            self.refreshed = f64::MIN;
        }
        Ok(())
    }

    /// Hide the viewer. Recording stops unless [`Options::background`] is set.
    pub fn close(&mut self, ui: &mut Ui) {
        if !self.open {
            return;
        }
        self.open = false;
        if let Some(n) = self.nodes {
            let _ = show(ui, n.outer, false);
        }
        if self.paused {
            self.paused = false;
            self.shared.model().unfreeze();
        }
        if !self.options.background {
            rf_trace::set_enabled(false);
        }
    }

    pub fn toggle(&mut self, ui: &mut Ui) -> Result<(), Error> {
        if self.open {
            self.close(ui);
            Ok(())
        } else {
            self.open(ui)
        }
    }

    /// Give the profiler an input event before the app uses it. Returns
    /// true when the profiler used it: its shortcut, or any input while it
    /// lies over the app.
    pub fn event(&mut self, ui: &mut Ui, input: &Input) -> bool {
        if let (Input::Key { key, pressed: true, mods }, Some(hotkey)) = (input, &self.options.hotkey)
            && *mods == hotkey.mods
            && same_key(key, &hotkey.key)
        {
            let toggled = self.toggle(ui);
            debug_assert!(toggled.is_ok(), "profiler: {toggled:?}");
            return true;
        }
        if !self.is_modal() {
            return false;
        }
        let shared = self.shared.clone();
        tool_scope!(shared, "profiler.input");
        if matches!(input, Input::Key { key: Key::Escape, pressed: true, .. }) && ui.editing().is_none() {
            self.close(ui);
            return true;
        }
        for action in ui.input(input.clone()) {
            self.handle(ui, &action);
        }
        true
    }

    /// Run one of the viewer's own actions (names that start with
    /// [`ACTION_PREFIX`]). Returns false for other actions. Only needed
    /// when the viewer is mounted as a panel: over the app it gets its
    /// actions itself.
    pub fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let Some(name) = a.name.strip_prefix(ACTION_PREFIX) else { return false };
        let shared = self.shared.clone();
        tool_scope!(shared, "profiler.action");
        let text = |ui: &Ui, node: NodeId| ui.get(node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let path = self.nodes.map(|n| text(ui, n.path)).unwrap_or_default();
        match (name, a.event) {
            ("pause", "click") => self.set_paused(!self.paused),
            ("capture", "click") => {
                self.set_paused(true);
                let m = self.shared.model();
                let (zones, range) = (m.capture().zone_count(), m.capture().time_range().unwrap_or((0, 0)));
                self.status = format!("captured {} with {zones} zones", model::duration_text(range.1 - range.0));
            }
            ("save", "click") => {
                let saved = self.shared.model().capture().save(&path);
                self.status = match saved {
                    Ok(()) => format!("saved {path}"),
                    Err(e) => format!("cannot save {path}: {e}"),
                };
            }
            ("load", "click") => match Capture::load(&path) {
                Ok(capture) => {
                    self.load_capture(capture);
                    self.status = format!("loaded {path}");
                }
                Err(e) => self.status = format!("cannot load {path}: {e}"),
            },
            ("export", "click") => {
                let json = std::path::Path::new(&path).with_extension("json");
                let saved = self.shared.model().capture().export_chrome_json(&json);
                self.status = match saved {
                    Ok(()) => format!("exported {} (open it in ui.perfetto.dev)", json.display()),
                    Err(e) => format!("cannot write {}: {e}", json.display()),
                };
            }
            ("filter", _) => self.shared.model().set_filter(&text(ui, a.node)),
            ("close", "click") => self.close(ui),
            _ => {}
        }
        self.shared.model().touch();
        true
    }

    /// Once per turn of the app's loop, before `Ui::needs_render`: gather
    /// what was recorded and bring the viewer up to date. Returns true
    /// when the picture changed. Costs one branch while the viewer is
    /// closed (and nothing is recorded in the background).
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        if !self.open && !self.options.background {
            return false;
        }
        if std::mem::take(&mut self.options.open_at_start) {
            let opened = self.open(ui);
            debug_assert!(opened.is_ok(), "profiler: {opened:?}");
        }
        let shared = self.shared.clone();
        tool_scope!(shared, "profiler.frame");
        if !self.paused {
            let mut m = self.shared.model();
            let new = m.collector.collect() > 0;
            let now = ui.now();
            // (a clock set back by a test counts as time passed)
            if self.open && new && (now - self.refreshed >= REFRESH || now < self.refreshed) {
                rf_trace::zone!("profiler.refresh");
                self.refreshed = now;
                m.refresh(false);
            }
        }
        self.open && self.sync(ui)
    }

    /// Make the nodes show the model. True if something changed.
    fn sync(&mut self, ui: &mut Ui) -> bool {
        let Some(n) = self.nodes else { return false };
        let mut m = self.shared.model();
        // the flame chart's grid follows the ruler's labels (after a resize too)
        if let Some(grid) = rf_widgets::ruler::steps(ui, n.ruler)
            && grid != m.grid
        {
            m.grid = grid;
            m.touch();
        }
        if m.version == self.seen {
            return false;
        }
        self.seen = m.version;
        let (start, end) = m.axis.view();
        let origin = m.origin;
        let state = if !self.paused {
            "live".to_string()
        } else {
            let range = m.capture().time_range().unwrap_or((0, 0));
            format!("paused · {}", model::duration_text(range.1 - range.0))
        };
        drop(m);
        let set = (|| {
            ui.set(n.ruler, "start", start - origin)?;
            ui.set(n.ruler, "end", end - origin)?;
            self.ruler_sync.sync(ui, n.ruler)?;
            ui.set_class(n.dot, "paused", self.paused)?;
            ui.set(n.state, atoms::TEXT, state)?;
            ui.set(n.pause_text, atoms::TEXT, if self.paused { "Resume" } else { "Pause" })?;
            ui.set(n.status, atoms::TEXT, self.status.as_str())
        })();
        debug_assert!(set.is_ok(), "profiler: {set:?}");
        // a new zoom may mean other ruler steps
        if let Some(grid) = rf_widgets::ruler::steps(ui, n.ruler) {
            self.shared.model().grid = grid;
        }
        ui.with_native::<widgets::Bars, _>(n.bars, |_, cx| cx.request_repaint());
        ui.with_native::<widgets::Flame, _>(n.flame, |_, cx| cx.request_repaint());
        ui.with_native::<widgets::Table, _>(n.table, |_, cx| cx.request_repaint());
        ui.with_native::<widgets::Counters, _>(n.counters, |_, cx| cx.request_repaint());
        true
    }

    /// Pause: the viewer keeps what it has and recording stops. Resume
    /// starts a new live picture.
    pub fn set_paused(&mut self, paused: bool) {
        if paused == self.paused {
            return;
        }
        self.paused = paused;
        self.status.clear();
        let mut m = self.shared.model();
        if paused {
            m.collector.collect();
            let capture = m.collector.capture().clone();
            m.freeze(capture);
        } else {
            m.collector.skip(); // what the app did while paused is not shown
            m.unfreeze();
        }
    }

    /// Show a capture (a loaded file, a capture made by hand). The viewer is paused.
    pub fn load_capture(&mut self, capture: Capture) {
        self.paused = true;
        self.shared.model().freeze(capture);
    }

    /// A copy of the capture on show.
    pub fn capture(&self) -> Capture {
        self.shared.model().capture().clone()
    }

    // ---- what the viewer shows (for apps and tests) -------------------------------

    /// The frames of the bar graph, oldest first.
    pub fn bars(&self) -> Vec<FrameStat> {
        self.shared.model().bars.clone()
    }

    /// The selected frames: the first and last frame index.
    pub fn selection(&self) -> Option<(u64, u64)> {
        self.shared.model().selection
    }

    /// Select the frames from index `first` to `last`; `None` follows the newest frame.
    pub fn select(&mut self, frames: Option<(u64, u64)>) {
        let mut m = self.shared.model();
        match frames {
            Some((a, b)) => m.select(a, b),
            None => m.clear_selection(),
        }
    }

    /// The time the flame chart shows, in nanoseconds of the capture.
    pub fn view(&self) -> (f64, f64) {
        self.shared.model().axis.view()
    }

    /// The table rows as shown: filtered and sorted.
    pub fn rows(&self) -> Vec<ZoneStat> {
        self.shared.model().rows.clone()
    }

    /// The table's sort column, and whether the largest value comes first.
    pub fn sort(&self) -> (Column, bool) {
        self.shared.model().sort
    }

    /// The zone under the pointer in the flame chart.
    pub fn hovered(&self) -> Option<Hit> {
        self.shared.model().hover
    }

    /// The zone name that stands out (chosen in the table or the flame chart).
    pub fn highlighted(&self) -> Option<String> {
        let m = self.shared.model();
        m.highlight.map(|id| m.capture().name(id).to_string())
    }

    /// A part of the viewer, once it was opened: `"bars"`, `"flame"`,
    /// `"table"`, `"counters"`, `"ruler"`, or `"window"` for all of it.
    pub fn node(&self, part: &str) -> Option<NodeId> {
        let n = self.nodes?;
        Some(match part {
            "bars" => n.bars,
            "flame" => n.flame,
            "table" => n.table,
            "counters" => n.counters,
            "ruler" => n.ruler,
            "window" => n.outer,
            _ => return None,
        })
    }
}

/// Letters match in both cases: with Shift held the key may arrive as `P`.
fn same_key(a: &Key, b: &Key) -> bool {
    match (a, b) {
        (Key::Char(x), Key::Char(y)) => x.eq_ignore_ascii_case(y),
        _ => a == b,
    }
}
