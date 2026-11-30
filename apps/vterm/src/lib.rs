//! vterm: a terminal emulator on renderfi.
//!
//! The terminal itself is the `terminal` widget of rf-terminal: the view,
//! the input, selection, links and images are there. vterm is the app
//! around it (`main.rs`): the window, the clipboard, the user's config.
//! This library adds what only vterm has: canned output for the headless
//! example and the tests ([`demo`]) and the colors of the user's own
//! terminal ([`termtheme`]).
//!
//! The tests drive a [`Vterm`] (rf-terminal's [`Session`]) directly, the
//! same code the widget runs.

pub mod demo;
pub mod termtheme;

pub use rf_terminal::{Hover, KeyResult, Metrics, Palette, Request, SCROLLBACK, Session, Settings, SyncStats, TermView, boxdraw, dropped, fonts, images, links, screen_text, view};

/// The terminal of a vterm window: rf-terminal's session.
pub type Vterm = Session;

/// The settings changed by environment variables: `VTERM_WORD_CHARS`,
/// `VTERM_OPEN_LINKS=0`, `VTERM_CLIPBOARD_READ=1`, `VTERM_CLIPBOARD_WRITE=0`.
pub fn settings_from_env() -> Settings {
    let mut s = Settings::default();
    if let Ok(v) = std::env::var("VTERM_WORD_CHARS") {
        s.word_chars = v;
    }
    if let Some(on) = rf_util::env::flag("VTERM_OPEN_LINKS") {
        s.open_links = on;
    }
    if let Some(on) = rf_util::env::flag("VTERM_CLIPBOARD_READ") {
        s.clipboard.read = on;
    }
    if let Some(on) = rf_util::env::flag("VTERM_CLIPBOARD_WRITE") {
        s.clipboard.write = on;
    }
    s
}
