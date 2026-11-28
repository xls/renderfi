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
//!     // the profiler used it (its shortcut, or input over the viewer)
//! }
//! // once per loop turn, before `ui.needs_render`:
//! let redraw = profiler.frame(&mut ui);
//! // draw the frame with the viewer on top: `Profiler::overlay`
//! // (`rf_app::tools::install` does all of this for an app)
//! ```
//!
//! # Three places ([`Mode`])
//!
//! - **Over the app** ([`Mode::Overlay`], the default): drawn into the
//!   app's frame, over the lower part of its window.
//! - **A panel** ([`Mode::Panel`]): with [`Profiler::mount`] it is a panel
//!   inside a node of the app (a dock panel); then give it the app's
//!   actions with [`Profiler::handle`].
//! - **Its own window** ([`Mode::Window`]): a top-level window of the
//!   app's process. This crate has no OS code: rf-app (`rf_app::tools`)
//!   makes the window and feeds it ([`Profiler::window_event`],
//!   [`Profiler::window_frame`]).
//!
//! The viewer moves between them at any time and keeps what it shows (the
//! capture, the selection, the zoom, pause): [`Profiler::set_mode`], the
//! toolbar's Detach and Attach buttons, or the app's menu.
//!
//! Ctrl+Shift+P ([`Options::hotkey`]) shows and hides the viewer where it
//! is ([`Profiler::mode`]; at the start [`Options::mode`]). It never moves
//! it. A panel that is hidden this way is the app's to remove
//! ([`Profiler::is_docked`] while not [`Profiler::is_open`]).
//!
//! # Over the app
//!
//! Over the app the viewer is a UI of its own: its nodes, its styles, its
//! layout and its drawing are not the app's, and its work is recorded on
//! the profiler's own trace lanes. The renderer draws the app's display
//! list and then the viewer's into the same frame ([`Profiler::overlay`]).
//! So the app's numbers are exactly the app's.
//!
//! The viewer covers the lower part of the window and the app keeps
//! working above it: the viewer takes the pointer only over its own area,
//! and the keys after a click into it (a click into the app gives them
//! back). With [`Options::modal`] it covers the whole window and takes all
//! input instead.
//!
//! # What it shows
//!
//! - **Frame bars**: the last frames as bars of CPU time (colored by the
//!   120 and 60 fps budgets) and GPU time. A click selects a frame, a drag
//!   a range. A click on the one selected frame follows the newest again.
//!   GPU time is the GPU work each frame submitted, also when it ran during
//!   a later frame (vsync).
//! - **Flame chart** of the selected frames: one lane per thread, the GPU
//!   lane, and the viewer's own lanes. Ctrl+wheel zooms at the pointer, a
//!   drag pans, the wheel scrolls the lanes, Shift+wheel pans. Hover shows
//!   name, duration, self time and thread. A click makes all zones of that
//!   name stand out.
//! - **Zone table**: count, total, average, max and self time per zone
//!   name. A click on a title sorts, the filter box narrows, a click on a
//!   row makes its zones stand out in the flame chart.
//! - **Counters**: one small graph per counter; hover shows the value and
//!   the time.
//! - **Memory**: the app's memory by category (`Ui::memory_usage`) with
//!   bytes, peak, change since the viewer opened and count, a graph of the
//!   total (and of the heap, when counted) over time, and leak hints:
//!   categories that only grew while the app was idle. **Snapshot** keeps
//!   the memory with details (nodes by type, images by name); **Diff**
//!   shows what grew since. **Allocs** lists the allocations per zone in
//!   the frames on show (rf-trace's feature `alloc`, with its counting
//!   allocator installed). The memory is sampled twice a second while the
//!   viewer is open and not paused; nothing is counted while it is closed.
//! - **Pause**, **Capture** (freeze the last seconds), **Save** and
//!   **Load** (binary captures), **Export JSON** (Chrome trace events, for
//!   Perfetto). Records the collector could not read in time are counted
//!   in the toolbar.
//!
//! # Cost
//!
//! Tracing is on only while the viewer is open (or always, with
//! [`Options::background`]); closed, the profiler costs one branch per
//! call. The viewer's own work (gathering records, its layout and paint,
//! its input, drawing it) runs on a trace lane called "profiler" of kind
//! `LaneKind::Tool`, its GPU time on "GPU tools" (`LaneKind::GpuTool`): the
//! frame bars leave both out of the app's time.
//!
//! # Parts
//!
//! - [`flame`]: the flame chart drawing and hit testing over any
//!   [`flame::FlameSource`] and an `rf_timeline::TimeAxis`. Reusable.
//! - [`model`]: frames, selection, table rows. No UI.
//! - `widgets`: the four native widgets (`profiler-bars`, `profiler-flame`,
//!   `profiler-table`, `profiler-counters`).

pub mod flame;
pub mod memory;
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
use rf_tool::Placement;
use rf_trace::{Capture, Lane, LaneKind};
use rf_widgets::Syncer;
use rf_widgets::tree::{find_class, show};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use widgets::{Shared, tool_scope};

/// The default look: `ui.set_stylesheet("rf-profiler", STYLE)` (done by
/// [`Profiler::new`]). It uses the theme variables of rf-widgets.
pub const STYLE: &str = include_str!("profiler.css");

/// Every action with this prefix belongs to [`Profiler::handle`].
pub const ACTION_PREFIX: &str = "rf-profiler:";

/// Seconds between two refreshes of the live view. The view is not
/// refreshed with every frame, so that watching costs the app little.
const REFRESH: f64 = 0.1;

/// The theme variables the viewer uses. Over the app (a UI of its own) it
/// takes their values from the app's root node.
const THEME_VARS: [&str; 15] =
    ["--panel", "--header", "--line", "--fg", "--muted", "--accent", "--accent-fg", "--button", "--button-hover", "--field", "--ok", "--warn", "--danger", "--profiler-gpu", "--bg"];

