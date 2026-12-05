//! rf-terminal: a terminal widget for renderfi, built on rf-term.
//!
//! ```html
//! <terminal command="bash" args="-l" style="flex-grow: 1"/>   <!-- a local program on a pty -->
//! <terminal id="remote" style="height: 300px"/>               <!-- the app carries the bytes -->
//! ```
//!
//! Call [`install`] once per `Ui`, before markup that uses the type. A
//! terminal works in one of two modes:
//!
//! - **Process.** With `command` (and `args`, `cwd`, `env`) the terminal
//!   starts the program on a pseudo terminal (Linux and macOS: a pty;
//!   Windows: ConPTY) and carries its bytes itself. `command="$SHELL"` is
//!   the user's shell. The web has no pty: there the terminal shows an
//!   error and sends [`actions::ERROR`].
//! - **App.** Without `command` the app owns the transport: an SSH client,
//!   a serial port, telnet, a container's exec stream, a debugger. The app
//!   gives the terminal what it received with [`write()`]; what the terminal
//!   sends comes out as actions ([`actions::INPUT`] with the bytes, as
//!   text). The SSH pattern is in `docs/guide/terminal.md`.
//!
//! In both modes the terminal sends actions with the event "emit" and a
//! name from [`actions`]: the size ([`actions::RESIZE`]), the title, the
//! bell, link and clipboard requests, and the end of the program.
//!
//! The view is renderfi nodes, one row of nodes per line of the screen
//! ([`view`]): output changes only the rows that differ, rows that do not
//! change keep their piece of the display list, and an idle terminal costs
//! nothing. Output is applied once per frame, at most about 12 ms of it,
//! so a flood of output (`cat` of a big file) still shows frames and takes
//! input. CSS gives the look: `font-family`, `font-size`, `padding`, and
//! the colors through the `--rf-term-*` variables ([`view::Palette`], the
//! stylesheet [`STYLE`]).

pub mod boxdraw;
pub mod dropped;
pub mod fonts;
pub mod images;
mod input;
pub mod links;
mod local;
mod search;
mod session;
pub mod view;
mod widget;

pub use links::Hover;
pub use search::Find;
pub use session::{KeyResult, Request, SCROLLBACK, Session, Settings, screen_text};
pub use view::{Metrics, Palette, SyncStats, TermView};
pub use widget::{Info, Mode};

use renderfi::{NodeId, Ui};

/// The element's name.
pub const TYPE: &str = "terminal";

/// The default look, as CSS. [`install`] adds it as the stylesheet
/// [`STYLE_SHEET`]; your own sheets come after it and can change it.
pub const STYLE: &str = view::THEME_CSS;

/// The name of the stylesheet with the default look.
pub const STYLE_SHEET: &str = "rf-terminal";

/// The names of the actions a terminal sends (event "emit").
pub mod actions {
    /// Bytes for the program (app mode only): typed keys, pastes, mouse
    /// reports and the answers the terminal gives to the program (cursor
    /// position, device attributes). The payload is the bytes as text.
    /// Send them over your transport, in order.
    pub const INPUT: &str = "term.input";
    /// The size changed: payload `"cols rows widthPx heightPx"` (pixels of
    /// the device). Also once when the terminal starts. In app mode tell
    /// the other side (SSH: window-change); a process gets it by itself.
    pub const RESIZE: &str = "term.resize";
    /// The program set the title (OSC 0 or 2): payload the title.
    pub const TITLE: &str = "term.title";
    /// The program rang the bell (BEL).
    pub const BELL: &str = "term.bell";
    /// Ctrl+click on a link (OSC 8, or a URL in the text): payload the URL.
    /// Only http, https, file and mailto links are sent. Open it if you
    /// want (`links::open`).
    pub const LINK: &str = "term.link";
    /// The program wants text on the clipboard (OSC 52, when
    /// `clipboard-write` is on): payload the text. Put it there if you
    /// agree.
    pub const CLIPBOARD_WRITE: &str = "term.clipboard-write";
    /// The same for the primary selection (OSC 52 with target `p` or `s`).
    pub const PRIMARY_WRITE: &str = "term.primary-write";
    /// The program asks for the clipboard (OSC 52, when `clipboard-read`
    /// is on). Answer with [`crate::clipboard_reply`]: the text, or `None`
    /// to refuse. Until then the program waits.
    pub const CLIPBOARD_READ: &str = "term.clipboard-read";
    /// The program ended (process mode): payload the exit status.
    pub const EXIT: &str = "term.exit";
    /// The program could not start (process mode): payload why. On the web
    /// a terminal with `command` always sends it.
    pub const ERROR: &str = "term.error";
}

