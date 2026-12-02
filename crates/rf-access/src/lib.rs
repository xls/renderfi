//! rf-access: renderfi's accessibility tree for screen readers.
//!
//! A [`Bridge`] gives the tree of each window's [`Ui`] to the OS
//! accessibility API and brings back what the screen reader asks for
//! (press this button, focus that field, set this slider) as
//! [`Request`]s, which [`apply`] turns into ordinary renderfi [`Action`]s.
//! An app has one bridge; each window is one frame in it ([`Bridge::window`]).
//!
//! - Linux: AT-SPI2 over D-Bus (Orca), with `rf-dbus`. The bridge only
//!   starts when the accessibility bus says assistive technology is on
//!   (`org.a11y.Status` `IsEnabled` or `ScreenReaderEnabled`), or when the
//!   app asks with [`Options::force`] or `RF_ACCESSIBILITY=1`. It starts
//!   later when a screen reader is turned on while the app runs.
//! - Windows: UI Automation (Narrator, NVDA, JAWS). The window answers
//!   `WM_GETOBJECT`; the bridge turns on at the first request of a client.
//! - macOS: NSAccessibility (VoiceOver), in the process, through the
//!   window's content view; the bridge turns on at the first question.
//! - Web: a hidden copy of the tree in the page, with ARIA roles, that
//!   the browser gives to the screen reader. It is built only after the
//!   page turns it on (see `web/renderfi.js`).
//!
//! Text fields give their role, name, value and editable state, and take a
//! new text ([`Request::SetText`]: the same `on-change` action as typing).
//! A password field is one for the OS too (UIA `IsPassword`, AT-SPI
//! `PASSWORD_TEXT`, AX `AXSecureTextField`) and its value is mask dots, so
//! password managers (1Password, Bitwarden, KeePassXC's auto-type) find
//! and fill it without seeing its text.
//!
//! The OS window of each bridge window comes with [`Window::set_native`]
//! (rf-app does it). See `backend/mod.rs` and `docs/DESIGN.md` (2.4.4).
//!
//! # Cost
//!
//! While no screen reader runs, [`Bridge::update`] is one atomic load. All
//! D-Bus work runs on the bridge's own threads; the UI thread never waits
//! for it. While a screen reader runs, the UI thread builds a [`Snapshot`]
//! after a drawn frame (one walk of the tree) and moves it to the bridge
//! thread, which compares it with the last one and announces only the
//! changes. During animations (frames without input) at most
//! [`Options::snapshots_per_second`] snapshots are built; after input the
//! next one is built at once.
//!
//! # Use
//!
//! ```no_run
//! # let mut ui = renderfi::Ui::new();
//! let mut access = rf_access::Bridge::start(rf_access::Options::new("My App"), || { /* wake the event loop */ });
//! loop {
//!     // ... handle input events ...
//!     for action in access.actions(&mut ui) {
//!         // handle it like an action from ui.input()
//!     }
//!     // ... update and draw; `drew` is true when a frame was drawn ...
//!     # let drew = true;
//!     access.update(&ui, drew);
//! }
//! ```
//!
//! Environment: `RF_ACCESSIBILITY=1` starts the bridge even when no screen
//! reader runs, `RF_ACCESSIBILITY=0` (or `NO_AT_BRIDGE=1`) keeps it off.

// An OS without a backend does not use the link to the UI thread.
#![cfg_attr(not(any(target_os = "linux", target_os = "windows", target_os = "macos", target_arch = "wasm32")), allow(dead_code))]

mod backend;
pub mod text;
pub mod tree;