const MARKUP: &str = r##"
<box class="pf-outer">
  <box class="pf-window">
    <box class="pf-bar">
      <text class="pf-title">Profiler</text>
      <box class="pf-dot"/>
      <text class="pf-state">live</text>
      <text class="pf-lost"></text>
      <button class="pf-btn pf-pause" on-click="rf-profiler:pause"><text class="pf-pause-text">Pause</text></button>
      <button class="pf-btn" on-click="rf-profiler:capture"><text>Capture</text></button>
      <box class="pf-sep"/>
      <input class="pf-field pf-path" text="capture.rftrace"/>
      <button class="pf-btn" on-click="rf-profiler:save"><text>Save</text></button>
      <button class="pf-btn" on-click="rf-profiler:load"><text>Load</text></button>
      <button class="pf-btn" on-click="rf-profiler:export"><text>Export JSON</text></button>
      <text class="pf-status"></text>
      <box class="pf-grow"/>
      <box class="pf-hint"><text>Ctrl+wheel zooms · drag pans · click a bar or a zone</text></box>
      <button class="pf-btn pf-detach" on-click="rf-profiler:detach"><text class="pf-detach-text">Detach</text></button>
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
        <box class="pf-label">
          <button class="pf-btn pf-tab pf-show-counters primary" on-click="rf-profiler:show-counters"><text>Counters</text></button>
          <button class="pf-btn pf-tab pf-show-memory" on-click="rf-profiler:show-memory"><text>Memory</text></button>
          <text class="pf-counters-note">over the frames above; hover for a value</text>
          <box class="pf-grow"/>
          <box class="pf-mem-buttons">
            <button class="pf-btn pf-tab pf-mem-table" on-click="rf-profiler:mem-table"><text>Table</text></button>
            <button class="pf-btn pf-tab pf-mem-allocs" on-click="rf-profiler:mem-allocs"><text>Allocs</text></button>
            <button class="pf-btn pf-tab pf-mem-snapshot" on-click="rf-profiler:mem-snapshot"><text>Snapshot</text></button>
            <button class="pf-btn pf-tab pf-mem-diff" on-click="rf-profiler:mem-diff"><text>Diff</text></button>
          </box>
        </box>
        <profiler-counters class="pf-counters"/>
        <profiler-memory class="pf-memory"/>
      </box>
    </box>
  </box>
</box>"##;

// Where the viewer is shown, its shortcut and its picture: the same for
// every tool that lives in an app (rf-tool).
pub use rf_tool::{Hotkey, Mode, OverlayFrame};

/// How a profiler behaves.
#[derive(Clone, Debug)]
pub struct Options {
    /// Shows and hides the viewer where it is (it never moves it).
    /// Default: Ctrl+Shift+P. `None`: no shortcut.
    pub hotkey: Option<Hotkey>,
    /// Seconds of trace to keep.
    pub keep_seconds: f64,
    /// Record also while the viewer is closed, so that opening it shows
    /// what just happened. Costs about 15 ns per zone all the time.
    /// Default: only when the environment variable `RF_PROFILE` is set
    /// (`1`, `open`, `window` or `panel`).
    pub background: bool,
    /// The file name in the path field.
    pub path: String,
    /// Open the viewer at the first [`Profiler::frame`]. Default: when
    /// `RF_PROFILE` is `open`, `window` or `panel` (which also record from
    /// the start).
    pub open_at_start: bool,
    /// Where the viewer opens first. Default: [`Mode::Window`] when
    /// `RF_PROFILE` is `window`, [`Mode::Panel`] when it is `panel`, else
    /// [`Mode::Overlay`]. A panel needs the app: the viewer opens over the
    /// app and asks for a panel ([`Profiler::take_request`]).
    pub mode: Mode,
    /// Over the app: cover the whole window and take all input (the app
    /// gets none while the viewer is open). Default: false, the viewer
    /// covers the lower part and the app keeps working.
    pub modal: bool,
    /// Ask the app for file names (a file dialog) instead of showing a
    /// path field: Save, Load and Export then make a [`FileRequest`]
    /// ([`Profiler::take_file_request`]), and the app answers with
    /// [`Profiler::file_chosen`].
    pub ask_for_files: bool,
}

impl Default for Options {
    fn default() -> Self {
        let env = rf_util::env::choice("RF_PROFILE").unwrap_or_default();
        Options {
            hotkey: Some(Hotkey::ctrl_shift('p')),
            keep_seconds: 10.0,
            background: matches!(env, "1" | "open" | "window" | "panel"),
            path: "capture.rftrace".into(),
            open_at_start: matches!(&*env, "open" | "window" | "panel"),
            mode: Mode::from_env_value(&env),
            modal: false,
            ask_for_files: false,
        }
    }
}

/// What a file is for: the toolbar's Save, Load and Export JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    /// Write the capture on show (binary).
    Save,
    /// Read a capture file.
    Load,
    /// Write the capture as Chrome trace event JSON.
    Export,
}

/// The viewer wants a file name ([`Options::ask_for_files`]): show a file
/// dialog and pass the answer to [`Profiler::file_chosen`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRequest {
    pub action: FileAction,
    /// A name to offer (`capture.rftrace`, `capture.json`).
    pub suggested: String,
}

/// The nodes of the viewer.
#[derive(Clone, Copy)]
struct Nodes {
    outer: NodeId,
    panel: NodeId,
    bars: NodeId,
    flame: NodeId,
    table: NodeId,
    counters: NodeId,
    ruler: NodeId,
    dot: NodeId,
    state: NodeId,
    lost: NodeId,
    pause_text: NodeId,
    detach_text: NodeId,
    status: NodeId,
    path: NodeId,
    filter: NodeId,
    memory: NodeId,
    mem_tabs: [NodeId; 3],
    /// The Counters and Memory tabs, the note of the counters and the memory buttons.
    pane_tabs: [NodeId; 2],
    counters_note: NodeId,
    mem_buttons: NodeId,
}

/// A memory button that needs the app's `Ui`: done at the next `Profiler::frame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemoryRequest {
    Snapshot,
    Diff,
}

