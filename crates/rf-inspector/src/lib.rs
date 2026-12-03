//! rf-inspector: look into a running renderfi app, like a browser's
//! inspector, and change its styles while it runs.
//!
//! ```no_run
//! use renderfi::{Input, Ui};
//! let mut ui = Ui::new();
//! // ... the app's own UI ...
//! let mut inspector = rf_inspector::Inspector::new(&ui);
//! // in the event loop, before the app looks at an input event:
//! # let input = Input::PointerLeave;
//! if inspector.event(&mut ui, &input) {
//!     // the inspector used it (a shortcut, a pick, input over its panel)
//! }
//! // once per loop turn, before `ui.needs_render`:
//! let redraw = inspector.frame(&mut ui);
//! ```
//!
//! `rf_app::tools::install(&mut ui)` does all of this (and the own
//! window, and the socket of the protocol) with one line.
//!
//! # What it shows
//!
//! - **Pick** (Ctrl+Shift+C, or the toolbar button): the node under the
//!   pointer is marked in the app with its margin, border, padding and
//!   content areas and a label (type, classes, size). A click selects it
//!   and ends the pick (one pick, as in a browser); the click does not
//!   reach the app. Escape ends a pick that waits.
//! - **The element tree**, with expand and collapse. A row marks its node
//!   in the app while the pointer is over it.
//! - **Styles**: the node's own values and the rules that match it, the
//!   strongest first, each with its file and line. Overridden values are
//!   crossed out. A checkbox switches a declaration off, the value is a
//!   text field, and the last row of a rule adds a property.
//! - **Computed**: every style property's value.
//! - **Layout**: the box model in numbers, the flex and grid values, and
//!   a switch that keeps the overlay (box areas, item outlines) on the
//!   selected node.
//! - **Access**: the node as a screen reader gets it.
//! - **Props**: the properties of the node's type through reflection (a
//!   native widget's own properties), editable.
//! - **Changes**: the live edits as a list and as a CSS diff; take one
//!   back, or all.
//! - **Animations**: each node's transitions and keyframe animations with
//!   the easing curve, the timing and the rule they come from; pause, slow
//!   down, scrub and replay on the animation clock.
//! - **Console**: the app's log lines (`renderfi::log`), the UI's warnings
//!   with their places, and a line that runs protocol calls and selectors
//!   (`$('button.primary')`).
//!
//! Edits apply at once: only the nodes a changed rule matches are styled
//! again, and layout does the rest incrementally. The stylesheets keep
//! what was loaded (`Ui::edit_style`). Nothing is written to files.
//!
//! # The layout editor
//!
//! **Edit** (Ctrl+Shift+E, or the toolbar button) puts the app into
//! editor mode, as in a design tool: the pointer in the app selects
//! elements, drags their handles and moves them (rf-editor), and the
//! panel gets what an editor needs: a **Palette** to insert elements from (click an
//! entry, then click in the app, or drag it there), typed fields for
//! attributes, classes, wrap and delete in **Props**, drag and drop in
//! the element tree, and in **Changes** the diff of the files with Save,
//! Revert, Undo and Redo. Changes go to the markup and CSS files the
//! elements came from.
//!
//! # The app keeps its input
//!
//! Like a browser's developer tools, the inspector is passive. Over the
//! app, docked in a panel of the app or in its own window, it takes only
//! the input meant for its own panel. Everything else goes to the app as
//! usual: clicks, drags, the wheel, keys, focus and hover. A pick takes
//! one click in the app, and Escape ends a pick that waits. The layout
//! editor is the one mode that takes the app's pointer and keys (the
//! wheel stays the app's); its Edit button shows that it is on, and
//! Escape with nothing selected ends it. The keys go to the panel only
//! while it has the keyboard (it was clicked last, or one of its text
//! fields is edited); a click in the app gives them back.
//!
//! # One access path
//!
//! The inspector never reaches into the `Ui`. Everything it shows and
//! does is a method of the inspection protocol, called on the
//! [`Agent`] it owns: the same methods a remote client calls
//! over the socket ([`Link`]). [`RemoteInspector`] is the same panel for
//! an app in another process: its calls go over the socket, and the app's
//! picture comes beside it (the program `rf-inspect-ui`).
//!
//! # Three places, and what it costs
//!
//! Over the app (the right side of the window), a panel of the app
//! ([`Inspector::mount`]) or its own window ([`Mode`]), like the profiler
//! (rf-tool). Over the app and in its own window it is a UI of its own:
//! its nodes are not in the app's tree, and its work is recorded on the
//! trace lane "inspector" of kind `LaneKind::Tool`, so the profiler's
//! numbers for the app stay the app's. It is on only in debug and editor
//! mode (or with `RF_INSPECT`); off, an event costs one
//! branch and a frame costs one branch.