use renderfi::{Action, Input, Key, Modifiers, NodeId, Ui, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use rf_util::time::Instant;
use std::time::Duration;

pub use text::TextGeometry;
pub use tree::{AccessId, Caret, Change, Item, Live, Range, RelationKind, Snapshot, Table, diff};

/// The app's own name for one of its windows (rf-app uses the platform's
/// window id). The window of [`Bridge::update`] and the other short calls
/// is [`MAIN`].
pub type WindowKey = u64;

/// The window of the calls without a window ([`Bridge::update`], ...).
pub const MAIN: WindowKey = 0;

/// The name of the action that asks the app to copy, cut or paste for a
/// screen reader ([`Request::Clipboard`]): its `event` is "copy", "cut" or
/// "paste", the text to copy is selected in the field, and a paste goes
/// in place of the selection. The app owns the clipboard, as for keys.
pub const CLIPBOARD: &str = "access:clipboard";

/// The `event` of the action a screen reader's new value for a slider or
/// number field makes ([`Request::SetValue`]): it goes to the node's
/// `on-key` handler (rf-widgets handles it), or else its `on-change`
/// handler, with the number in `payload`.
pub const SET_VALUE: &str = "set-value";

/// The `event` of the action a screen reader's "open" of a tree item
/// makes ([`Request::Expand`]): it goes to the item's `on-click` handler
/// (the rf-widgets tree-view handles it). Closing is [`COLLAPSE`].
pub const EXPAND: &str = "expand";
/// See [`EXPAND`].
pub const COLLAPSE: &str = "collapse";

/// How to start a bridge.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The application's name, as screen readers say it.
    pub app_name: String,
    /// Start even when no screen reader is running.
    pub force: bool,
    /// At most this many snapshots per second while frames come without
    /// input (animations, a terminal's output). 0: the default (10);
    /// `u32::MAX`: no limit.
    pub snapshots_per_second: u32,
    /// Linux: the session bus address (default: `DBUS_SESSION_BUS_ADDRESS`).
    /// Tests give a private bus here.
    pub session_address: Option<String>,
    /// Linux: the accessibility bus address (default: asked from the
    /// session bus with `org.a11y.Bus.GetAddress`, or `AT_SPI_BUS_ADDRESS`).
    pub a11y_address: Option<String>,
}

impl Options {
    pub fn new(app_name: &str) -> Options {
        Options { app_name: app_name.into(), ..Default::default() }
    }
}

/// What the clipboard should do for a screen reader (see [`CLIPBOARD`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardOp {
    Copy,
    Cut,
    Paste,
}

impl ClipboardOp {
    pub fn event(self) -> &'static str {
        match self {
            ClipboardOp::Copy => "copy",
            ClipboardOp::Cut => "cut",
            ClipboardOp::Paste => "paste",
        }
    }
}

/// The OS window behind a window of the bridge. The backends that answer
/// in the process need it: UIA answers `WM_GETOBJECT` of the `HWND`,
/// NSAccessibility answers through the window's content view. rf-app
/// gives it from rf-platform's `RawHandle` ([`Window::set_native`]).
/// Pointers are kept as numbers so the bridge stays `Send`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Native {
    /// Not known (Linux needs none).
    #[default]
    None,
    /// Windows: the window (`HWND`).
    Win32 { hwnd: usize },
    /// macOS: the content view (`NSView*`) and its `NSWindow*`.
    AppKit { view: usize, window: usize },
    /// The canvas of a web page (one per page).
    Web,
}

/// What a screen reader asked the app to do. Text offsets are characters.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Press or toggle: a click without the pointer.
    Click(AccessId),
    /// Move the keyboard focus there (a field starts editing).
    Focus(AccessId),
    /// Replace the text of a field.
    SetText(AccessId, String),
    /// An action of a part inside a native widget, by the widget's own
    /// name ("select", "increment"...).
    Part(AccessId, &'static str),
    /// A new value for a slider or number field (see [`SET_VALUE`]).
    SetValue(AccessId, f64),
    /// Select characters `start..end` of a field; equal: move the caret.
    Select(AccessId, usize, usize),
    /// Replace characters `start..end` of a field's text: an insert when
    /// they are equal, a delete when the text is empty.
    Edit(AccessId, usize, usize, String),
    /// Copy or cut characters `start..end`, or paste at `start` (see
    /// [`CLIPBOARD`]).
    Clipboard(AccessId, ClipboardOp, usize, usize),
    /// Scroll every container around the node so that it shows.
    ScrollIntoView(AccessId),
    /// One step up (true) or down (false) of a slider or spin button, as
    /// the arrow keys do. (A scroll bar takes a new value instead.)
    Step(AccessId, bool),
    /// Open (true) or close (false) a tree item, a combo box, an
    /// accordion section.
    Expand(AccessId, bool),
}

/// What the UI thread sends to a backend.
// Only an OS with a backend reads the fields.
#[derive(Debug)]
pub(crate) enum Update {
    Snapshot(WindowKey, Snapshot),
    /// The OS window behind a window of the bridge.
    // (AT-SPI on Linux needs no OS window)
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Native(WindowKey, Native),
    Window { key: WindowKey, title: String, focused: bool },
    /// Where the window is: its top left corner on the screen in device
    /// pixels when the window system tells (X11), and its scale.
    Geometry { key: WindowKey, origin: Option<(i32, i32)>, scale: f32 },
    Close(WindowKey),
    Quit,
}

