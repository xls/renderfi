//! rf-access: renderfi's accessibility tree for screen readers.
//!
//! A [`Bridge`] gives the tree of a [`Ui`] to the OS accessibility API and
//! brings back what the screen reader asks for (press this button, focus
//! that field) as [`Request`]s, which [`apply`] turns into ordinary
//! renderfi [`Action`]s.
//!
//! - Linux: AT-SPI2 over D-Bus (Orca), with `rf-dbus`. The bridge only
//!   starts when the accessibility bus says assistive technology is on
//!   (`org.a11y.Status` `IsEnabled` or `ScreenReaderEnabled`), or when the
//!   app asks with [`Options::force`] or `RF_ACCESSIBILITY=1`. It starts
//!   later when a screen reader is turned on while the app runs.
//! - Other OSes: not yet; the bridge stays off. UIA (Windows) and
//!   NSAccessibility (macOS; `backend/macos.rs` holds the plan) will be
//!   backends of the same shape: see `backend/mod.rs`.
//!
//! # Cost
//!
//! While no screen reader runs, [`Bridge::update`] is one atomic load. All
//! D-Bus work runs on the bridge's own threads; the UI thread never waits
//! for it. While a screen reader runs, the UI thread builds a [`Snapshot`]
//! after each drawn frame (one walk of the tree) and moves it to the bridge
//! thread, which compares it with the last one and announces only the
//! changes.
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

// Only the Linux backend uses the link to the UI thread so far.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod backend;
pub mod text;
pub mod tree;

use renderfi::{Action, Input, Key, Modifiers, Ui};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

pub use tree::{AccessId, Caret, Change, Item, Range, Snapshot, diff};

/// How to start a bridge.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The application's name, as screen readers say it.
    pub app_name: String,
    /// Start even when no screen reader is running.
    pub force: bool,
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

/// What a screen reader asked the app to do.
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
}

/// What the UI thread sends to a backend.
// Only an OS with a backend reads the fields.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug)]
pub(crate) enum Update {
    Snapshot(Snapshot),
    Window { title: String, focused: bool },
    Quit,
}

/// The link between the UI thread and a backend's threads.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone)]
pub(crate) struct Link {
    /// A screen reader listens: the UI sends snapshots.
    active: Arc<AtomicBool>,
    /// The backend wants a snapshot even if no frame is drawn.
    fresh: Arc<AtomicBool>,
    requests: mpsc::Sender<Request>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Link {
    /// Sends a request to the UI thread and wakes it.
    pub(crate) fn request(&self, r: Request) {
        if self.requests.send(r).is_ok() {
            (self.wake)();
        }
    }

    /// Turns snapshots on (the UI then sends one soon) or off.
    pub(crate) fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Release);
        if on {
            self.fresh.store(true, Ordering::Release);
            (self.wake)();
        }
    }
}

/// The accessibility bridge of one window. Create it on the UI thread.
pub struct Bridge {
    link: Link,
    post: Option<Box<dyn Fn(Update) + Send>>,
    requests: mpsc::Receiver<Request>,
    window: (String, bool),
}

impl Bridge {
    /// Starts the bridge for this OS. `wake` is called from the bridge's
    /// threads when there is something for the UI thread (a request, or a
    /// screen reader started); it should wake the event loop (with
    /// rf-platform: `Waker::wake`).
    pub fn start(options: Options, wake: impl Fn() + Send + Sync + 'static) -> Bridge {
        let (tx, rx) = mpsc::channel();
        let link = Link { active: Arc::default(), fresh: Arc::default(), requests: tx, wake: Arc::new(wake) };
        let off = match std::env::var("RF_ACCESSIBILITY").as_deref() {
            Ok("0") => true,
            Ok("1") => false,
            _ => std::env::var("NO_AT_BRIDGE").as_deref() == Ok("1"),
        };
        let force = options.force || std::env::var("RF_ACCESSIBILITY").as_deref() == Ok("1");
        let window = (options.app_name.clone(), true);
        let post = if off { None } else { backend::start(Options { force, ..options }, link.clone()) };
        Bridge { link, post, requests: rx, window }
    }

    /// A bridge that does nothing.
    pub fn off() -> Bridge {
        let (tx, rx) = mpsc::channel();
        Bridge { link: Link { active: Arc::default(), fresh: Arc::default(), requests: tx, wake: Arc::new(|| {}) }, post: None, requests: rx, window: Default::default() }
    }

    /// True while a screen reader listens.
    pub fn is_active(&self) -> bool {
        self.link.active.load(Ordering::Acquire)
    }

    /// Call after each turn of the event loop; `drew` tells whether a frame
    /// was drawn. Sends the tree when a screen reader listens and the tree
    /// may have changed. Costs nothing otherwise.
    pub fn update(&mut self, ui: &Ui, drew: bool) {
        if !self.is_active() {
            return;
        }
        let fresh = self.link.fresh.swap(false, Ordering::AcqRel);
        if !(drew || fresh) {
            return;
        }
        if let (Some(post), Some(s)) = (&self.post, Snapshot::capture(ui)) {
            post(Update::Snapshot(s));
        }
    }

    /// Tell the bridge the window's title and whether it has the focus
    /// (screen readers follow the active window).
    pub fn set_window(&mut self, title: &str, focused: bool) {
        if self.window.0 == title && self.window.1 == focused {
            return;
        }
        self.window = (title.to_string(), focused);
        if let Some(post) = &self.post {
            post(Update::Window { title: title.to_string(), focused });
        }
    }

    /// The requests that came since the last call.
    pub fn requests(&mut self) -> Vec<Request> {
        self.requests.try_iter().collect()
    }

    /// Applies the requests that came since the last call and returns the
    /// actions they caused (see [`apply`]).
    pub fn actions(&mut self, ui: &mut Ui) -> Vec<Action> {
        self.requests().into_iter().flat_map(|r| apply(ui, r)).collect()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        if let Some(post) = &self.post {
            post(Update::Quit);
        }
    }
}

/// Carries out a request on `ui`, as the user would by hand. Returns the
/// actions it caused (a click's `on-click`, a field's `on-change`), for the
/// app to handle like those from [`Ui::input`] (with rf-widgets: give them
/// to `Widgets::handle` first).
pub fn apply(ui: &mut Ui, request: Request) -> Vec<Action> {
    match request {
        // a native widget's part acts through the widget, which may make actions
        Request::Part(id, action) => {
            if ui.access_action(id.node, id.part, action) {
                ui.take_actions()
            } else {
                Vec::new()
            }
        }
        Request::Click(id) => ui.activate(id.node),
        Request::Focus(id) => {
            ui.focus(Some(id.node));
            Vec::new()
        }
        Request::SetText(id, text) => {
            let n = id.node;
            ui.focus(Some(n));
            if ui.editing() != Some(n) {
                return Vec::new();
            }
            let ctrl = Modifiers { ctrl: true, ..Default::default() };
            let mut out = ui.input(Input::Key { key: Key::Char('a'), pressed: true, mods: ctrl });
            out.extend(ui.insert_text(&text));
            out
        }
    }
}