mod link;
mod remote;
mod view;

pub use link::{Ancestor, Link, Local};
pub use remote::{RemoteInspector, RemoteLink};

pub use rf_inspect::Agent;
pub use rf_tool::{Hotkey, Mode, OverlayFrame};

use renderfi::{Action, Error, Input, Key, Modifiers, NodeId, Ui};
use rf_tool::{Placement, Router, Theme, tool_scope};
use rf_trace::{Lane, LaneKind};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use view::View;

/// The default look: the stylesheet `rf-inspector` of the UI the
/// inspector's nodes are in. It uses the theme variables of rf-widgets.
pub const STYLE: &str = include_str!("inspector.css");

/// Every action with this prefix belongs to [`Inspector::handle`].
pub const ACTION_PREFIX: &str = "rf-inspector:";

/// Seconds between two refreshes while the app changes by itself (an
/// animation plays): the inspector does not follow every frame.
const REFRESH: f64 = 0.1;

/// The theme variables the inspector uses. Over the app (a UI of its own)
/// it takes their values from the app's root node.
const THEME_VARS: [&str; 11] = ["--rf-panel", "--rf-header", "--rf-line", "--rf-fg", "--rf-muted", "--rf-accent", "--rf-accent-fg", "--rf-button", "--rf-button-hover", "--rf-field", "--rf-danger"];

/// How an inspector behaves.
#[derive(Clone, Debug)]
pub struct Options {
    /// The inspector works at all. Default: in debug and editor mode
    /// (`Ui::is_debug`), or when the environment variable `RF_INSPECT` is
    /// set (and is not `0` or `no-panel`).
    pub enabled: bool,
    /// Starts picking (and opens the inspector). Default: Ctrl+Shift+C.
    pub pick_hotkey: Option<Hotkey>,
    /// Shows and hides the inspector where it is. Default: Ctrl+Shift+I.
    pub hotkey: Option<Hotkey>,
    /// Starts and ends the layout editor. Default: Ctrl+Shift+E.
    pub edit_hotkey: Option<Hotkey>,
    /// Start the layout editor at the first [`Inspector::frame`]. Default:
    /// when the app starts in editor mode (`RF_MODE=editor`).
    pub edit_at_start: bool,
    /// Open at the first [`Inspector::frame`]. Default: when
    /// `RF_INSPECT` has `open`, `window` or `panel`.
    pub open_at_start: bool,
    /// Where it opens first. Default: from `RF_INSPECT` (`window`,
    /// `panel`), else over the app.
    pub mode: Mode,
}

/// What the environment variable `RF_INSPECT` asks for. Its value is a
/// list of words: `0`, `1`, `tcp`, `open`, `window`, `panel`, `no-panel`,
/// `remote`, `lan` (see docs/guide/environment.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InspectEnv {
    /// `0`: no inspector and no protocol, also in debug mode.
    pub off: bool,
    /// The variable is set to something other than `0`: the tools are
    /// wanted, also outside debug mode.
    pub asked: bool,
    /// `tcp`: the protocol listens on TCP.
    pub tcp: bool,
    /// `no-panel`: the protocol only.
    pub no_panel: bool,
    /// `open`, `window` or `panel`: the panel is open at the start.
    pub open: bool,
    /// Where the panel opens (`window`, `panel`; else over the app).
    pub mode: Mode,
    /// `remote`: tools on another computer attach with the pairing code,
    /// through a port forwarded over USB.
    pub remote: bool,
    /// `lan`: the same over the local network.
    pub lan: bool,
    /// `connect`: the app dials a desktop tool that listens
    /// (`RF_INSPECT_HOST`, `RF_INSPECT_KEY`; `rf-inspect-ui --listen`).
    pub connect: bool,
}

impl InspectEnv {
    pub fn read() -> InspectEnv {
        let words = rf_util::env::list("RF_INSPECT");
        let has = |w: &str| words.iter().any(|x| x == w);
        let off = has("0");
        let mode = if has("window") {
            Mode::Window
        } else if has("panel") {
            Mode::Panel
        } else {
            Mode::Overlay
        };
        InspectEnv {
            off,
            asked: !off && !words.is_empty(),
            tcp: has("tcp"),
            no_panel: has("no-panel"),
            open: has("open") || mode != Mode::Overlay,
            mode,
            remote: !off && has("remote"),
            lan: !off && has("lan"),
            connect: !off && has("connect"),
        }
    }