/// The profiler of one `Ui`. See the crate text.
pub struct Profiler {
    /// The viewer's own UI over the app (made when it is first opened).
    own: Option<Ui>,
    view: View,
}

/// Everything but the viewer's own UI, so that it can be borrowed next to
/// the UI the nodes are in.
struct View {
    shared: Arc<Shared>,
    options: Options,
    nodes: Option<Nodes>,
    /// Where the viewer is, and the moves asked for (rf-tool).
    place: Placement,
    paused: bool,
    /// The model version the nodes show.
    seen: u64,
    /// `Ui::now` of the last refresh of the live view, and of the last
    /// look for new records.
    refreshed: f64,
    checked: f64,
    status: String,
    /// The lost-record count on show.
    lost: u64,
    /// Keeps the ruler's ticks in line (`Syncer`), for the UI the
    /// nodes are in.
    ruler_sync: Option<Syncer>,
    /// The ruler's width when its labels were last made.
    ruler_width: Option<f32>,
    /// Over the app: who has the pointer and the keys.
    router: rf_tool::Router,
    /// The app's theme values given to the viewer's own UI.
    theme: rf_tool::Theme,
    file_request: Option<FileRequest>,
    memory_request: Option<MemoryRequest>,
    /// The right pane shows the memory instead of the counters.
    memory_shown: bool,
}

impl Profiler {
    /// A profiler with the default options. Registers its node types and
    /// its stylesheet (and the rf-widgets types, if the app has not).
    pub fn new(ui: &mut Ui) -> Result<Profiler, Error> {
        Profiler::with_options(ui, Options::default())
    }

    pub fn with_options(_ui: &mut Ui, options: Options) -> Result<Profiler, Error> {
        let shared = Arc::new(Shared { model: Mutex::new(Model::new(options.keep_seconds)), lane: Mutex::new(Lane::new("profiler", LaneKind::Tool)) });
        if options.background {
            rf_trace::set_enabled(true);
        }
        let view = View {
            shared,
            place: Placement::new(options.mode),
            options,
            nodes: None,
            paused: false,
            seen: u64::MAX,
            refreshed: f64::MIN,
            checked: f64::MIN,
            status: String::new(),
            lost: u64::MAX,
            ruler_sync: None,
            ruler_width: None,
            router: rf_tool::Router::default(),
            theme: rf_tool::Theme::default(),
            file_request: None,
            memory_request: None,
            memory_shown: false,
        };
        Ok(Profiler { own: None, view })
    }

