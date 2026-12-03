//! rf-tool: what developer tools that live in an app share.
//!
//! The profiler (rf-profiler) and the inspector (rf-inspector) are both
//! made with renderfi and both live in the app they look at. They are
//! shown in the same three places ([`Mode`]): over the app's window, in a
//! panel of the app, or in a window of their own. This crate holds what
//! that takes, once:
//!
//! - [`Mode`] and [`Hotkey`];
//! - a tool's own UI with the app's fonts ([`own_ui`]) and theme
//!   ([`Theme`]): its nodes, styles and layout are not the app's, so the
//!   app's numbers in the profiler stay the app's;
//! - [`Router`]: over the app, which events are the tool's (the pointer
//!   over its area, the keys after a click into it);
//! - [`OverlayFrame`]: the tool's UI ready to draw, with the trace lane
//!   its drawing is recorded on;
//! - [`Tool`]: what a host needs from a tool to give it events, frames
//!   and a window. rf-app is the host (`rf_app::tools`): a tool there is
//!   an add-in of the app's UI, and rf-app has the OS windows.
//!
//! This crate has no OS code.

use renderfi::{Action, ClipboardRequest, Error, Input, Key, Modifiers, NodeId, Ui};
use rf_trace::Lane;
use std::sync::MutexGuard;
use std::time::Duration;

/// Where a tool is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Over the app, in the app's own frame.
    #[default]
    Overlay,
    /// A panel of the app (the app gives the tool a node to fill).
    Panel,
    /// Its own top-level window (rf-app makes it).
    Window,
}

impl Mode {
    /// From the value of an environment variable such as `RF_PROFILE`:
    /// `window` is [`Mode::Window`], `panel` is
    /// [`Mode::Panel`], anything else [`Mode::Overlay`].
    pub fn from_env_value(value: &str) -> Mode {
        match value {
            "window" => Mode::Window,
            "panel" => Mode::Panel,
            _ => Mode::Overlay,
        }
    }
}

/// A key with its modifiers.
#[derive(Clone, Debug, PartialEq)]
pub struct Hotkey {
    pub key: Key,
    pub mods: Modifiers,
}

impl Hotkey {
    /// Ctrl+Shift and a letter.
    pub fn ctrl_shift(letter: char) -> Hotkey {
        Hotkey { key: Key::Char(letter), mods: Modifiers { ctrl: true, shift: true, ..Modifiers::default() } }
    }

    /// True when `input` is the press of this key with these modifiers.
    /// Letters match in both cases: with Shift held the key may arrive as `P`.
    pub fn is_pressed(&self, input: &Input) -> bool {
        let same = |a: &Key, b: &Key| match (a, b) {
            (Key::Char(x), Key::Char(y)) => x.eq_ignore_ascii_case(y),
            _ => a == b,
        };
        matches!(input, Input::Key { key, pressed: true, mods } if *mods == self.mods && same(key, &self.key))
    }
}

/// A tool's own UI, ready to draw. Over the app: draw the app's display
/// list, then `ui`'s, into the same frame. In its own window: draw `ui`
/// into that window. Do the drawing of `ui` inside `lane.enter()`, so it
/// counts as the tool's work and not as the app's.
pub struct OverlayFrame<'a> {
    pub ui: &'a mut Ui,
    pub lane: MutexGuard<'a, Lane>,
}

/// A UI of its own for a tool: one thread, and the app's fonts (glyphs of
/// both UIs are drawn with the app's fonts).
pub fn own_ui(app: &Ui) -> Ui {
    let mut own = Ui::with_threads(1);
    // a tool's own UI is never inspected or edited itself
    own.set_mode(renderfi::Mode::Release);
    // nor does it print memory summaries (`RF_MEMORY_LOG` is about the app's)
    own.set_memory_log(None);
    share_fonts(&mut own, app);
    own
}

/// Give a tool's own UI the fonts the app has now.
pub fn share_fonts(own: &mut Ui, app: &Ui) {
    own.fonts_mut().clone_from(app.fonts());
    if let Some(set) = app.font_set() {
        own.set_font_set(set);
    }
}

