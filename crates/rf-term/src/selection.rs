//! Text selection by line number and column, so it stays on its text while
//! the text scrolls into the scrollback.
//!
//! Four kinds, as in other terminals: cells (a drag), words (a double
//! click), lines (a triple click; a wrapped line counts as one) and a
//! rectangle (Alt+drag). Words and lines grow by whole words or lines
//! while the mouse moves.

use crate::cell::{Row, flags};
use crate::screen::Screen;

/// A point between cells: line number (see [`Screen::line_number`]) and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub line: u64,
    pub col: usize,
}

/// How a selection grows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Cells,
    Words,
    Lines,
    /// A rectangle of cells.
    Block,
}

/// Characters that count as part of a word besides letters and digits,
/// as in kitty, plus `:` so URLs and `file:line` select whole.
pub const WORD_CHARS: &str = "-_./~:@%+?=&#";

/// A selection from `anchor` (where the drag started) to `head`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Point,
    pub head: Point,
    pub mode: Mode,
    /// The first word or line (start, end): it stays selected while the
    /// selection grows from it.
    span: (Point, Point),
}

impl Selection {
    /// An empty selection of cells at `at`.
    pub fn new(at: Point) -> Selection {
        Selection { anchor: at, head: at, mode: Mode::Cells, span: (at, at) }
    }

    /// A selection of `mode` started at cell `at` (for words and lines,
    /// the word or line there is selected at once).
    pub fn start(screen: &Screen, at: Point, mode: Mode, word_chars: &str) -> Selection {
        let span = match mode {
            Mode::Words => word_at(screen, at, word_chars),
            Mode::Lines => line_at(screen, at),
            Mode::Cells | Mode::Block => (at, at),
        };
        Selection { anchor: span.0, head: span.1, mode, span }
    }

    /// Move the free end to `to`, by whole words or lines in those modes.
    pub fn extend(&mut self, screen: &Screen, to: Point, word_chars: &str) {
        let around = match self.mode {
            Mode::Words => word_at(screen, to, word_chars),
            Mode::Lines => line_at(screen, to),
            Mode::Cells | Mode::Block => {
                self.head = to;
                return;
            }
        };
        if around.0 < self.span.0 {
            (self.anchor, self.head) = (self.span.1, around.0);
        } else {
            (self.anchor, self.head) = (self.span.0, around.1.max(self.span.1));
        }
    }

    /// Start and end in reading order; the end column is exclusive.
    pub fn ordered(&self) -> (Point, Point) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    pub fn is_empty(&self) -> bool {
        if self.mode == Mode::Block {
            return self.anchor.col == self.head.col;
        }
        self.anchor == self.head
    }

    /// The selected columns `start..end` of line `line`, if any.
    pub fn cols_on(&self, line: u64, cols: usize) -> Option<(usize, usize)> {
        if self.is_empty() {
            return None;
        }
        let (a, b) = self.ordered();
        if line < a.line || line > b.line {
            return None;
        }
        let (start, end) = if self.mode == Mode::Block {
            (self.anchor.col.min(self.head.col), self.anchor.col.max(self.head.col))
        } else {
            (if line == a.line { a.col } else { 0 }, if line == b.line { b.col } else { cols })
        };
        (start < end.min(cols)).then_some((start, end.min(cols)))
    }

    /// The selected text. Lines that were wrapped by the terminal are
    /// joined; other lines end with `\n`. Trailing spaces are cut.
    pub fn text(&self, screen: &Screen) -> String {
        let mut out = String::new();
        let (a, b) = self.ordered();
        for line in a.line..=b.line {
            let Some(row) = screen.line_by_number(line) else { continue };
            let Some((from, to)) = self.cols_on(line, row.cells.len()) else {
                if self.mode == Mode::Block && line != b.line {
                    out.push('\n');
                }
                continue;
            };
            let joined = self.mode != Mode::Block && line != b.line && row.wrapped && to == row.cells.len();
            out.push_str(&row.text(from, to, !joined));
            if line != b.line && !joined {
                out.push('\n');
            }
        }
        out
    }
}

/// True when `c` belongs to a word.
pub fn is_word_char(c: char, word_chars: &str) -> bool {
    c.is_alphanumeric() || word_chars.contains(c)
}

/// The character of a cell for word searches: the wide character for its
/// spacer half, `None` past the line's end.
fn char_at(row: &Row, col: usize) -> Option<char> {
    let c = row.cells.get(col)?;
    if c.attr.has(flags::SPACER) && col > 0 {
        return Some(row.cells[col - 1].ch);
    }
    Some(c.ch)
}