    /// The UI the viewer's nodes are in: the app's when docked, else its own.
    fn parts<'a>(&'a mut self, app: &'a mut Ui) -> (&'a mut Ui, &'a mut View) {
        match (self.view.place.parent, &mut self.own) {
            (None, Some(own)) => (own, &mut self.view),
            _ => (app, &mut self.view),
        }
    }

    /// Show the viewer as a panel inside `parent` (a dock panel, a side
    /// bar) instead of over the whole app. It fills `parent`. The app's
    /// input then reaches it through the `Ui` as usual; pass the actions
    /// to [`Profiler::handle`]. The panel is part of the app's UI, so its
    /// layout and drawing count as the app's (its paint and the profiler's
    /// own work do not). An open viewer keeps what it shows.
    pub fn mount(&mut self, ui: &mut Ui, parent: NodeId) -> Result<(), Error> {
        self.forget_nodes(ui);
        self.view.place.mount(parent);
        self.open(ui)
    }

    /// Back from a panel to the overlay (the panel was closed or its node
    /// destroyed). The viewer is closed; the next [`Profiler::open`] shows
    /// it over the app. To move an open viewer out of its panel without
    /// closing it, use [`Profiler::set_mode`] before the panel goes.
    pub fn unmount(&mut self, ui: &mut Ui) {
        if self.view.place.parent.is_none() {
            return;
        }
        self.close(ui);
        self.forget_nodes(ui);
        self.view.place.parent = None;
    }

    /// Where the viewer is (or opens next while closed).
    pub fn mode(&self) -> Mode {
        self.view.place.mode()
    }

    /// Move the viewer over the app ([`Mode::Overlay`]) or into its own
    /// window ([`Mode::Window`]), from wherever it is. An open viewer stays
    /// open and keeps what it shows; a closed one opens there next time.
    /// A panel is made with [`Profiler::mount`] (`Mode::Panel` here is an
    /// error). From a panel, call this before the app removes the panel.
    pub fn set_mode(&mut self, app: &mut Ui, mode: Mode) -> Result<(), Error> {
        if mode != Mode::Panel && self.mode() == Mode::Panel {
            self.forget_nodes(app);
        }
        if self.view.place.set_mode(mode)? && self.view.place.open {
            self.open(app)?;
        }
        self.view.seen = u64::MAX; // the Detach button's text
        Ok(())
    }

    /// A move the user asked for in the viewer that only the app can do:
    /// `Some(Mode::Panel)` when Attach should put the viewer back into the
    /// panel it was detached from (or [`Options::mode`] is `Panel`). The
    /// viewer is over the app meanwhile; the app mounts it
    /// ([`Profiler::mount`]). Taken once.
    pub fn take_request(&mut self) -> Option<Mode> {
        self.view.place.take_request()
    }

    /// Destroy the nodes where they are.
    fn forget_nodes(&mut self, app: &mut Ui) {
        let (ui, view) = self.parts(app);
        if let Some(n) = view.nodes.take()
            && ui.context().node(n.outer).is_some()
        {
            let _ = ui.destroy(n.outer);
        }
        view.ruler_sync = None;
    }

    pub fn is_open(&self) -> bool {
        self.view.place.open
    }

    /// True when the viewer is a panel of the app ([`Profiler::mount`]).
    pub fn is_docked(&self) -> bool {
        self.view.place.parent.is_some()
    }

    /// True when the viewer lies over the app and takes all input
    /// ([`Options::modal`]).
    pub fn is_modal(&self) -> bool {
        self.view.place.open && self.view.place.parent.is_none() && self.view.options.modal
    }

    /// Over the app: make the viewer cover the window and take all input
    /// (`true`), or only its own area (`false`, the default).
    pub fn set_modal(&mut self, modal: bool) {
        if self.view.options.modal != modal {
            self.view.options.modal = modal;
            if let (Some(own), Some(n)) = (&mut self.own, self.view.nodes) {
                let _ = own.set_class(n.outer, "pf-modal", modal);
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        self.view.paused
    }

    /// The viewer's own UI while it is over the app or in its own window
    /// (`None` when docked or never opened). Its nodes are found with
    /// [`Profiler::node`].
    pub fn ui(&self) -> Option<&Ui> {
        self.own.as_ref().filter(|_| self.view.place.parent.is_none())
    }

    /// Show the viewer and start recording.
    pub fn open(&mut self, app: &mut Ui) -> Result<(), Error> {
        if self.view.place.parent.is_none() && self.own.is_none() {
            self.own = Some(rf_tool::own_ui(app));
        }
        let (ui, view) = self.parts(app);
        let nodes = view.build(ui)?;
        show(ui, nodes.outer, true)?;
        if view.place.parent.is_none() {
            ui.set_class(nodes.outer, "pf-own", view.place.window)?;
        }
        view.place.window_redraw = true;
        if !view.place.open {
            view.place.open = true;
            if !rf_trace::enabled() {
                // nothing was recorded while closed: start a new picture
                view.shared.model().collector.clear();
                rf_trace::set_enabled(true);
            }
            view.seen = u64::MAX;
            view.refreshed = f64::MIN;
            view.lost = u64::MAX;
        }
        Ok(())
    }

    /// Hide the viewer. Recording stops unless [`Options::background`] is set.
    pub fn close(&mut self, app: &mut Ui) {
        let (ui, view) = self.parts(app);
        view.close(ui);
    }

    pub fn toggle(&mut self, ui: &mut Ui) -> Result<(), Error> {
        if self.view.place.open {
            self.close(ui);
            Ok(())
        } else {
            self.open(ui)
        }
    }

    /// Give the profiler an input event before the app uses it. Returns
    /// true when the profiler used it: its shortcut, or input for the
    /// viewer over the app (over its area, keys after a click into it, all
    /// of it when modal). Docked, only the shortcut is the profiler's.
    ///
    /// When the pointer moves from the app onto the viewer, the app's UI
    /// is told that the pointer left it (hover states end).
    pub fn event(&mut self, app: &mut Ui, input: &Input) -> bool {
        if self.view.is_hotkey(input) {
            let toggled = self.toggle(app);
            debug_assert!(toggled.is_ok(), "profiler: {toggled:?}");
            return true;
        }
        if !self.view.place.open || self.mode() != Mode::Overlay {
            return false;
        }
        let Some(own) = &mut self.own else { return false };
        let view = &mut self.view;
        let shared = view.shared.clone();
        tool_scope!(shared, "profiler.input");
        if !view.router.wants(view.options.modal, own, app, input) {
            return false;
        }
        if matches!(input, Input::Key { key: Key::Escape, pressed: true, .. }) && own.editing().is_none() {
            view.close(own);
            return true;
        }
        own.set_modifiers(app.modifiers());
        for action in own.input(input.clone()) {
            view.handle(own, &action);
        }
        true
    }

    /// An input event of the viewer's own window ([`Mode::Window`]): all of
    /// it is the viewer's. `mods` are the modifiers held (the viewer's UI
    /// needs them for Ctrl+wheel and Shift alone). The hotkey hides the
    /// viewer (and so closes its window). Returns false when the viewer is
    /// not in its own window.
    pub fn window_event(&mut self, input: &Input, mods: Modifiers) -> bool {
        if !self.view.place.open || self.mode() != Mode::Window {
            return false;
        }
        let Some(own) = &mut self.own else { return false };
        let view = &mut self.view;
        let shared = view.shared.clone();
        tool_scope!(shared, "profiler.input");
        own.set_modifiers(mods);
        if view.is_hotkey(input) {
            view.close(own);
            return true;
        }
        for action in own.input(input.clone()) {
            view.handle(own, &action);
        }
        true
    }

    /// True when keys and typed text go to the viewer over the app: it is
    /// modal, or it was clicked last, or its filter box is being edited.
    pub fn takes_keys(&self) -> bool {
        let editing = self.own.as_ref().is_some_and(|own| own.editing().is_some());
        self.view.place.open && self.mode() == Mode::Overlay && (self.view.options.modal || self.view.router.keys || editing)
    }

    /// Pasted text for the viewer's text field (when [`Profiler::takes_keys`],
    /// or in its own window).
    pub fn insert_text(&mut self, text: &str) {
        let window = self.view.place.open && self.mode() == Mode::Window;
        if let (true, Some(own)) = (self.takes_keys() || window, &mut self.own) {
            for action in own.insert_text(text) {
                self.view.handle(own, &action);
            }
        }
    }

    /// Run one of the viewer's own actions (names that start with
    /// [`ACTION_PREFIX`]). Returns false for other actions. Only needed
    /// when the viewer is mounted as a panel: over the app it gets its
    /// actions itself.
    pub fn handle(&mut self, app: &mut Ui, a: &Action) -> bool {
        let (ui, view) = self.parts(app);
        view.handle(ui, a)
    }

    /// Ask the app for file names ([`Options::ask_for_files`]) or not.
    pub fn set_ask_for_files(&mut self, on: bool) {
        self.view.options.ask_for_files = on;
        self.view.seen = u64::MAX;
    }

    /// The file request of the last Save, Load or Export, when
    /// [`Options::ask_for_files`] is set. Taken once.
    pub fn take_file_request(&mut self) -> Option<FileRequest> {
        self.view.file_request.take()
    }

    /// The answer to a [`FileRequest`]: the file chosen, or `None` when
    /// the user canceled. Saves, loads or exports.
    pub fn file_chosen(&mut self, app: &mut Ui, action: FileAction, path: Option<&Path>) {
        let (_, view) = self.parts(app);
        match path {
            Some(path) => view.file(action, path),
            None => view.status = "canceled".into(),
        }
        view.shared.model().touch();
    }

    /// Once per turn of the app's loop, before `Ui::needs_render`: gather
    /// what was recorded, do the moves asked for in the viewer, and bring
    /// the viewer up to date. Returns true when the app's window must be
    /// drawn again (over the app: the viewer's own UI changed; or the
    /// overlay went away). In its own window the viewer's changes never
    /// make the app draw: see [`Profiler::window_frame`]. Costs one branch
    /// while the viewer is closed (and nothing is recorded in the
    /// background).
    pub fn frame(&mut self, app: &mut Ui) -> bool {
        if !self.view.place.open && !self.view.options.background && !self.view.options.open_at_start {
            return std::mem::take(&mut self.view.place.app_redraw);
        }
        if std::mem::take(&mut self.view.options.open_at_start) {
            let opened = self.open(app);
            debug_assert!(opened.is_ok(), "profiler: {opened:?}");
        }
        // Detach and Attach: over the app or into the own window now; a
        // panel is the app's to make (the viewer waits over the app)
        if let Some(mode) = self.view.place.take_move() {
            let moved = self.set_mode(app, mode);
            debug_assert!(moved.is_ok(), "profiler: {moved:?}");
        }
        let app_redraw = std::mem::take(&mut self.view.place.app_redraw);
        // the panel's node is gone (a new dock layout): back to the overlay, closed
        if let (Some(_), Some(n)) = (self.view.place.parent, self.view.nodes)
            && app.context().node(n.outer).is_none()
        {
            self.view.close(app);
            (self.view.place.parent, self.view.nodes, self.view.ruler_sync) = (None, None, None);
            return app_redraw;
        }
        let shared = self.view.shared.clone();
        tool_scope!(shared, "profiler.frame");
        let now = app.now();
        self.view.gather(now);
        if !self.view.place.open {
            return app_redraw;
        }
        self.view.memory(app, now);
        let (viewport, mode) = (app.viewport(), self.mode());
        if mode != Mode::Panel
            && let Some(own) = &mut self.own
        {
            self.view.theme.follow(own, app, &THEME_VARS, "rf-profiler-theme");
        }
        let (ui, view) = self.parts(app);
        let changed = view.sync(ui);
        match mode {
            Mode::Panel => changed || app_redraw,
            Mode::Window => {
                self.view.place.window_redraw |= changed;
                app_redraw
            }
            Mode::Overlay => {
                let own = self.own.as_mut().expect("open over the app");
                own.needs_render(viewport.0, viewport.1) || changed || app_redraw
            }
        }
    }

    /// The viewer's picture for its own window ([`Mode::Window`]) of
    /// `width x height` logical pixels, when it must be drawn: it changed
    /// since the last time, or `force` (the window was resized or exposed).
    /// `None`: nothing to draw (or not in its own window). Draw it inside
    /// `lane.enter()` and without a frame mark: the window's frames are not
    /// the app's (rf-app's tools do all of it).
    pub fn window_frame(&mut self, width: f32, height: f32, force: bool) -> Option<OverlayFrame<'_>> {
        if !self.view.place.open || self.mode() != Mode::Window {
            return None;
        }
        let ui = self.own.as_mut()?;
        let shared = self.view.shared.clone();
        let changed = {
            // (`needs_render` runs the style and layout: the viewer's work)
            tool_scope!(shared, "profiler.layout");
            let mut changed = std::mem::take(&mut self.view.place.window_redraw) | force | ui.needs_render(width, height);
            // the ruler's steps follow the window's size at once (the window
            // may get no other turn of the loop soon)
            if self.view.sync(ui) {
                changed |= ui.needs_render(width, height);
            }
            changed
        };
        if !changed {
            return None;
        }
        let lane = self.view.shared.lane.lock().unwrap_or_else(|e| e.into_inner());
        Some(OverlayFrame { ui, lane })
    }

    /// How long the app's loop may sleep before the live view wants to
    /// look for new records again (ten times a second). `None` while the
    /// viewer is closed or paused. Add it to the loop's timeout so that the
    /// view stays live while the app is idle; a turn that finds nothing
    /// new draws nothing.
    pub fn timeout(&self, ui: &Ui) -> Option<Duration> {
        if !self.view.place.open || self.view.paused {
            return None;
        }
        let left = REFRESH - (ui.now() - self.view.checked);
        Some(Duration::from_secs_f64(left.clamp(0.0, REFRESH)))
    }

    /// The viewer's picture over the app for a frame of `width x height`
    /// logical pixels: its own UI, laid out, and the lane to record its
    /// drawing on. `None` when the viewer is closed or docked. The renderer
    /// draws it after the app's display list: with `rf_app::tools::install`
    /// `rf_app::Renderer::draw` does all of it.
    pub fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        if !self.view.place.open || self.mode() != Mode::Overlay {
            return None;
        }
        let ui = self.own.as_mut()?;
        let lane = self.view.shared.lane.lock().unwrap_or_else(|e| e.into_inner());
        Some(OverlayFrame { ui, lane })
    }

    /// Pause: the viewer keeps what it has and recording stops. Resume
    /// starts a new live picture.
    pub fn set_paused(&mut self, paused: bool) {
        self.view.set_paused(paused);
    }

    /// Show a capture (a loaded file, a capture made by hand). The viewer is paused.
    pub fn load_capture(&mut self, capture: Capture) {
        self.view.load_capture(capture);
    }

    /// A copy of the capture on show.
    pub fn capture(&self) -> Capture {
        self.view.shared.model().capture().clone()
    }

    // ---- what the viewer shows (for apps and tests) -------------------------------

    /// The frames of the bar graph, oldest first.
    pub fn bars(&self) -> Vec<FrameStat> {
        self.view.shared.model().bars.clone()
    }

    /// The selected frames: the first and last frame index.
    pub fn selection(&self) -> Option<(u64, u64)> {
        self.view.shared.model().selection
    }

    /// Select the frames from index `first` to `last`; `None` follows the newest frame.
    pub fn select(&mut self, frames: Option<(u64, u64)>) {
        let mut m = self.view.shared.model();
        match frames {
            Some((a, b)) => m.select(a, b),
            None => m.clear_selection(),
        }
    }

    /// The time the flame chart shows, in nanoseconds of the capture.
    pub fn view(&self) -> (f64, f64) {
        self.view.shared.model().axis.view()
    }

    /// The table rows as shown: filtered and sorted.
    pub fn rows(&self) -> Vec<ZoneStat> {
        self.view.shared.model().rows.clone()
    }

    /// The table's sort column, and whether the largest value comes first.
    pub fn sort(&self) -> (Column, bool) {
        self.view.shared.model().sort
    }

    /// The zone under the pointer in the flame chart.
    pub fn hovered(&self) -> Option<Hit> {
        self.view.shared.model().hover
    }

    /// The counter value under the pointer: name, time (ns of the capture) and value.
    pub fn counter_hovered(&self) -> Option<(String, u64, f64)> {
        let m = self.view.shared.model();
        m.counter_hover.map(|(name, time, value)| (m.capture().name(name).to_string(), time, value))
    }

    /// The zone name that stands out (chosen in the table or the flame chart).
    pub fn highlighted(&self) -> Option<String> {
        let m = self.view.shared.model();
        m.highlight.map(|id| m.capture().name(id).to_string())
    }

    /// The memory pane's state: the latest sample, the rows, the history,
    /// the snapshot and the last diff.
    pub fn memory(&self) -> MutexGuard<'_, model::Model> {
        self.view.shared.model()
    }

    /// Show the memory (`true`) or the counters in the right pane (the
    /// Memory and Counters tabs).
    pub fn show_memory(&mut self, on: bool) {
        self.view.memory_shown = on;
        self.view.shared.model().touch();
    }

    /// Show a view of the memory pane.
    pub fn set_memory_view(&mut self, view: memory::MemoryView) {
        let mut m = self.view.shared.model();
        m.memory.view = view;
        m.touch();
    }

    /// Sample the app's memory now (the viewer does it twice a second).
    pub fn sample_memory(&mut self, app: &Ui) {
        let mut m = self.view.shared.model();
        m.memory.sample(app);
        m.touch();
    }

    /// Take the snapshot the next diff compares with (the Snapshot button).
    pub fn take_memory_snapshot(&mut self, app: &Ui) {
        let mut m = self.view.shared.model();
        m.memory.take_snapshot(app);
        m.touch();
    }

    /// What grew since the snapshot, shown in the memory pane (the Diff button).
    pub fn diff_memory(&mut self, app: &Ui) -> Vec<renderfi::mem::Change> {
        let mut m = self.view.shared.model();
        m.memory.diff_now(app);
        m.touch();
        m.memory.diff.as_ref().map(|d| d.2.clone()).unwrap_or_default()
    }

    /// The text of the toolbar's state and lost-record labels.
    pub fn state_text(&self, ui: &Ui) -> (String, String) {
        let ui = self.ui().unwrap_or(ui);
        let text = |n: NodeId| ui.get(n, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        self.view.nodes.map(|n| (text(n.state), text(n.lost))).unwrap_or_default()
    }

    /// A part of the viewer, once it was opened: `"bars"`, `"flame"`,
    /// `"table"`, `"counters"`, `"ruler"`, `"path"`, `"panel"` (the box with
    /// all parts in it), or `"window"` for all
    /// of it. Over the app the node is in [`Profiler::ui`], docked in the app's UI.
    pub fn node(&self, part: &str) -> Option<NodeId> {
        let n = self.view.nodes?;
        Some(match part {
            "bars" => n.bars,
            "flame" => n.flame,
            "table" => n.table,
            "counters" => n.counters,
            "ruler" => n.ruler,
            "path" => n.path,
            "memory" => n.memory,
            "window" => n.outer,
            "panel" => n.panel,
            _ => return None,
        })
    }
}

