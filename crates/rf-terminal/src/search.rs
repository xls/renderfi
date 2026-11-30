//! Search in the history and the screen.
//!
//! [`Session::find`] looks for a text line by line, from the selection on
//! (or from the bottom), selects the next match and scrolls the view to it.
//! A match does not go across lines.

use crate::session::Session;
use rf_term::Screen;
use rf_term::cell::flags;
use rf_term::selection::{Point, Selection};

/// How [`Session::find`] looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Find {
    /// Towards older lines (up). The default is down.
    pub backward: bool,
    /// Upper and lower case differ.
    pub case_sensitive: bool,
}

/// The first and the last line number that exist (see `Screen::line_number`).
fn line_range(s: &Screen) -> (u64, u64) {
    let shown = if s.is_alt_screen() { 0 } else { s.scrollback_len() - s.view_offset() };
    let top = s.line_number(0) - shown as u64;
    let count = if s.is_alt_screen() { s.rows() } else { s.scrollback_len() + s.rows() };
    (top, top + count as u64 - 1)
}

/// The text of a line, and the column where each byte of it starts.
fn line_text(s: &Screen, n: u64, case_sensitive: bool) -> (String, Vec<usize>) {
    let (mut text, mut cols) = (String::new(), Vec::new());
    if let Some(row) = s.line_by_number(n) {
        for (x, cell) in row.cells.iter().enumerate() {
            if cell.attr.has(flags::SPACER) {
                continue;
            }
            row.push_text(cell, &mut text);
            cols.resize(text.len(), x);
        }
    }
    if !case_sensitive {
        text.make_ascii_lowercase();
    }
    (text, cols)
}

impl Session {
    /// Find `needle` and select it. The search starts after the selection
    /// (before it, `backward`), else at the bottom of the screen, and goes
    /// round once. The view scrolls to show the match. False: not found
    /// (the selection stays).
    pub fn find(&mut self, needle: &str, how: Find) -> bool {
        if needle.is_empty() {
            return false;
        }
        let needle = if how.case_sensitive { needle.to_string() } else { needle.to_ascii_lowercase() };
        let screen = &self.term.screen;
        let (top, bottom) = line_range(screen);
        let lines = bottom - top + 1;
        // where to start: (line, byte column) just past the selection
        let sel = self.selection.filter(|s| !s.is_empty()).map(|s| (s.anchor.min(s.head), s.anchor.max(s.head)));
        let (start_line, start_col) = match (sel, how.backward) {
            (Some((a, _)), true) => (a.line, a.col),
            (Some((a, _)), false) => (a.line, a.col + 1),
            (None, true) => (bottom, usize::MAX),
            (None, false) => (top, 0),
        };
        let start_line = start_line.clamp(top, bottom);
        let mut found = None;
        for step in 0..=lines {
            let n = if how.backward { top + (start_line - top + lines - step % lines) % lines } else { top + (start_line - top + step) % lines };
            let (text, cols) = line_text(screen, n, how.case_sensitive);
            let col_of = |byte: usize| cols.get(byte).copied().unwrap_or(cols.last().map_or(0, |c| c + 1));
            let first = step == 0;
            let hit = if how.backward {
                text.match_indices(needle.as_str()).filter(|(b, _)| !first || col_of(*b) < start_col).last()
            } else {
                text.match_indices(needle.as_str()).find(|(b, _)| !first || col_of(*b) >= start_col)
            };
            if let Some((b, m)) = hit {
                let end = b + m.len();
                let end_col = if end < cols.len() { col_of(end) } else { cols.last().map_or(0, |c| c + 1).max(col_of(end - 1) + 1) };
                found = Some((n, col_of(b), end_col));
                break;
            }
        }
        let Some((line, from, to)) = found else { return false };
        let chars = &self.settings().word_chars.clone();
        let mut s = Selection::new(Point { line, col: from });
        s.extend(&self.term.screen, Point { line, col: to }, chars);
        self.selection = Some(s);
        self.show_line(line);
        true
    }

    /// Scroll the view so that line `n` is in it.
    fn show_line(&mut self, n: u64) {
        let s = &mut self.term.screen;
        if s.is_alt_screen() || s.view_row_of(n).is_some() {
            return;
        }
        let (top, _) = line_range(s);
        let index = (n - top) as usize;
        let rows = s.rows();
        // the line goes in the middle of the view
        let first_view = index.saturating_sub(rows / 2).min(s.scrollback_len());
        let offset = s.scrollback_len() - first_view;
        s.scroll_view(offset as isize - s.view_offset() as isize);
    }
}