/// Put the `terminal` type into a UI: the type, its default look and the
/// hook that runs the terminals. Call it before you load markup that uses
/// the type. A second call does nothing.
pub fn install(ui: &mut Ui) -> Result<(), renderfi::Error> {
    widget::install(ui)
}

/// Give a terminal bytes it received: the program's output (in app mode,
/// what your transport read). They are parsed at the next update, at most
/// about 12 ms of them per frame. False when `node` is not a terminal.
pub fn write(ui: &mut Ui, node: NodeId, bytes: &[u8]) -> bool {
    widget::write(ui, node, bytes)
}

/// Send bytes to the program as if the user typed them: to the pty in
/// process mode, as an [`actions::INPUT`] action in app mode. False when
/// `node` is not a terminal.
pub fn send_input(ui: &mut Ui, node: NodeId, bytes: &[u8]) -> bool {
    widget::send_input(ui, node, bytes)
}

/// The answer to an [`actions::CLIPBOARD_READ`]: the clipboard's text, or
/// `None` to refuse (the program gets an empty answer). False when `node`
/// is not a terminal.
pub fn clipboard_reply(ui: &mut Ui, node: NodeId, text: Option<&str>) -> bool {
    widget::clipboard_reply(ui, node, text)
}

/// The state of a terminal: its size, its mode, its program. `None` when
/// `node` is not a terminal.
pub fn info(ui: &mut Ui, node: NodeId) -> Option<Info> {
    widget::info(ui, node)
}

/// The rows in view as text, one line per row (trailing spaces cut).
/// `None` when `node` is not a terminal or has no screen yet (before its
/// first update).
pub fn text(ui: &mut Ui, node: NodeId) -> Option<String> {
    widget::text(ui, node)
}

/// Find text in the history and the screen, select it and scroll to it
/// ([`Session::find`]). `Some(false)`: not found. `None` when `node` is
/// not a terminal or has no screen yet.
pub fn find(ui: &mut Ui, node: NodeId, needle: &str, how: Find) -> Option<bool> {
    widget::find(ui, node, needle, how)
}

/// Run `f` with the session of a terminal node (its rf-term screen, its
/// view, its selection), for what the functions above do not cover. Call
/// [`Ui::update`] after a change: the view follows then. `None` when
/// `node` is not a terminal or has no screen yet.
pub fn with_session<R>(ui: &mut Ui, node: NodeId, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    widget::with_session(ui, node, f)
}

/// Screen readers: the rows in view become the node's text (`value-text`)
/// and the cursor its caret, while `on` (a screen reader listens, as
/// rf-app's `Bridge::is_active` says). Nothing is done while it is off or
/// while the screen did not change. False when `node` is not a terminal.
pub fn update_access(ui: &mut Ui, node: NodeId, on: bool) -> bool {
    widget::update_access(ui, node, on)
}

/// A key with all that the kitty keyboard protocol can report (modifier
/// keys, repeats, releases), for apps that get keys from the platform
/// themselves (`apps/vterm`). renderfi's own key events have no modifier
/// keys and no repeats; through `Ui::input` a terminal gets those it can.
/// The edit keys of the terminal (Ctrl+Shift+C and V) work here too.
/// Returns true when the terminal used the key.
pub fn key(ui: &mut Ui, node: NodeId, key: rf_term::keys::Key, mods: rf_term::keys::Mods, action: rf_term::keys::KeyAction) -> bool {
    widget::key(ui, node, key, mods, action)
}