impl View {
    /// The nodes, made in `ui` if they are not there yet. Registers the
    /// node types and the stylesheet in `ui` first.
    fn build(&mut self, ui: &mut Ui) -> Result<Nodes, Error> {
        if let Some(n) = self.nodes.filter(|n| ui.context().node(n.outer).is_some()) {
            return Ok(n);
        }
        if rf_widgets::tree::type_id(ui, "time-ruler").is_err() {
            rf_widgets::install(ui, &rf_widgets::WidgetsInfo::unstyled())?;
        }
        if rf_widgets::tree::type_id(ui, widgets::BARS).is_err() {
            widgets::register(ui, &self.shared)?;
        }
        if !ui.stylesheet_names().any(|n| n == "rf-profiler") {
            ui.set_stylesheet("rf-profiler", STYLE).map_err(|_| Error::InvalidArgument("the profiler stylesheet does not parse"))?;
        }
        let outer = ui.load_markup(MARKUP).map_err(|_| Error::InvalidArgument("the profiler markup does not load"))?;
        match self.place.parent {
            Some(parent) => {
                ui.add_class(outer, "pf-docked")?;
                ui.append_child(parent, outer)?;
            }
            None => {
                ui.add_class(outer, "pf-overlay")?;
                ui.set_class(outer, "pf-modal", self.options.modal)?;
                ui.set_root(outer)?;
            }
        }
        let part = |class: &str| find_class(ui, outer, class).ok_or(Error::InvalidArgument("a part of the profiler is missing"));
        let nodes = Nodes {
            outer,
            panel: part("pf-window")?,
            bars: part("pf-bars")?,
            flame: part("pf-flame")?,
            table: part("pf-table")?,
            counters: part("pf-counters")?,
            ruler: part("pf-ruler")?,
            dot: part("pf-dot")?,
            state: part("pf-state")?,
            lost: part("pf-lost")?,
            pause_text: part("pf-pause-text")?,
            detach_text: part("pf-detach-text")?,
            status: part("pf-status")?,
            path: part("pf-path")?,
            filter: part("pf-filter")?,
            memory: part("pf-memory")?,
            mem_tabs: [part("pf-mem-table")?, part("pf-mem-diff")?, part("pf-mem-allocs")?],
            pane_tabs: [part("pf-show-counters")?, part("pf-show-memory")?],
            counters_note: part("pf-counters-note")?,
            mem_buttons: part("pf-mem-buttons")?,
        };
        ui.set(nodes.path, atoms::TEXT, self.options.path.as_str())?;
        // made again in another UI (out of a panel and back): the filter stays
        let filter = self.shared.model().filter.clone();
        ui.set(nodes.filter, atoms::TEXT, filter)?;
        show(ui, nodes.path, !self.options.ask_for_files)?;
        // the counters or the memory (made again in another UI: what was on show stays)
        for (node, on) in [(nodes.counters, !self.memory_shown), (nodes.counters_note, !self.memory_shown), (nodes.memory, self.memory_shown), (nodes.mem_buttons, self.memory_shown)] {
            show(ui, node, on)?;
        }
        let ruler_sync = Syncer::new(ui)?;
        ruler_sync.sync(ui, nodes.ruler)?;
        self.ruler_sync = Some(ruler_sync);
        self.ruler_width = None;
        self.nodes = Some(nodes);
        self.seen = u64::MAX;
        Ok(nodes)
    }