    /// May the inspector panel be there at all?
    pub fn panel(&self) -> bool {
        !self.off && !self.no_panel
    }
}

impl Options {
    /// The defaults for an app's UI (its mode and the environment).
    pub fn for_ui(ui: &Ui) -> Options {
        let env = InspectEnv::read();
        Options {
            enabled: env.panel() && (ui.is_debug() || env.asked),
            pick_hotkey: Some(Hotkey::ctrl_shift('c')),
            hotkey: Some(Hotkey::ctrl_shift('i')),
            edit_hotkey: Some(Hotkey::ctrl_shift('e')),
            edit_at_start: ui.is_editor() && env.panel(),
            open_at_start: env.open,
            mode: env.mode,
        }
    }
}

/// The inspector of one `Ui`. See the crate text.
pub struct Inspector {
    /// The protocol's state for the app. The socket server of the app
    /// (`rf_inspect::Server`) answers remote clients with the same agent.
    pub agent: Agent,
    /// The inspector's own UI over the app or in its window (made when it
    /// is first opened).
    own: Option<Ui>,
    view: View,
    place: Placement,
    options: Options,
    router: Router,
    theme: Theme,
    /// The trace lane of the inspector's own work (made when first opened).
    lane: Option<Arc<Mutex<Lane>>>,
    /// `Ui::now` of the last refresh.
    refreshed: f64,
    /// Docked: where the app's pointer was last (the wheel goes to the
    /// panel when it is over it).
    pointer: Option<(f32, f32)>,
    /// Docked: the pointer was pressed over the panel and is not
    /// released yet.
    panel_press: bool,
}

impl Inspector {
    /// An inspector with the default options for `ui` ([`Options::for_ui`]).
    /// Nothing is made until it is first opened.
    pub fn new(ui: &Ui) -> Inspector {
        Inspector::with_options(Options::for_ui(ui))
    }

