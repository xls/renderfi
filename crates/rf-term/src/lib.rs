//! rf-term: terminal emulation with no outside dependencies.
//!
//! - [`parser`]: the DEC/ANSI state machine (Paul Williams), UTF-8 text.
//! - [`screen`]: the cell grid with attributes, cursor, scroll region,
//!   alternate screen, scrollback, wide characters, grapheme clusters
//!   (a cell holds a whole cluster: a letter with its marks, an emoji
//!   sequence; an emoji takes two cells), tabs and modes.
//! - [`keys`]: keys (legacy xterm or the kitty keyboard protocol), paste
//!   and mouse events to bytes for the program.
//! - [`selection`]: text selection that follows lines into the scrollback.
//! - [`pty`]: run the shell on a pseudo terminal (Linux).
//! - [`terminfo`]: the `rf-term` terminfo entry and the shell's `TERM`.
//! - [`graphics`]: images: the kitty graphics protocol, iTerm2 inline
//!   images and sixel. The screen keeps placements; the app decodes and
//!   draws the images.
//!
//! The crate knows nothing about drawing: an app shows [`Screen`] however
//! it likes (apps/vterm does it with renderfi).
//!
//! ```
//! let mut t = rf_term::Terminal::new(80, 24, 1000);
//! t.feed(b"\x1b[1;31mred\x1b[0m");
//! assert_eq!(t.screen.line(0).text(0, 80, true), "red");
//! ```
//!
//! Not handled yet: kitty animation.

pub mod cell;
pub mod graphics;
pub mod keys;
pub mod parser;
pub mod pty;
pub mod screen;
pub mod selection;
pub mod terminfo;
mod width;
mod width_table;

pub use cell::{Attr, Cell, Color, Extra, Row, UnderlineStyle, flags};
pub use screen::{ClipboardPolicy, ClipboardRequest, CursorShape, MAX_URI, Modes, MouseMode, PLACEHOLDER, Screen};
pub use width::char_width;

/// A parser and a screen: feed it the program's output.
pub struct Terminal {
    pub parser: parser::Parser,
    pub screen: Screen,
}

impl Terminal {
    pub fn new(cols: usize, rows: usize, scrollback: usize) -> Terminal {
        Terminal { parser: parser::Parser::new(), screen: Screen::new(cols, rows, scrollback) }
    }

    /// Parse output of the program and apply it to the screen.
    pub fn feed(&mut self, bytes: &[u8]) {
        rf_trace::zone!("term.parse");
        rf_trace::counter!("term bytes", bytes.len());
        self.parser.advance(&mut self.screen, bytes);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_images;

#[cfg(test)]
mod tests_features;