    fn close(&mut self, ui: &mut Ui) {
        if !self.place.open {
            return;
        }
        self.place.open = false;
        self.router.reset();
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

    /// True when `input` is the press of [`Options::hotkey`].
    fn is_hotkey(&self, input: &Input) -> bool {
        self.options.hotkey.as_ref().is_some_and(|h| h.is_pressed(input))
    }

    /// Sample the app's memory (twice a second), and do the memory
    /// buttons that need the app.
    fn memory(&mut self, app: &Ui, now: f64) {
        let request = self.memory_request.take();
        let mut m = self.shared.model();
        let due = !self.paused && (now - m.memory.sampled >= memory::SAMPLE_EVERY || now < m.memory.sampled);
        if !due && request.is_none() {
            return;
        }
        rf_trace::zone!("profiler.memory");
        match request {
            Some(MemoryRequest::Snapshot) => {
                m.memory.take_snapshot(app);
                self.status = "memory snapshot taken: Diff shows what grows from here".into();
            }
            Some(MemoryRequest::Diff) => m.memory.diff_now(app),
            None => {}
        }
        if !self.paused {
            m.memory.sample(app);
        }
        m.touch();
    }

    /// Look for new records and refresh the live view (at most ten times a second).
    fn gather(&mut self, now: f64) {
        if self.paused {
            return;
        }
        self.checked = now;
        let mut m = self.shared.model();
        let new = m.collector.collect() > 0;
        // (a clock set back by a test counts as time passed)
        if self.place.open && new && (now - self.refreshed >= REFRESH || now < self.refreshed) {
            rf_trace::zone!("profiler.refresh");
            self.refreshed = now;
            m.refresh(false);
        }
    }

    /// Run one of the viewer's own actions.
    fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let Some(name) = a.name.strip_prefix(ACTION_PREFIX) else { return false };
        let shared = self.shared.clone();
        tool_scope!(shared, "profiler.action");
        let text = |ui: &Ui, node: NodeId| ui.get(node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let path = self.nodes.map(|n| text(ui, n.path)).unwrap_or_default();
        let file = |action| match (action, self.options.ask_for_files) {
            (_, false) => None,
            (FileAction::Export, true) => Some(FileRequest { action, suggested: json_name(&self.options.path).display().to_string() }),
            (_, true) => Some(FileRequest { action, suggested: self.options.path.clone() }),
        };
        match (name, a.event) {
            ("pause", "click") => self.set_paused(!self.paused),
            ("capture", "click") => {
                self.set_paused(true);
                let m = self.shared.model();
                let (zones, range) = (m.capture().zone_count(), m.capture().time_range().unwrap_or((0, 0)));
                self.status = format!("captured {} with {zones} zones", model::duration_text(range.1 - range.0));
            }
            (action @ ("save" | "load" | "export"), "click") => {
                let action = match action {
                    "save" => FileAction::Save,
                    "load" => FileAction::Load,
                    _ => FileAction::Export,
                };
                match file(action) {
                    Some(request) => self.file_request = Some(request),
                    None if action == FileAction::Export => self.file(action, &json_name(&path)),
                    None => self.file(action, Path::new(&path)),
                }
            }
            ("filter", _) => self.shared.model().set_filter(&text(ui, a.node)),
            ("close", "click") => self.close(ui),
            ("show-counters", "click") => self.memory_shown = false,
            ("show-memory", "click") => self.memory_shown = true,
            ("mem-table", "click") => self.shared.model().memory.view = memory::MemoryView::Table,
            ("mem-allocs", "click") => self.shared.model().memory.view = memory::MemoryView::Allocs,
            ("mem-snapshot", "click") => self.memory_request = Some(MemoryRequest::Snapshot),
            ("mem-diff", "click") => self.memory_request = Some(MemoryRequest::Diff),
            // into its own window, or back where it came from
            ("detach", "click") => self.place.detach(),
            _ => {}
        }
        self.shared.model().touch();
        true
    }

    /// Save, load or export with this file.
    fn file(&mut self, action: FileAction, path: &Path) {
        let shown = path.display();
        self.status = match action {
            FileAction::Save => match self.shared.model().capture().save(path) {
                Ok(()) => format!("saved {shown}"),
                Err(e) => format!("cannot save {shown}: {e}"),
            },
            FileAction::Load => match Capture::load(path) {
                Ok(capture) => {
                    self.load_capture(capture);
                    format!("loaded {shown}")
                }
                Err(e) => format!("cannot load {shown}: {e}"),
            },
            FileAction::Export => match self.shared.model().capture().export_chrome_json(path) {
                Ok(()) => format!("exported {shown} (open it in ui.perfetto.dev)"),
                Err(e) => format!("cannot write {shown}: {e}"),
            },
        };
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
        // a new width (a resize, new nodes): the ruler's labels are made again
        let width = ui.layout(n.ruler).map(|l| l.rect.width);
        if width != self.ruler_width {
            self.ruler_width = width;
            self.seen = u64::MAX;
        }
        let lost = m.capture().lost;
        if m.version == self.seen && lost == self.lost {
            return false;
        }
        self.seen = m.version;
        self.lost = lost;
        let (start, end) = m.axis.view();
        let origin = m.origin;
        let memory_view = m.memory.view;
        let state = if !self.paused {
            "live".to_string()
        } else {
            let range = m.capture().time_range().unwrap_or((0, 0));
            format!("paused · {}", model::duration_text(range.1 - range.0))
        };
        drop(m);
        // records overwritten before they were gathered: the picture has holes
        let lost_text = match lost {
            0 => String::new(),
            1 => "1 record lost".to_string(),
            n => format!("{n} records lost"),
        };
        let set = (|| {
            ui.set(n.ruler, "start", start - origin)?;
            ui.set(n.ruler, "end", end - origin)?;
            if let Some(sync) = &self.ruler_sync {
                sync.sync(ui, n.ruler)?;
            }
            ui.set_class(n.dot, "paused", self.paused)?;
            ui.set(n.state, atoms::TEXT, state)?;
            ui.set(n.lost, atoms::TEXT, lost_text)?;
            ui.set(n.pause_text, atoms::TEXT, if self.paused { "Resume" } else { "Pause" })?;
            ui.set(n.detach_text, atoms::TEXT, if self.place.window { "Attach" } else { "Detach" })?;
            show(ui, n.path, !self.options.ask_for_files)?;
            for (tab, view) in n.mem_tabs.iter().zip([memory::MemoryView::Table, memory::MemoryView::Diff, memory::MemoryView::Allocs]) {
                ui.set_class(*tab, "primary", view == memory_view)?;
            }
            let mem = self.memory_shown;
            ui.set_class(n.pane_tabs[0], "primary", !mem)?;
            ui.set_class(n.pane_tabs[1], "primary", mem)?;
            show(ui, n.counters_note, !mem)?;
            show(ui, n.counters, !mem)?;
            show(ui, n.mem_buttons, mem)?;
            show(ui, n.memory, mem)?;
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
        ui.with_native::<widgets::Memory, _>(n.memory, |_, cx| cx.request_repaint());
        true
    }

    fn set_paused(&mut self, paused: bool) {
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

    fn load_capture(&mut self, capture: Capture) {
        self.paused = true;
        self.shared.model().freeze(capture);
    }
}

/// The JSON file next to a capture file.
fn json_name(path: &str) -> PathBuf {
    Path::new(path).with_extension("json")
}

/// The profiler as a tool of an app (rf-app shows it: `rf_app::tools`).
impl rf_tool::Tool for Profiler {
    fn window(&self) -> (&'static str, u32, u32) {
        ("Profiler", 1200, 720)
    }
    fn is_open(&self) -> bool {
        Profiler::is_open(self)
    }
    fn mode(&self) -> Mode {
        Profiler::mode(self)
    }
    fn open(&mut self, app: &mut Ui) -> Result<(), Error> {
        Profiler::open(self, app)
    }
    fn mount(&mut self, app: &mut Ui, parent: NodeId) -> Result<(), Error> {
        Profiler::mount(self, app, parent)
    }
    fn unmount(&mut self, app: &mut Ui) {
        Profiler::unmount(self, app)
    }
    fn is_docked(&self) -> bool {
        Profiler::is_docked(self)
    }
    fn take_request(&mut self) -> Option<Mode> {
        Profiler::take_request(self)
    }
    fn handle(&mut self, app: &mut Ui, action: &Action) -> bool {
        Profiler::handle(self, app, action)
    }
    fn set_mode(&mut self, app: &mut Ui, mode: Mode) -> Result<(), Error> {
        Profiler::set_mode(self, app, mode)
    }
    fn close(&mut self, app: &mut Ui) {
        Profiler::close(self, app)
    }
    fn editing(&self) -> bool {
        self.ui().is_some_and(|own| own.editing().is_some())
    }
    fn takes_keys(&self) -> bool {
        Profiler::takes_keys(self)
    }
    fn insert_text(&mut self, _app: &mut Ui, text: &str) {
        Profiler::insert_text(self, text)
    }
    fn take_clipboard_requests(&mut self) -> Vec<renderfi::ClipboardRequest> {
        self.own.as_mut().map(Ui::take_clipboard_requests).unwrap_or_default()
    }
    fn event(&mut self, app: &mut Ui, input: &Input) -> bool {
        Profiler::event(self, app, input)
    }
    fn window_event(&mut self, _app: &mut Ui, input: &Input, mods: Modifiers) -> bool {
        Profiler::window_event(self, input, mods)
    }
    fn frame(&mut self, app: &mut Ui) -> bool {
        Profiler::frame(self, app)
    }
    fn window_frame(&mut self, width: f32, height: f32, force: bool) -> Option<OverlayFrame<'_>> {
        Profiler::window_frame(self, width, height, force)
    }
    fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        Profiler::overlay(self)
    }
    fn timeout(&self, app: &Ui) -> Option<Duration> {
        Profiler::timeout(self, app)
    }
    fn hotkeys(&self) -> Vec<Hotkey> {
        self.view.options.hotkey.iter().cloned().collect()
    }
    fn holds_pointer(&self) -> bool {
        self.view.place.open && self.mode() == Mode::Overlay && (self.view.options.modal || self.view.router.holds())
    }
}