    pub fn with_options(options: Options) -> Inspector {
        let app = std::env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_else(|| "app".into());
        Inspector { agent: Agent::new(&app), own: None, view: View::default(), place: Placement::new(options.mode), options, router: Router::default(), theme: Theme::default(), lane: None, refreshed: f64::MIN, pointer: None, panel_press: false }
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    /// Change the options (the shortcuts, `enabled`). A disabled inspector closes.
    pub fn set_options(&mut self, app: &mut Ui, options: Options) {
        self.options = options;
        if !self.options.enabled {
            self.close(app);
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.options.enabled
    }

    pub fn is_open(&self) -> bool {
        self.place.open
    }

    /// True when the inspector is a panel of the app ([`Inspector::mount`]).
    pub fn is_docked(&self) -> bool {
        self.place.parent.is_some()
    }

    /// Where the inspector is (or opens next while closed).
    pub fn mode(&self) -> Mode {
        self.place.mode()
    }

    /// The inspector's own UI while it is over the app or in its own
    /// window (`None` when docked or never opened).
    pub fn ui(&self) -> Option<&Ui> {
        self.own.as_ref().filter(|_| self.place.parent.is_none())
    }

    /// The node the inspector shows.
    pub fn selected(&self) -> Option<NodeId> {
        self.view.selected
    }

    /// The part of the selected node the inspector shows (a part id such
    /// as `4294967338/row:12/cell:3`), when a part is selected.
    pub fn selected_part(&self) -> Option<&str> {
        self.view.part.as_deref()
    }

    /// Show `node` in the inspector: select it, and open the tree down to it.
    pub fn select(&mut self, app: &Ui, node: Option<NodeId>) {
        self.view.select_path(node, node.and_then(|n| link::path_in(app, n)));
    }

    /// True while the next click in the app picks a node.
    pub fn is_picking(&self) -> bool {
        self.agent.pick_mode()
    }

    /// True while the layout editor is on: the pointer in the app edits.
    pub fn is_editing(&self) -> bool {
        self.agent.editing()
    }

    /// Start or end the layout editor (`Editor.enable`, `Editor.disable`):
    /// the app goes into editor mode and the pointer in it selects,
    /// resizes and moves elements; ending puts the app back into the mode
    /// it had. Starting opens the inspector's panel. Unsaved changes and
    /// the undo steps stay when it ends.
    pub fn set_editing(&mut self, app: &mut Ui, on: bool) {
        if !self.options.enabled || on == self.agent.editing() {
            return;
        }
        self.agent.set_editing(app, on);
        if on && !self.place.open {
            let _ = self.open(app);
        }
        self.view.dirty = true;
        self.place.app_redraw = true;
    }

    /// The trace lane of the inspector's work, made when first needed.
    fn lane(&mut self) -> Arc<Mutex<Lane>> {
        self.lane.get_or_insert_with(|| Arc::new(Mutex::new(Lane::new("inspector", LaneKind::Tool)))).clone()
    }

    /// The node all of the inspector's nodes are under, in the UI they are in.
    fn outer(&self) -> Option<NodeId> {
        self.view.outer()
    }

    /// Destroy the nodes where they are.
    fn forget_nodes(&mut self, app: &mut Ui) {
        let ui = match (self.place.parent, &mut self.own) {
            (None, Some(own)) => own,
            _ => app,
        };
        self.view.forget(ui);
    }

    /// Show the inspector as a panel inside `parent` (a dock panel, a side
    /// bar). It fills `parent`. The app's input then reaches it through
    /// the `Ui` as usual; pass the actions to [`Inspector::handle`]. Its
    /// own nodes are left out of the tree it shows.
    pub fn mount(&mut self, app: &mut Ui, parent: NodeId) -> Result<(), Error> {
        self.forget_nodes(app);
        self.place.mount(parent);
        self.open(app)
    }

    /// Back from a panel (the panel was closed). The inspector is closed;
    /// the next [`Inspector::open`] shows it over the app.
    pub fn unmount(&mut self, app: &mut Ui) {
        if self.place.parent.is_none() {
            return;
        }
        self.close(app);
        self.forget_nodes(app);
        self.place.parent = None;
    }

    /// Move the inspector over the app ([`Mode::Overlay`]) or into its own
    /// window ([`Mode::Window`]). An open one stays open and keeps what it
    /// shows. A panel is made with [`Inspector::mount`].
    pub fn set_mode(&mut self, app: &mut Ui, mode: Mode) -> Result<(), Error> {
        if mode != Mode::Panel && self.place.mode() == Mode::Panel {
            self.forget_nodes(app);
        }
        if self.place.set_mode(mode)? && self.place.open {
            self.open(app)?;
        }
        self.view.dirty = true; // the Detach button's text
        Ok(())
    }

    /// `Some(Mode::Panel)` when the inspector wants the app to make it a
    /// panel ([`Inspector::mount`]). Taken once.
    pub fn take_request(&mut self) -> Option<Mode> {
        self.place.take_request()
    }

    /// Show the inspector.
    pub fn open(&mut self, app: &mut Ui) -> Result<(), Error> {
        if !self.options.enabled {
            return Err(Error::InvalidArgument("the inspector is off (it is on in debug and editor mode, or with RF_INSPECT=1)"));
        }
        if self.place.parent.is_none() && self.own.is_none() {
            self.own = Some(rf_tool::own_ui(app));
        }
        let (parent, window) = (self.place.parent, self.place.window);
        let ui = match (parent, &mut self.own) {
            (None, Some(own)) => own,
            _ => &mut *app,
        };
        self.view.build(ui, parent, window)?;
        // the Console tab shows the log lines from now on
        rf_inspect::logs::capture();
        // the Signals tab's change log records while the panel is open
        if !self.place.open {
            let _ = self.agent.call(app, "Signals.enable", &rf_inspect::Json::Null);
        }
        self.place.window_redraw = true;
        if !self.place.open {
            self.place.open = true;
            if self.view.selected.is_none() {
                let root = app.context().root();
                self.view.select_path(root, root.and_then(|n| link::path_in(app, n)));
            }
        }
        self.view.dirty = true;
        Ok(())
    }

    /// Hide the inspector. The highlight and the pick mode end.
    pub fn close(&mut self, app: &mut Ui) {
        if !self.place.open {
            return;
        }
        self.place.open = false;
        self.place.app_redraw |= self.place.mode() == Mode::Overlay;
        self.router.reset();
        self.agent.set_pick_mode(app, false);
        self.view.end(&mut Local { agent: &mut self.agent, ui: app });
        // closed: writes of signals cost nothing again
        let _ = self.agent.call(app, "Signals.disable", &rf_inspect::Json::Null);
        let ui = match (self.place.parent, &mut self.own) {
            (None, Some(own)) => own,
            _ => app,
        };
        self.view.show(ui, false);
    }

    pub fn toggle(&mut self, app: &mut Ui) -> Result<(), Error> {
        if self.place.open {
            self.close(app);
            Ok(())
        } else {
            self.open(app)
        }
    }

    /// Start or end picking. Starting opens the inspector.
    pub fn set_picking(&mut self, app: &mut Ui, on: bool) {
        if on && !self.place.open && self.open(app).is_err() {
            return;
        }
        self.agent.set_pick_mode(app, on);
        self.view.dirty = true;
    }

    /// Give the inspector an input event of the app's window before the
    /// app uses it. True when the inspector used it: a shortcut, a move or
    /// click while picking, or input for its panel over the app. When it
    /// is off this is one branch.
    pub fn event(&mut self, app: &mut Ui, input: &Input) -> bool {
        if !self.options.enabled {
            return false;
        }
        if self.options.pick_hotkey.as_ref().is_some_and(|h| h.is_pressed(input)) {
            let on = !self.agent.pick_mode();
            self.set_picking(app, on);
            return true;
        }
        if self.options.hotkey.as_ref().is_some_and(|h| h.is_pressed(input)) {
            let toggled = self.toggle(app);
            debug_assert!(toggled.is_ok(), "inspector: {toggled:?}");
            return true;
        }
        if self.options.edit_hotkey.as_ref().is_some_and(|h| h.is_pressed(input)) {
            let on = !self.agent.editing();
            self.set_editing(app, on);
            return true;
        }
        let lane = self.lane.clone();
        // over the app: input over the panel is the panel's, also while picking
        if self.place.open && self.place.mode() == Mode::Overlay
            && let (Some(own), Some(lane)) = (&mut self.own, &lane)
        {
            tool_scope!(lane, "inspector.input");
            if self.router.wants(false, own, app, input) {
                // (the pointer is over the panel: nothing is under it in the app)
                if matches!(input, Input::PointerMove { .. }) {
                    self.agent.pick_event(app, &Input::PointerLeave);
                    self.agent.edit_event(app, &Input::PointerLeave);
                }
                if matches!(input, Input::Key { key: Key::Escape, pressed: true, .. }) && own.editing().is_none() {
                    // Escape ends a pick first; then it closes the panel
                    // (not while the layout editor is on)
                    if self.agent.pick_mode() {
                        self.set_picking(app, false);
                    } else if !self.agent.editing() {
                        self.close(app);
                    }
                    return true;
                }
                // the editor's shortcuts (Delete, Ctrl+Z) while the panel has the keyboard
                if own.editing().is_none() && self.agent.edit_key(app, input) {
                    (self.place.app_redraw, self.view.dirty) = (true, true);
                    return true;
                }
                own.set_modifiers(app.modifiers());
                let actions = own.input(input.clone());
                let (commands, hovered) = (self.view.commands(own, &actions), self.view.hover_target(own));
                self.after_input(app, commands, hovered);
                return true;
            }
        }
        // docked: input for the panel goes to the app's UI, where the panel is
        if let Some(used) = self.for_panel(app, input) {
            return used;
        }
        // a pick of the app's own nodes: the pointer marks and picks, Escape
        // ends it (also the release of the click that picked)
        let picking = self.agent.pick_mode();
        if self.agent.pick_event(app, input) {
            self.view.dirty |= picking != self.agent.pick_mode();
            return true;
        }
        if picking {
            return false;
        }
        // the layout editor (opt-in, like a design tool): a click selects,
        // a drag moves, its keys edit; Escape with nothing selected ends it
        if matches!(input, Input::Key { key: Key::Escape, pressed: true, .. }) && self.agent.edit_idle() {
            self.set_editing(app, false);
            return true;
        }
        let used = self.agent.edit_event(app, input);
        self.place.app_redraw |= used;
        used
    }

    /// Docked: is `input` for the inspector's panel in the app's UI?
    /// `None`: no, it is for the app. `Some(used)`: yes, and `used` says
    /// whether the inspector took it (an editor shortcut); else the app's
    /// UI gives it to the panel. A press over the panel keeps the pointer
    /// there until its release, the wheel goes where the pointer is, and
    /// keys go there while the app's focus is in the panel.
    fn for_panel(&mut self, app: &mut Ui, input: &Input) -> Option<bool> {
        let outer = self.outer().filter(|_| self.is_docked() && self.place.open)?;
        let inside = |app: &Ui, n: Option<NodeId>| n.is_some_and(|n| app.context().tree().is_ancestor(outer, n));
        let mine = match *input {
            Input::PointerMove { x, y } => {
                self.pointer = Some((x, y));
                let over = self.panel_press || inside(app, app.node_at(x, y));
                if over {
                    // (nothing of the app is under the pointer)
                    self.agent.pick_event(app, &Input::PointerLeave);
                    self.agent.edit_event(app, &Input::PointerLeave);
                }
                over
            }
            Input::PointerDown { x, y, .. } => {
                self.pointer = Some((x, y));
                self.panel_press = inside(app, app.node_at(x, y));
                // a press in the app gives the keys back to the app (also
                // when a pick or the editor takes the press)
                if !self.panel_press && inside(app, app.focused()) {
                    app.focus(None);
                }
                self.panel_press
            }
            Input::PointerUp { .. } | Input::PointerCancel => std::mem::take(&mut self.panel_press),
            Input::Wheel { .. } | Input::Scroll { .. } | Input::ScrollPhase(_) => self.pointer.is_some_and(|(x, y)| inside(app, app.node_at(x, y))),
            Input::Key { .. } | Input::Text(_) | Input::ImePreedit(_) if inside(app, app.focused()) => {
                // Escape in a field ends the field's edit; elsewhere it ends a pick
                if matches!(input, Input::Key { key: Key::Escape, pressed: true, .. }) && app.editing().is_none() && self.agent.pick_mode() {
                    return None;
                }
                if app.editing().is_none() && self.agent.edit_key(app, input) {
                    self.place.app_redraw = true;
                    self.view.dirty = true;
                    return Some(true);
                }
                true
            }
            _ => false,
        };
        mine.then_some(false)
    }

    /// After input went to the UI the panel is in: do what its actions ask
    /// for, and mark the node of the tree row under the pointer.
    fn after_input(&mut self, app: &mut Ui, commands: Vec<view::Command>, hovered: Option<String>) {
        // (what the panel did to the app shows in the app's next frame)
        self.place.app_redraw |= self.agent.editing() && !commands.is_empty();
        if self.view.run(&mut Local { agent: &mut self.agent, ui: app }, &mut self.place, commands) {
            self.close(app);
        } else {
            self.view.set_hover(&mut Local { agent: &mut self.agent, ui: app }, hovered);
        }
    }

    /// An input event of the inspector's own window: all of it is the
    /// inspector's. `mods` are the modifiers held.
    pub fn window_event(&mut self, app: &mut Ui, input: &Input, mods: Modifiers) -> bool {
        if !self.place.open || self.place.mode() != Mode::Window {
            return false;
        }
        let lane = self.lane();
        let Some(own) = &mut self.own else { return false };
        tool_scope!(lane, "inspector.input");
        own.set_modifiers(mods);
        if [&self.options.hotkey, &self.options.pick_hotkey].into_iter().flatten().any(|h| h.is_pressed(input)) {
            let pick = self.options.pick_hotkey.as_ref().is_some_and(|h| h.is_pressed(input));
            if pick {
                let on = !self.agent.pick_mode();
                self.agent.set_pick_mode(app, on);
                self.view.dirty = true;
            } else {
                self.close(app);
            }
            return true;
        }
        let actions = own.input(input.clone());
        let (commands, hovered) = (self.view.commands(own, &actions), self.view.hover_target(own));
        self.after_input(app, commands, hovered);
        self.place.window_redraw = true;
        true
    }

    /// True when keys and typed text go to the inspector over the app: its
    /// panel was clicked last, or one of its text fields is being edited.
    pub fn takes_keys(&self) -> bool {
        let editing = self.own.as_ref().is_some_and(|own| own.editing().is_some());
        self.place.open && self.place.mode() == Mode::Overlay && (self.router.keys || editing)
    }

    /// Pasted text for the inspector's text field (when
    /// [`Inspector::takes_keys`], or in its own window).
    pub fn insert_text(&mut self, app: &mut Ui, text: &str) {
        let window = self.place.open && self.place.mode() == Mode::Window;
        if let (true, Some(own)) = (self.takes_keys() || window, &mut self.own) {
            let actions = own.insert_text(text);
            let (commands, hovered) = (self.view.commands(own, &actions), self.view.hover_target(own));
            self.after_input(app, commands, hovered);
        }
    }

    /// Run one of the inspector's own actions (names that start with
    /// [`ACTION_PREFIX`]). False for other actions. Only needed while the
    /// inspector is a panel of the app: elsewhere it gets its actions itself.
    pub fn handle(&mut self, app: &mut Ui, action: &Action) -> bool {
        if !action.name.starts_with(ACTION_PREFIX) {
            return false;
        }
        if self.is_docked() {
            let (commands, hovered) = (self.view.commands(app, std::slice::from_ref(action)), self.view.hover_target(app));
            self.after_input(app, commands, hovered);
        }
        true
    }

    /// Once per turn of the app's loop, before `Ui::needs_render`: follow a
    /// pick, do the moves asked for in the panel, and bring the panel up
    /// to date with the app. Returns true when the app's window must be
    /// drawn again. One branch while the inspector is off or closed.
    pub fn frame(&mut self, app: &mut Ui) -> bool {
        if !self.options.enabled || (!self.place.open && !self.options.open_at_start && !self.options.edit_at_start && !self.agent.pick_mode() && !self.agent.editing() && self.view.pick_seen == self.agent.versions(app).pick) {
            return std::mem::take(&mut self.place.app_redraw);
        }
        if std::mem::take(&mut self.options.edit_at_start) {
            self.set_editing(app, true);
        }
        if self.agent.editing() {
            // the handles follow the layout; the docked panel is not edited
            let skip = self.outer().filter(|_| self.is_docked() && self.place.open);
            self.agent.set_edit_skip(skip);
            self.agent.edit_frame(app);
        }
        if std::mem::take(&mut self.options.open_at_start) {
            let opened = self.open(app);
            debug_assert!(opened.is_ok(), "inspector: {opened:?}");
        }
        // a pick (here or by a remote client) selects the node and shows the panel
        let pick = self.agent.versions(app).pick;
        if pick != self.view.pick_seen {
            self.view.pick_seen = pick;
            let picked = self.agent.picked();
            // a pick on a part of a native widget selects the part
            match (picked, self.agent.picked_part().map(str::to_string)) {
                (Some(owner), Some(part)) => self.view.select_part(&mut Local { agent: &mut self.agent, ui: app }, owner, &part),
                _ => self.view.select(&mut Local { agent: &mut self.agent, ui: app }, picked),
            }
            self.view.picked(picked, self.agent.picked_part());
            if !self.place.open {
                let _ = self.open(app);
            }
        }
        if let Some(mode) = self.place.take_move() {
            let moved = self.set_mode(app, mode);
            debug_assert!(moved.is_ok(), "inspector: {moved:?}");
        }
        let app_redraw = std::mem::take(&mut self.place.app_redraw);
        // the panel's node is gone (a new dock layout): closed, and over the app next time
        if self.place.parent.is_some() && self.outer().is_none_or(|n| app.context().node(n).is_none()) {
            self.place.open = false;
            self.view.end(&mut Local { agent: &mut self.agent, ui: app });
            self.view.forget(app);
            self.place.parent = None;
            return app_redraw;
        }
        if !self.place.open {
            return app_redraw;
        }
        let lane = self.lane();
        tool_scope!(lane, "inspector.frame");
        let (viewport, mode, now) = (app.viewport(), self.place.mode(), app.now());
        // what the app shows changed: refresh, but not with every frame of an animation
        let versions = self.agent.versions(app);
        let due = now - self.refreshed >= REFRESH || now < self.refreshed;
        if self.view.dirty || ((versions != self.view.seen || self.view.wants_tick()) && due) {
            self.refreshed = now;
            self.view.gather(&mut Local { agent: &mut self.agent, ui: app }, self.place.parent.is_some());
        }
        // a panel of the app: the row under the app's pointer marks its node
        if self.place.parent.is_some() {
            let hovered = self.view.hover_target(app);
            self.view.set_hover(&mut Local { agent: &mut self.agent, ui: app }, hovered);
        }
        let ui = match (self.place.parent, &mut self.own) {
            (None, Some(own)) => {
                self.theme.follow(own, app, &THEME_VARS, "rf-inspector-theme");
                own
            }
            _ => &mut *app,
        };
        let changed = self.view.sync(ui, self.place.window, self.agent.pick_mode());
        match mode {
            Mode::Panel => changed || app_redraw,
            Mode::Window => {
                self.place.window_redraw |= changed;
                app_redraw
            }
            Mode::Overlay => {
                let own = self.own.as_mut().expect("open over the app");
                own.needs_render(viewport.0, viewport.1) || changed || app_redraw
            }
        }
    }

    /// The inspector's picture for its own window of `width x height`
    /// logical pixels, when it must be drawn (it changed, or `force`).
    pub fn window_frame(&mut self, width: f32, height: f32, force: bool) -> Option<OverlayFrame<'_>> {
        if !self.place.open || self.place.mode() != Mode::Window {
            return None;
        }
        let lane = self.lane.as_ref()?;
        let ui = self.own.as_mut()?;
        let changed = {
            tool_scope!(lane, "inspector.layout");
            std::mem::take(&mut self.place.window_redraw) | force | ui.needs_render(width, height)
        };
        if !changed {
            return None;
        }
        Some(OverlayFrame { ui, lane: lane.lock().unwrap_or_else(|e| e.into_inner()) })
    }

    /// The inspector's picture over the app: its own UI and the lane to
    /// record its drawing on. `None` when it is closed or not over the app.
    pub fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        if !self.place.open || self.place.mode() != Mode::Overlay {
            return None;
        }
        let lane = self.lane.as_ref()?;
        let ui = self.own.as_mut()?;
        Some(OverlayFrame { ui, lane: lane.lock().unwrap_or_else(|e| e.into_inner()) })
    }

