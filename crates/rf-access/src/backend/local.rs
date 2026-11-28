//! What the backends that answer in the process keep (UIA, NSAccessibility,
//! the web page): each window's last snapshot, title, focus, place and OS
//! window. These backends get their questions on the UI thread, so there
//! is no worker: `post` (on the UI thread) and the answers (on the UI
//! thread too) share one [`Local`] behind a mutex that nobody waits for.
//!
//! [`Local::update`] keeps an [`Update`] and says what it changed, so a
//! backend only turns that into its own events.

use crate::{Change, Native, Snapshot, Update, WindowKey, diff};

/// One window of the bridge.
#[derive(Debug)]
pub(crate) struct LocalWindow {
    pub key: WindowKey,
    pub title: String,
    pub focused: bool,
    pub native: Native,
    /// The top left corner on the screen in device pixels, when the app
    /// knows it (X11); the backends of other OSes ask the OS.
    pub origin: Option<(i32, i32)>,
    pub scale: f32,
    /// The last snapshot; None until the first one comes.
    pub snap: Option<Snapshot>,
}

/// What an [`Update`] changed (see [`Local::update`]).
#[derive(Debug)]
pub(crate) enum Applied {
    Nothing,
    /// The first snapshot of a window: there was nothing to compare.
    First(WindowKey),
    /// A new snapshot: the old one and what changed.
    Changes { key: WindowKey, old: Snapshot, changes: Vec<Change> },
    /// The title or the focus changed.
    Window { key: WindowKey, title: bool, focus: bool },
    /// The OS window is new (or another one).
    Native { key: WindowKey, old: Native },
    Closed(LocalWindow),
    Quit,
}

/// All windows of the bridge (see the module docs).
#[derive(Debug, Default)]
pub(crate) struct Local {
    pub app_name: String,
    pub windows: Vec<LocalWindow>,
}

impl Local {
    pub fn new(app_name: &str) -> Local {
        Local { app_name: app_name.to_string(), windows: Vec::new() }
    }

    pub fn get(&self, key: WindowKey) -> Option<&LocalWindow> {
        self.windows.iter().find(|w| w.key == key)
    }

    /// The window with this OS window.
    pub fn by_native(&self, native: Native) -> Option<&LocalWindow> {
        self.windows.iter().find(|w| w.native == native && native != Native::None)
    }

    /// The window of `key`, made when it is new.
    pub fn window(&mut self, key: WindowKey) -> &mut LocalWindow {
        let at = match self.windows.iter().position(|w| w.key == key) {
            Some(i) => i,
            None => {
                self.windows.push(LocalWindow { key, title: self.app_name.clone(), focused: key == crate::MAIN, native: Native::None, origin: None, scale: 1.0, snap: None });
                self.windows.len() - 1
            }
        };
        &mut self.windows[at]
    }

    /// Keeps `u` and says what it changed.
    pub fn update(&mut self, u: Update) -> Applied {
        match u {
            Update::Snapshot(key, s) => {
                let w = self.window(key);
                match w.snap.replace(s) {
                    None => Applied::First(key),
                    Some(old) => {
                        let changes = diff(&old, w.snap.as_ref().unwrap());
                        if changes.is_empty() { Applied::Nothing } else { Applied::Changes { key, old, changes } }
                    }
                }
            }
            Update::Native(key, n) => {
                let w = self.window(key);
                let old = std::mem::replace(&mut w.native, n);
                Applied::Native { key, old }
            }
            Update::Window { key, title, focused } => {
                let w = self.window(key);
                let (t, f) = (w.title != title, w.focused != focused);
                (w.title, w.focused) = (title, focused);
                if t || f { Applied::Window { key, title: t, focus: f } } else { Applied::Nothing }
            }
            Update::Geometry { key, origin, scale } => {
                let w = self.window(key);
                (w.origin, w.scale) = (origin, scale);
                Applied::Nothing
            }
            Update::Close(key) => match self.windows.iter().position(|w| w.key == key) {
                Some(i) => Applied::Closed(self.windows.remove(i)),
                None => Applied::Nothing,
            },
            Update::Quit => Applied::Quit,
        }
    }
}