/// Keeps a tool's own UI in the app's theme: the values of some CSS
/// variables at the app's root, as a small stylesheet of the tool's UI.
#[derive(Default)]
pub struct Theme {
    seen: Vec<Option<String>>,
}

impl Theme {
    /// Take the app's fonts and the values of `vars` (names like
    /// `--rf-panel`) at the app's root into `own`, as the stylesheet `sheet`.
    /// Cheap while nothing changed.
    pub fn follow(&mut self, own: &mut Ui, app: &Ui, vars: &[&str], sheet: &str) {
        if own.fonts().len() != app.fonts().len() {
            share_fonts(own, app);
        }
        let Some(root) = app.context().root() else { return };
        let now: Vec<Option<String>> = vars.iter().map(|v| app.css_var(root, v).map(str::to_string)).collect();
        if now != self.seen {
            let text: String = vars.iter().zip(&now).filter_map(|(name, value)| Some(format!("{name}: {}; ", value.as_ref()?))).collect();
            let _ = own.set_stylesheet(sheet, &format!(":root {{ {text}}}"));
            self.seen = now;
        }
    }
}

/// Who gets the pointer while a button is held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Owner {
    #[default]
    None,
    App,
    Tool,
}

/// Over the app: which input events belong to a tool. It keeps track of
/// who has the pointer (a drag that starts over the tool stays the
/// tool's) and of who has the keys (the side that was clicked last).
#[derive(Clone, Copy, Debug, Default)]
pub struct Router {
    owner: Owner,
    pointer_in: bool,
    /// Keys and typed text go to the tool.
    pub keys: bool,
}

impl Router {
    /// True while a drag that started over the tool goes on: the pointer
    /// is the tool's wherever it is.
    pub fn holds(&self) -> bool {
        self.owner == Owner::Tool
    }

    /// Forget everything (the tool was closed).
    pub fn reset(&mut self) {
        *self = Router::default();
    }

    /// Does `input` belong to the tool, whose own UI is `own`? `modal`:
    /// the tool takes all input. When the pointer moves from one side to
    /// the other, the side it left is told so (hover states end).
    pub fn wants(&mut self, modal: bool, own: &mut Ui, app: &mut Ui, input: &Input) -> bool {
        if modal {
            return true;
        }
        let root = own.context().root();
        let over = |own: &Ui, x: f32, y: f32| own.hit_test(x, y).is_some_and(|n| Some(n) != root);
        match *input {
            Input::PointerMove { x, y } => {
                let inside = match self.owner {
                    Owner::Tool => true,
                    Owner::App => false,
                    Owner::None => over(own, x, y),
                };
                if inside != self.pointer_in {
                    self.pointer_in = inside;
                    // the side the pointer left sees it leave
                    let left = if inside { &mut *app } else { &mut *own };
                    drop(left.input(Input::PointerLeave));
                }
                inside
            }
            Input::PointerDown { x, y, .. } => {
                let inside = over(own, x, y);
                self.owner = if inside { Owner::Tool } else { Owner::App };
                self.keys = inside;
                if !inside && own.editing().is_some() {
                    own.focus(None);
                }
                inside
            }
            Input::PointerUp { .. } => std::mem::replace(&mut self.owner, Owner::None) == Owner::Tool,
            Input::PointerCancel => {
                drop(own.input(Input::PointerCancel));
                std::mem::replace(&mut self.owner, Owner::None) == Owner::Tool
            }
            Input::Wheel { .. } | Input::Scroll { .. } | Input::ScrollPhase(_) => self.pointer_in,
            Input::PointerLeave => {
                self.pointer_in = false;
                drop(own.input(Input::PointerLeave));
                false
            }
            Input::Key { .. } | Input::Text(_) | Input::ImePreedit(_) => self.keys || own.editing().is_some(),
            _ => false,
        }
    }
}

/// Send the zones of the rest of the scope to a tool's trace lane (a
/// `Mutex<Lane>`), inside a zone called `$name`: the tool's own work is
/// then not counted as the app's. Does nothing new when the caller is on
/// that lane already (the lane is locked then).
#[macro_export]
macro_rules! tool_scope {
    ($lane:expr, $name:literal) => {
        let mut lane = $lane.try_lock().ok();
        let _scope = lane.as_mut().map(|l| l.enter());
        rf_trace::zone!($name);
    };
}