/// The link between the UI thread and a backend's threads.
#[derive(Clone)]
pub(crate) struct Link {
    /// A screen reader listens: the UI sends snapshots.
    active: Arc<AtomicBool>,
    /// Goes up when the backend wants a snapshot of every window even if
    /// no frame is drawn.
    fresh: Arc<AtomicU64>,
    requests: mpsc::Sender<(WindowKey, Request)>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Link {
    fn new(wake: Arc<dyn Fn() + Send + Sync>) -> (Link, mpsc::Receiver<(WindowKey, Request)>) {
        let (tx, rx) = mpsc::channel();
        (Link { active: Arc::default(), fresh: Arc::default(), requests: tx, wake }, rx)
    }

    /// Sends a request for a window to the UI thread and wakes it.
    pub(crate) fn request(&self, window: WindowKey, r: Request) {
        if self.requests.send((window, r)).is_ok() {
            (self.wake)();
        }
    }

    /// Turns snapshots on (the UI then sends one soon) or off.
    pub(crate) fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Release);
        if on {
            self.fresh.fetch_add(1, Ordering::AcqRel);
            (self.wake)();
        }
    }

    /// True while snapshots are on. (Some backends use this and
    /// `refresh`, others do not.)
    #[allow(dead_code)]
    pub(crate) fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Asks for a snapshot of every window soon, even if no frame is
    /// drawn (a backend that has no copy of the tree yet).
    #[allow(dead_code)]
    pub(crate) fn refresh(&self) {
        self.fresh.fetch_add(1, Ordering::AcqRel);
        (self.wake)();
    }
}

/// Wakes the UI thread at a time, from a thread of its own, so a snapshot
/// held back during an animation is sent when the animation ends.
struct Timer {
    tx: mpsc::Sender<Instant>,
}