    /// How long the app's loop may sleep before the inspector wants a
    /// turn: only while it waits to show a change of the app.
    pub fn timeout(&self, app: &Ui) -> Option<Duration> {
        if !self.place.open || (self.agent.versions(app) == self.view.seen && !self.view.wants_tick()) {
            return None;
        }
        Some(Duration::from_secs_f64((REFRESH - (app.now() - self.refreshed)).clamp(0.0, REFRESH)))
    }

    /// The warnings of the inspector's own UI (problems in its markup or
    /// styles), for tests. A panel of the app warns through the app's UI.
    pub fn take_warnings(&mut self) -> Vec<String> {
        self.own.as_mut().map(Ui::take_warnings).unwrap_or_default()
    }

    /// A part of the panel, once it was opened, for apps and tests:
    /// `"window"` (all of it), `"panel"`, `"tree"`, `"tabs"`, `"content"`.
    pub fn node(&self, part: &str) -> Option<NodeId> {
        self.view.node(part)
    }
}

/// The inspector as a tool of an app (rf-app shows it: `rf_app::tools`).
impl rf_tool::Tool for Inspector {
    fn window(&self) -> (&'static str, u32, u32) {
        ("Inspector", 520, 760)
    }
    fn is_open(&self) -> bool {
        Inspector::is_open(self)
    }
    fn mode(&self) -> Mode {
        Inspector::mode(self)
    }
    fn open(&mut self, app: &mut Ui) -> Result<(), Error> {
        Inspector::open(self, app)
    }
    fn mount(&mut self, app: &mut Ui, parent: NodeId) -> Result<(), Error> {
        Inspector::mount(self, app, parent)
    }
    fn unmount(&mut self, app: &mut Ui) {
        Inspector::unmount(self, app)
    }
    fn is_docked(&self) -> bool {
        Inspector::is_docked(self)
    }
    fn take_request(&mut self) -> Option<Mode> {
        Inspector::take_request(self)
    }
    fn handle(&mut self, app: &mut Ui, action: &Action) -> bool {
        Inspector::handle(self, app, action)
    }
    fn set_mode(&mut self, app: &mut Ui, mode: Mode) -> Result<(), Error> {
        Inspector::set_mode(self, app, mode)
    }
    fn close(&mut self, app: &mut Ui) {
        Inspector::close(self, app)
    }
    fn editing(&self) -> bool {
        self.ui().is_some_and(|own| own.editing().is_some())
    }
    fn takes_keys(&self) -> bool {
        Inspector::takes_keys(self)
    }
    fn insert_text(&mut self, app: &mut Ui, text: &str) {
        Inspector::insert_text(self, app, text)
    }
    fn take_clipboard_requests(&mut self) -> Vec<renderfi::ClipboardRequest> {
        self.own.as_mut().map(Ui::take_clipboard_requests).unwrap_or_default()
    }
    fn event(&mut self, app: &mut Ui, input: &Input) -> bool {
        Inspector::event(self, app, input)
    }
    fn window_event(&mut self, app: &mut Ui, input: &Input, mods: Modifiers) -> bool {
        Inspector::window_event(self, app, input, mods)
    }
    fn frame(&mut self, app: &mut Ui) -> bool {
        Inspector::frame(self, app)
    }
    fn window_frame(&mut self, width: f32, height: f32, force: bool) -> Option<OverlayFrame<'_>> {
        Inspector::window_frame(self, width, height, force)
    }
    fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        Inspector::overlay(self)
    }
    fn timeout(&self, app: &Ui) -> Option<Duration> {
        Inspector::timeout(self, app)
    }
    fn hotkeys(&self) -> Vec<Hotkey> {
        let o = &self.options;
        if !o.enabled {
            return Vec::new();
        }
        [&o.pick_hotkey, &o.hotkey, &o.edit_hotkey].into_iter().flatten().cloned().collect()
    }
    fn holds_pointer(&self) -> bool {
        // (a pick over a panel of the app goes through the app's UI)
        let over = self.place.open && self.place.mode() == Mode::Overlay;
        self.options.enabled && ((self.agent.pick_mode() && !self.is_docked()) || (over && self.router.holds()))
    }
    fn holds_wheel(&self) -> bool {
        // (a waiting pick leaves the wheel to the app; a drag over the panel keeps it)
        let over = self.place.open && self.place.mode() == Mode::Overlay;
        self.options.enabled && over && self.router.holds()
    }
}