/// Where a tool is, and the moves that were asked for: the state behind
/// [`Tool::mode`], [`Tool::set_mode`], [`Tool::mount`] and
/// [`Tool::take_request`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Placement {
    /// The node of the app the tool is a panel of. `None`: over the app or
    /// in its own window.
    pub parent: Option<NodeId>,
    /// In its own window (and not a panel).
    pub window: bool,
    /// Where the toolbar's Attach button puts the tool back: over the app,
    /// or the panel it was detached from.
    attach_to: Mode,
    /// A move asked for in the tool (Detach, Attach), done at its next frame.
    request: Option<Mode>,
    /// The tool asks the app for a panel ([`Tool::take_request`]).
    wants_panel: bool,
    /// The move being done goes on into a panel: the next
    /// [`Placement::set_mode`] keeps the wish for one.
    then_panel: bool,
    pub open: bool,
    /// The app's window must be drawn again once (the overlay came or went).
    pub app_redraw: bool,
    /// Own window: the picture changed since it was last drawn.
    pub window_redraw: bool,
}

impl Placement {
    /// A closed tool that opens first in `mode`. A panel needs the app:
    /// the tool opens over the app and asks for a panel.
    pub fn new(mode: Mode) -> Placement {
        Placement { window: mode == Mode::Window, wants_panel: mode == Mode::Panel, ..Placement::default() }
    }

    /// Where the tool is (or opens next while closed).
    pub fn mode(&self) -> Mode {
        match (self.parent, self.window) {
            (Some(_), _) => Mode::Panel,
            (None, true) => Mode::Window,
            (None, false) => Mode::Overlay,
        }
    }

    /// Move over the app or into the own window. `Ok(true)` when the tool
    /// moved: when it is open it shows itself again in the new place (it
    /// must have dropped the nodes of a panel before this call). A panel
    /// is made with [`Placement::mount`]: `Mode::Panel` is an error.
    pub fn set_mode(&mut self, mode: Mode) -> Result<bool, Error> {
        if mode == Mode::Panel {
            return Err(Error::InvalidArgument("a panel is made with mount"));
        }
        // (a move by hand ends the wish for a panel; Attach into a panel keeps it)
        self.wants_panel = std::mem::take(&mut self.then_panel);
        let from = self.mode();
        if from == mode {
            return Ok(false);
        }
        if from == Mode::Panel {
            self.attach_to = Mode::Panel;
            self.parent = None;
        } else if mode == Mode::Window {
            self.attach_to = Mode::Overlay;
        }
        self.window = mode == Mode::Window;
        // the overlay came or went: the app's frame changes
        self.app_redraw |= self.open && from != Mode::Panel;
        Ok(true)
    }

    /// The tool becomes a panel inside `parent`.
    pub fn mount(&mut self, parent: NodeId) {
        self.app_redraw |= self.open && !self.window;
        (self.parent, self.window, self.wants_panel) = (Some(parent), false, false);
    }

    /// A move the user asked for in the tool that only the app can do:
    /// `Some(Mode::Panel)` when the tool wants to be a panel. Taken once.
    pub fn take_request(&mut self) -> Option<Mode> {
        std::mem::take(&mut self.wants_panel).then_some(Mode::Panel)
    }

    /// The toolbar's Dock button: ask the app for a panel
    /// ([`Placement::take_request`]). An app without panels never answers.
    pub fn ask_panel(&mut self) {
        self.wants_panel = true;
    }

    /// The toolbar's Detach / Attach button: into the own window, or back
    /// where the tool came from. Done at the next [`Placement::take_move`].
    pub fn detach(&mut self) {
        self.request = Some(if self.window { self.attach_to } else { Mode::Window });
    }

    /// The move asked for with [`Placement::detach`], for the tool's frame:
    /// the mode to go to now with [`Placement::set_mode`] (a panel is the
    /// app's to make, so the tool waits over the app meanwhile, and asks
    /// for the panel once it is there).
    pub fn take_move(&mut self) -> Option<Mode> {
        let mode = self.request.take()?;
        if mode == Mode::Panel {
            self.then_panel = true;
            return Some(Mode::Overlay);
        }
        Some(mode)
    }
}