/// The word around `at` (following wrapped lines): (start, end). A cell
/// that is not a word character selects just itself.
pub fn word_at(screen: &Screen, at: Point, word_chars: &str) -> (Point, Point) {
    let Some(row) = screen.line_by_number(at.line) else { return (at, at) };
    let Some(c) = char_at(row, at.col) else { return (at, at) };
    if !is_word_char(c, word_chars) {
        let w = if row.cells[at.col].attr.has(flags::WIDE) { 2 } else { 1 };
        let col = if row.cells[at.col].attr.has(flags::SPACER) { at.col - 1 } else { at.col };
        return (Point { line: at.line, col }, Point { line: at.line, col: col + w });
    }
    let word = |p: Point| screen.line_by_number(p.line).and_then(|r| char_at(r, p.col)).is_some_and(|c| is_word_char(c, word_chars));
    // backwards, into the line above when it wrapped into this one
    let mut start = at;
    loop {
        if start.col > 0 {
            let p = Point { col: start.col - 1, ..start };
            if !word(p) {
                break;
            }
            start = p;
        } else {
            let Some(prev) = start.line.checked_sub(1).and_then(|l| screen.line_by_number(l).map(|r| (l, r))) else { break };
            if !prev.1.wrapped || prev.1.cells.is_empty() {
                break;
            }
            let p = Point { line: prev.0, col: prev.1.cells.len() - 1 };
            if !word(p) {
                break;
            }
            start = p;
        }
    }
    // forwards, into the next line when this one wrapped
    let mut end = at;
    loop {
        let row = screen.line_by_number(end.line).unwrap();
        if end.col + 1 < row.cells.len() {
            let p = Point { col: end.col + 1, ..end };
            if !word(p) {
                break;
            }
            end = p;
        } else {
            let p = Point { line: end.line + 1, col: 0 };
            if !row.wrapped || !word(p) {
                break;
            }
            end = p;
        }
    }
    (start, Point { col: end.col + 1, ..end })
}

/// The whole line around `at`, with the lines it wrapped onto: (start, end).
pub fn line_at(screen: &Screen, at: Point) -> (Point, Point) {
    let mut first = at.line;
    while let Some(prev) = first.checked_sub(1).and_then(|l| screen.line_by_number(l))
        && prev.wrapped
    {
        first -= 1;
    }
    let mut last = at.line;
    while let Some(r) = screen.line_by_number(last)
        && r.wrapped
        && screen.line_by_number(last + 1).is_some()
    {
        last += 1;
    }
    let end = screen.line_by_number(last).map_or(0, |r| r.cells.len());
    (Point { line: first, col: 0 }, Point { line: last, col: end })
}

/// Characters a URL may hold (RFC 3986), besides letters and digits.
const URL_CHARS: &str = "-._~:/?#[]@!$&'()*+,;=%";

/// URL schemes found in plain text.
const SCHEMES: [&str; 4] = ["https://", "http://", "file://", "mailto:"];

/// A URL written in the text at `at` (http, https, file or mailto), with
/// its start and end: for hovering with Ctrl. Punctuation that usually
/// ends a sentence is left out at its end.
pub fn url_at(screen: &Screen, at: Point) -> Option<(Point, Point, String)> {
    let (start, end) = word_at(screen, at, URL_CHARS);
    // the word's characters: where each is, its width and the character
    let mut chars: Vec<(Point, usize, char)> = Vec::new();
    let mut p = start;
    while p < end {
        let row = screen.line_by_number(p.line)?;
        if p.col >= row.cells.len() {
            p = Point { line: p.line + 1, col: 0 };
            continue;
        }
        let c = row.cells[p.col];
        if !c.attr.has(flags::SPACER) {
            chars.push((p, if c.attr.has(flags::WIDE) { 2 } else { 1 }, c.ch));
        }
        p.col += 1;
    }
    let hovered = chars.iter().position(|&(p, w, _)| p.line == at.line && p.col <= at.col && at.col < p.col + w)?;
    let text: String = chars.iter().map(|c| c.2).collect();
    // the last scheme that starts at or before the hovered character
    let (s, scheme) = SCHEMES.iter().flat_map(|sch| text.match_indices(sch)).map(|(i, m)| (text[..i].chars().count(), m.len())).filter(|&(i, _)| i <= hovered).max()?;
    let mut url: Vec<char> = text.chars().skip(s).collect();
    while let Some(&c) = url.last()
        && ".,;:!?'\")]".contains(c)
    {
        // a closing bracket stays when the URL opened one
        if (c == ')' && url.contains(&'(')) || (c == ']' && url.contains(&'[')) {
            break;
        }
        url.pop();
    }
    let n = url.len();
    if hovered >= s + n || n <= scheme {
        return None;
    }
    let (first, (last, w, _)) = (chars[s].0, chars[s + n - 1]);
    Some((first, Point { col: last.col + w, ..last }, url.into_iter().collect()))
}