impl Timer {
    fn start(fresh: Arc<AtomicU64>, wake: Arc<dyn Fn() + Send + Sync>) -> Option<Timer> {
        let (tx, rx) = mpsc::channel::<Instant>();
        let run = move || {
            let mut next: Option<Instant> = None;
            loop {
                let got = match next {
                    None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                    Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
                };
                match got {
                    Ok(t) => next = Some(next.map_or(t, |n| n.min(t))),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        next = None;
                        fresh.fetch_add(1, Ordering::AcqRel);
                        wake();
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        };
        std::thread::Builder::new().name("rf-access-timer".into()).spawn(run).ok()?;
        Some(Timer { tx })
    }
}

/// What the bridge keeps of one window on the UI thread.
struct WindowState {
    key: WindowKey,
    title: String,
    focused: bool,
    geometry: (Option<(i32, i32)>, f32),
    native: Native,
    /// The title and focus were sent to the backend.
    told: bool,
    /// The last `fresh` generation this window answered.
    fresh_seen: u64,
    /// `Ui::input_serial` at the last snapshot.
    input_seen: u64,
    /// A screen reader's request was applied since the last snapshot.
    asked: bool,
    /// A snapshot was held back (too soon after the last one).
    held: bool,
    last_sent: Option<Instant>,
}

/// The accessibility bridge of an app. Create it on the UI thread.
pub struct Bridge {
    link: Link,
    post: Option<Box<dyn Fn(Update) + Send>>,
    requests: mpsc::Receiver<(WindowKey, Request)>,
    /// Requests read for other windows than the one asked.
    waiting: Vec<(WindowKey, Request)>,
    windows: Vec<WindowState>,
    app_name: String,
    interval: Duration,
    timer: Option<Timer>,
}

impl Bridge {
    /// Starts the bridge for this OS. `wake` is called from the bridge's
    /// threads when there is something for the UI thread (a request, or a
    /// screen reader started); it should wake the event loop (with
    /// rf-platform: `Waker::wake`). Without the `bridge` feature this is
    /// [`Bridge::off`].
    pub fn start(options: Options, wake: impl Fn() + Send + Sync + 'static) -> Bridge {
        let asked = rf_util::env::flag("RF_ACCESSIBILITY");
        let off = match asked {
            Some(on) => !on,
            None => std::env::var("NO_AT_BRIDGE").as_deref() == Ok("1"),
        };
        let force = options.force || asked == Some(true);
        let mut b = Bridge::with_wake(Arc::new(wake), &options);
        // (without the `bridge` feature the OS code is left out)
        if cfg!(feature = "bridge") && !off {
            b.post = backend::start(Options { force, ..options }, b.link.clone());
        }
        b
    }

    /// A bridge that does nothing.
    pub fn off() -> Bridge {
        Bridge::with_wake(Arc::new(|| {}), &Options::default())
    }

    fn with_wake(wake: Arc<dyn Fn() + Send + Sync>, options: &Options) -> Bridge {
        let (link, requests) = Link::new(wake);
        let rate = if options.snapshots_per_second == 0 { 10 } else { options.snapshots_per_second };
        Bridge {
            link,
            post: None,
            requests,
            waiting: Vec::new(),
            windows: Vec::new(),
            app_name: options.app_name.clone(),
            interval: Duration::from_secs(1) / rate,
            timer: None,
        }
    }

    /// True while a screen reader listens.
    pub fn is_active(&self) -> bool {
        self.link.active.load(Ordering::Acquire)
    }

    /// One window of the app, by the app's own key for it (rf-app: the
    /// platform window id). Its frame appears with its first snapshot.
    pub fn window(&mut self, key: WindowKey) -> Window<'_> {
        let at = match self.windows.iter().position(|w| w.key == key) {
            Some(i) => i,
            None => {
                let title = self.app_name.clone();
                self.windows.push(WindowState { key, title, focused: key == MAIN, geometry: (None, 1.0), native: Native::None, told: false, fresh_seen: 0, input_seen: 0, asked: false, held: false, last_sent: None });
                self.windows.len() - 1
            }
        };
        Window { bridge: self, at }
    }

    /// [`Window::update`] of the main window.
    pub fn update(&mut self, ui: &Ui, drew: bool) {
        if self.is_active() {
            self.window(MAIN).update(ui, drew);
        }
    }

    /// [`Window::set_window`] of the main window.
    pub fn set_window(&mut self, title: &str, focused: bool) {
        self.window(MAIN).set_window(title, focused);
    }

    /// [`Window::set_geometry`] of the main window.
    pub fn set_geometry(&mut self, origin: Option<(i32, i32)>, scale: f32) {
        self.window(MAIN).set_geometry(origin, scale);
    }

    /// [`Window::set_native`] of the main window.
    pub fn set_native(&mut self, native: Native) {
        self.window(MAIN).set_native(native);
    }

    /// The requests for the main window that came since the last call.
    pub fn requests(&mut self) -> Vec<Request> {
        self.window(MAIN).requests()
    }

    /// [`Window::actions`] of the main window.
    pub fn actions(&mut self, ui: &mut Ui) -> Vec<Action> {
        self.window(MAIN).actions(ui)
    }

    fn post(&self, u: Update) {
        if let Some(post) = &self.post {
            post(u);
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.post(Update::Quit);
    }
}

/// One window of a [`Bridge`] (see [`Bridge::window`]).
pub struct Window<'a> {
    bridge: &'a mut Bridge,
    at: usize,
}

impl Window<'_> {
    fn state(&mut self) -> &mut WindowState {
        &mut self.bridge.windows[self.at]
    }

    /// Call after each turn of the event loop; `drew` tells whether a
    /// frame was drawn. Sends the tree when a screen reader listens and
    /// the tree may have changed: at once after input, else at most
    /// [`Options::snapshots_per_second`] times a second (a held back
    /// snapshot is sent later; the bridge wakes the loop for it). Costs
    /// nothing while no screen reader runs.
    pub fn update(&mut self, ui: &Ui, drew: bool) {
        if !self.bridge.is_active() {
            return;
        }
        let generation = self.bridge.link.fresh.load(Ordering::Acquire);
        let interval = self.bridge.interval;
        let now = Instant::now();
        let w = self.state();
        let fresh = generation != w.fresh_seen;
        w.fresh_seen = generation;
        if !(drew || fresh || w.held) {
            return;
        }
        let input = w.asked || ui.input_serial() != w.input_seen;
        let due = w.last_sent.map(|t| t + interval).filter(|&t| t > now);
        if let Some(due) = due.filter(|_| !input) {
            // too soon after the last one, and no input: later
            w.held = true;
            let b = &mut *self.bridge;
            if b.timer.is_none() {
                b.timer = Timer::start(b.link.fresh.clone(), b.link.wake.clone());
            }
            if let Some(t) = &b.timer {
                let _ = t.tx.send(due);
            }
            return;
        }
        (w.held, w.asked, w.input_seen, w.last_sent) = (false, false, ui.input_serial(), Some(now));
        let key = w.key;
        if let Some(s) = Snapshot::capture(ui) {
            self.bridge.post(Update::Snapshot(key, s));
        }
    }