/// What a host needs from a tool to show it in all three places. The host
/// (rf-app: `rf_app::tools::ToolAddIn`) gives it the app's events, a turn
/// per loop, and a window when the tool wants one. `app` is always the
/// app's UI.
pub trait Tool {
    /// The title of the tool's own window, and its first size.
    fn window(&self) -> (&'static str, u32, u32);

    fn is_open(&self) -> bool;

    /// Where the tool is (or opens next while closed).
    fn mode(&self) -> Mode;

    /// Show the tool where it is.
    fn open(&mut self, app: &mut Ui) -> Result<(), Error>;

    /// Show the tool as a panel inside `parent`, a node of the app (a dock
    /// panel). Then give it the app's actions with [`Tool::handle`].
    fn mount(&mut self, app: &mut Ui, parent: NodeId) -> Result<(), Error>;

    /// Back from a panel (the panel was closed): the tool is closed, and
    /// opens over the app next time.
    fn unmount(&mut self, app: &mut Ui);

    /// True when the tool is a panel of the app.
    fn is_docked(&self) -> bool;

    /// `Some(Mode::Panel)` when the tool wants the app to make it a panel
    /// ([`Tool::mount`]). Taken once.
    fn take_request(&mut self) -> Option<Mode>;

    /// Run one of the tool's own actions (only needed while it is a
    /// panel: elsewhere it gets its actions itself). False for other actions.
    fn handle(&mut self, app: &mut Ui, action: &Action) -> bool;

    /// Move the tool over the app or into its own window.
    fn set_mode(&mut self, app: &mut Ui, mode: Mode) -> Result<(), Error>;

    /// Hide the tool.
    fn close(&mut self, app: &mut Ui);

    /// The tool's own UI is editing a text field (a paste goes there).
    fn editing(&self) -> bool;

    /// Over the app: keys and typed text go to the tool.
    fn takes_keys(&self) -> bool;

    /// Pasted text for the tool's text field.
    fn insert_text(&mut self, app: &mut Ui, text: &str);

    /// What the tool's own UI asked of the clipboard (copy, cut, paste in
    /// its text fields; `Ui::take_clipboard_requests`). The host serves
    /// them; pasted text comes back through [`Tool::insert_text`].
    fn take_clipboard_requests(&mut self) -> Vec<ClipboardRequest> {
        Vec::new()
    }

    /// An input event of the app's window, before the app uses it. True
    /// when the tool used it (its shortcut, input over its area).
    fn event(&mut self, app: &mut Ui, input: &Input) -> bool;

    /// An input event of the tool's own window. `mods` are the modifiers held.
    fn window_event(&mut self, app: &mut Ui, input: &Input, mods: Modifiers) -> bool;

    /// Once per turn of the app's loop: bring the tool up to date. True
    /// when the app's window must be drawn again.
    fn frame(&mut self, app: &mut Ui) -> bool;

    /// The tool's picture for its own window of this size, when it must be
    /// drawn (it changed, or `force`).
    fn window_frame(&mut self, width: f32, height: f32, force: bool) -> Option<OverlayFrame<'_>>;

    /// The tool's picture over the app. `None` when closed or not there.
    fn overlay(&mut self) -> Option<OverlayFrame<'_>>;

    /// How long the app's loop may sleep before the tool wants a turn.
    fn timeout(&self, app: &Ui) -> Option<Duration>;

    /// The tool's shortcuts in the app's window. The host takes these
    /// keys before the app looks at them.
    fn hotkeys(&self) -> Vec<Hotkey> {
        Vec::new()
    }

    /// The tool has all pointer input of the app's window over the app
    /// (the inspector picks an element, a drag started over the tool).
    fn holds_pointer(&self) -> bool {
        false
    }

    /// The tool has the wheel of the app's window too while it holds the
    /// pointer. Default: yes. (A pick leaves the wheel to the app.)
    fn holds_wheel(&self) -> bool {
        self.holds_pointer()
    }
}
