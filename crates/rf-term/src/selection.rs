//! Text selection by line number and column, so it stays on its text while
//! the text scrolls into the scrollback.

use crate::screen::Screen;

/// A point between cells: line number (see [`Screen::line_number`]) and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub line: u64,
    pub col: usize,
}

/// A selection from `anchor` (where the drag started) to `head`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Point,
    pub head: Point,
}

impl Selection {
    pub fn new(at: Point) -> Selection {
        Selection { anchor: at, head: at }
    }

    /// Start and end in reading order; the end column is exclusive.
    pub fn ordered(&self) -> (Point, Point) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    pub fn is_empty(&self) -> bool {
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
        let start = if line == a.line { a.col } else { 0 };
        let end = if line == b.line { b.col } else { cols };
        (start < end).then_some((start, end.min(cols)))
    }

    /// The selected text. Lines that were wrapped by the terminal are
    /// joined; other lines end with `\n`. Trailing spaces are cut.
    pub fn text(&self, screen: &Screen) -> String {
        let mut out = String::new();
        let (a, b) = self.ordered();
        for line in a.line..=b.line {
            let Some(row) = screen.line_by_number(line) else { continue };
            let Some((from, to)) = self.cols_on(line, row.cells.len()) else { continue };
            let joined = line != b.line && row.wrapped && to == row.cells.len();
            out.push_str(&row.text(from, to, !joined));
            if line != b.line && !joined {
                out.push('\n');
            }
        }
        out
    }
}