    /// Tell the bridge the window's title and whether it has the focus
    /// (screen readers follow the active window).
    pub fn set_window(&mut self, title: &str, focused: bool) {
        let w = self.state();
        if w.title == title && w.focused == focused && w.told {
            return;
        }
        (w.title, w.focused, w.told) = (title.to_string(), focused, true);
        let key = w.key;
        self.bridge.post(Update::Window { key, title: title.to_string(), focused });
    }

    /// Where the window is on the screen: its top left corner in device
    /// pixels when the window system tells (rf-platform:
    /// `Window::screen_position`, X11 only), and its scale. Then screen
    /// readers get screen coordinates; without an origin (Wayland) they
    /// get coordinates relative to the window. Cheap: sends only changes.
    pub fn set_geometry(&mut self, origin: Option<(i32, i32)>, scale: f32) {
        let w = self.state();
        if w.geometry == (origin, scale) {
            return;
        }
        w.geometry = (origin, scale);
        let key = w.key;
        self.bridge.post(Update::Geometry { key, origin, scale });
    }

    /// The OS window behind this window (rf-app gives it from
    /// rf-platform's `RawHandle`). Windows and macOS need it before a
    /// screen reader can ask anything: call it while the window lives,
    /// also while no screen reader runs. Cheap: sends only changes.
    pub fn set_native(&mut self, native: Native) {
        let w = self.state();
        if w.native == native {
            return;
        }
        w.native = native;
        let key = w.key;
        self.bridge.post(Update::Native(key, native));
    }

    /// The requests for this window that came since the last call.
    pub fn requests(&mut self) -> Vec<Request> {
        let key = self.state().key;
        let b = &mut *self.bridge;
        b.waiting.extend(b.requests.try_iter());
        let (mine, rest) = std::mem::take(&mut b.waiting).into_iter().partition(|(k, _)| *k == key);
        b.waiting = rest;
        mine.into_iter().map(|(_, r)| r).collect()
    }

    /// Applies the requests for this window that came since the last call
    /// and returns the actions they caused (see [`apply`]). The next
    /// snapshot then goes out at once, as after input.
    pub fn actions(&mut self, ui: &mut Ui) -> Vec<Action> {
        let rs = self.requests();
        if !rs.is_empty() {
            self.state().asked = true;
        }
        rs.into_iter().flat_map(|r| apply(ui, r)).collect()
    }

    /// The window closed: its frame goes away.
    pub fn close(self) {
        let key = self.bridge.windows.remove(self.at).key;
        self.bridge.post(Update::Close(key));
    }
}

/// Carries out a request on `ui`, as the user would by hand. Returns the
/// actions it caused (a click's `on-click`, a field's `on-change`, a
/// [`CLIPBOARD`] or [`SET_VALUE`] action), for the app to handle like
/// those from [`Ui::input`] (with rf-widgets: give them to
/// `Widgets::handle` first).
pub fn apply(ui: &mut Ui, request: Request) -> Vec<Action> {
    match request {
        // a native widget's part acts through the widget, which may make actions
        Request::Part(id, action) => part_action(ui, id, action),
        Request::Click(id) => ui.activate(id.node),
        Request::Focus(id) => {
            ui.focus(Some(id.node));
            Vec::new()
        }
        // As a paste over the whole text: the field's `on-change` action
        // comes as for typing (renderfi sends it for each change of the
        // text; there is no separate commit event), max-length and
        // readonly hold, and undo takes it back in one step. A browser's
        // autofill does the same (an input event, then change). The same
        // text again changes nothing and makes no action.
        Request::SetText(id, text) => {
            let n = id.node;
            ui.focus(Some(n));
            if ui.editing() != Some(n) {
                return Vec::new();
            }
            let old = match ui.get(n, "text") {
                Ok(Value::String(s)) => s.to_string(),
                _ => String::new(),
            };
            if old == text {
                return Vec::new();
            }
            // (not a select-all key: those differ between systems)
            ui.select_text(n, 0, old.len());
            ui.insert_text(&text)
        }
        // a scroll bar (or a native widget's part with a number) takes the value itself
        Request::SetValue(id, v) if id.part != 0 => {
            if ui.access_set_value(id.node, id.part, v) {
                ui.take_actions()
            } else {
                Vec::new()
            }
        }
        Request::SetValue(id, v) => {
            let handler = |p: &str| ui.get(id.node, p).ok().and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(Arc::<str>::from));
            match handler("on-key").or_else(|| handler("on-change")) {
                Some(name) if id.part == 0 => vec![action(name, SET_VALUE, id.node, Value::Float(v))],
                _ => Vec::new(),
            }
        }
        Request::Select(id, a, b) => {
            select_chars(ui, id.node, a, b);
            Vec::new()
        }
        Request::Edit(id, a, b, text) => {
            if !select_chars(ui, id.node, a, b) {
                return Vec::new();
            }
            ui.insert_text(&text)
        }
        // a password does not leave its field, as in browsers
        Request::Clipboard(id, ClipboardOp::Copy | ClipboardOp::Cut, ..) if ui.is_password(id.node) => Vec::new(),
        Request::Clipboard(id, op, a, b) => {
            let b = if op == ClipboardOp::Paste { a } else { b };
            if !select_chars(ui, id.node, a, b) {
                return Vec::new();
            }
            vec![action(Arc::from(CLIPBOARD), op.event(), id.node, Value::Null)]
        }
        Request::ScrollIntoView(id) => {
            ui.scroll_into_view(id.node, renderfi::ScrollIntoView::default());
            Vec::new()
        }
        // a native widget's part steps itself
        Request::Step(id, up) if id.part != 0 => part_action(ui, id, if up { "increment" } else { "decrement" }),
        // as the arrow keys do: the node takes the focus and the key
        Request::Step(id, up) => {
            focus_for_keys(ui, id.node);
            press(ui, if up { Key::Up } else { Key::Down })
        }
        Request::Expand(id, open) if id.part != 0 => part_action(ui, id, if open { "expand" } else { "collapse" }),
        Request::Expand(id, open) => {
            let word = |p: &str| match ui.get(id.node, p) {
                Ok(Value::Atom(a)) => ui.context().atom_name(a).map(|n| n.to_string()),
                Ok(Value::String(s)) => Some(s.to_string()),
                Ok(Value::Bool(b)) => Some(b.to_string()),
                _ => None,
            };
            if word("expanded").as_deref() == Some(if open { "true" } else { "false" }) {
                return Vec::new();
            }
            // a tree item: an `expand` or `collapse` action for its
            // `on-click` handler (the rf-widgets tree-view takes it); other
            // nodes (a combo box, an accordion header) open with a click
            let handler = ui.get(id.node, "on-click").ok().and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(Arc::<str>::from));
            match handler {
                Some(name) if word("role").as_deref() == Some("treeitem") => vec![action(name, if open { EXPAND } else { COLLAPSE }, id.node, Value::Null)],
                _ => ui.activate(id.node),
            }
        }
    }
}

/// An action of a native widget's part (`Ui::access_action`).
fn part_action(ui: &mut Ui, id: AccessId, name: &str) -> Vec<Action> {
    if ui.access_action(id.node, id.part, name) { ui.take_actions() } else { Vec::new() }
}

/// Gives `node` the keyboard focus for a key a request sends: the node
/// itself when it can take it, else the nearest one above that can.
fn focus_for_keys(ui: &mut Ui, node: NodeId) {
    if ui.focused() == Some(node) || ui.editing() == Some(node) {
        return;
    }
    ui.focus(Some(node));
    if ui.focused() != Some(node) && ui.editing() != Some(node) {
        // (activate gives the focus to the nearest node that takes it)
        let _ = ui.activate(node);
    }
}

/// A key press and release to the focused node.
fn press(ui: &mut Ui, key: Key) -> Vec<Action> {
    let mods = Modifiers::default();
    let mut out = ui.input(Input::Key { key: key.clone(), pressed: true, mods });
    out.extend(ui.input(Input::Key { key, pressed: false, mods }));
    out
}

/// Selects characters `a..b` of a field (it gets the focus). False when
/// the node is not a field that can be edited.
fn select_chars(ui: &mut Ui, node: NodeId, a: usize, b: usize) -> bool {
    let text = match ui.get(node, "text") {
        Ok(Value::String(s)) => s,
        _ => return false,
    };
    ui.select_text(node, text::byte_of(&text, a), text::byte_of(&text, b));
    ui.editing() == Some(node)
}

/// An action made for a screen reader's request.
fn action(name: Arc<str>, event: &'static str, node: NodeId, payload: Value) -> Action {
    Action { name, event, node, target: node, x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, button: renderfi::PointerButton::Primary, key: None, mods: Modifiers::default(), payload, ..Default::default() }
}
