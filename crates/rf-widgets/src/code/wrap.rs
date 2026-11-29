//! Word wrap: the rows of each line at the width of the text.
//!
//! A line breaks into rows of `cols` cells. A character is one cell and a
//! tab is four (as the view draws it). A row breaks after a space where it
//! can, else inside the word. The number of rows of each line is kept,
//! with a Fenwick tree over them (folded lines count 0), so the row at a
//! height and the first row of a line are a binary search.
//!
//! Costs: when wrap turns on or the width changes, one pass over the
//! text. After an edit, the changed lines are counted again; the tree is
//! made again only when lines came or went or the folds changed. With
//! wrap off nothing here runs, and the rows are the folds' rows.

use super::fold::Folds;
use super::model::{Doc, Metrics, Pos, Sel};
use renderfi::rf_text::Change;

/// Cells a tab takes (the view draws a tab four spaces wide).
const TAB_CELLS: usize = 4;

/// Where `text` breaks into rows of `cols` cells: the byte column where
/// each row after the first starts. Empty: one row.
pub(crate) fn breaks(text: &str, cols: usize, out: &mut Vec<usize>) {
    out.clear();
    if cols == 0 || text.len() * TAB_CELLS <= cols {
        return;
    }
    let mut cells = 0;
    let mut row_start = 0;
    // the last place a row can break: after spaces, before a word
    // (its byte column, and the cells of the row before it)
    let mut soft: Option<(usize, usize)> = None;
    let mut prev_space = false;
    for (i, ch) in text.char_indices() {
        let w = if ch == '\t' { TAB_CELLS } else { 1 };
        let space = ch == ' ' || ch == '\t';
        if !space && prev_space {
            soft = Some((i, cells));
        }
        // (spaces may hang over the end of a row)
        if cells + w > cols && i > row_start && !space {
            let at = match soft {
                Some((b, c)) if b > row_start => {
                    cells -= c;
                    b
                }
                _ => {
                    cells = 0;
                    i
                }
            };
            out.push(at);
            row_start = at;
            soft = None;
        }
        cells += w;
        prev_space = space;
    }
}

/// The rows of each line when word wrap is on.
#[derive(Default)]
pub(crate) struct Wrap {
    pub on: bool,
    /// Cells per row the counts are for (0: not made).
    cols: usize,
    /// Rows per line.
    counts: Vec<u32>,
    /// Fenwick tree over the rows shown per line (hidden lines 0), from 1.
    tree: Vec<u64>,
    total: usize,
    /// The folds' hidden runs the tree was made for.
    runs: Vec<(usize, usize, usize)>,
}

impl Wrap {
    /// Wrap is on and its counts fit the text.
    pub fn active(&self, doc: &Doc) -> bool {
        self.on && self.cols > 0 && self.counts.len() == doc.line_count()
    }

    /// Bring the counts in line with the text: `cols` cells per row, and
    /// `change`, the lines changed since the last call.
    pub fn sync(&mut self, doc: &Doc, cols: usize, change: Option<Change>) {
        if !self.on || cols == 0 {
            if self.cols != 0 || !self.counts.is_empty() {
                *self = Wrap { on: self.on, ..Wrap::default() };
            }
            return;
        }
        let n = doc.line_count();
        let mut out = Vec::new();
        let count = |text: &str, out: &mut Vec<usize>| {
            breaks(text, cols, out);
            out.len() as u32 + 1
        };
        let mut rebuild = false;
        let mut changed: Option<(usize, usize)> = None;
        if cols != self.cols || self.counts.len() != n && change.is_none() {
            self.cols = cols;
            self.counts.clear();
            self.counts.extend(doc.buf.paragraphs_from(0).map(|(_, p)| count(&p.text, &mut out)));
            rebuild = true;
        } else if let Some(c) = change {
            let end = (c.first + c.removed).min(self.counts.len());
            let first = c.first.min(end);
            let new: Vec<u32> = doc.buf.paragraphs_from(first).take(c.inserted).map(|(_, p)| count(&p.text, &mut out)).collect();
            self.counts.splice(first..end, new);
            if self.counts.len() != n {
                // (a change we could not follow: count everything)
                self.counts.clear();
                self.counts.extend(doc.buf.paragraphs_from(0).map(|(_, p)| count(&p.text, &mut out)));
                rebuild = true;
            } else if c.removed != c.inserted {
                rebuild = true;
            } else {
                changed = Some((first, first + c.inserted));
            }
        }
        if rebuild || self.runs != doc.folds.runs() || self.tree.len() != n + 1 {
            self.build(&doc.folds);
        } else if let Some((a, b)) = changed {
            // the same lines, other counts: update the tree where they changed
            for line in a..b.min(n) {
                if doc.folds.is_hidden(line) {
                    continue;
                }
                let old = self.prefix(line + 1) - self.prefix(line);
                let new = self.counts[line] as u64;
                if old != new {
                    self.add(line, new as i64 - old as i64);
                }
            }
        }
    }

    /// Make the tree from the counts and the folds.
    fn build(&mut self, folds: &Folds) {
        let n = self.counts.len();
        self.runs = folds.runs().to_vec();
        self.tree.clear();
        self.tree.push(0);
        self.tree.extend(self.counts.iter().map(|&c| c as u64));
        for r in &self.runs {
            for v in &mut self.tree[(r.0 + 1).min(n + 1)..(r.1 + 2).min(n + 1)] {
                *v = 0;
            }
        }
        self.total = self.tree.iter().sum::<u64>() as usize;
        for i in 1..=n {
            let j = i + (i.isolate_lowest_one());
            if j <= n {
                self.tree[j] += self.tree[i];
            }
        }
    }

    fn add(&mut self, line: usize, delta: i64) {
        let mut i = line + 1;
        while i < self.tree.len() {
            self.tree[i] = (self.tree[i] as i64 + delta) as u64;
            i += i.isolate_lowest_one();
        }
        self.total = (self.total as i64 + delta) as usize;
    }

    /// The rows of the lines before `line`.
    fn prefix(&self, line: usize) -> u64 {
        let mut i = line.min(self.tree.len().saturating_sub(1));
        let mut s = 0;
        while i > 0 {
            s += self.tree[i];
            i -= i.isolate_lowest_one();
        }
        s
    }

    /// The number of rows the view shows.
    pub fn rows(&self, doc: &Doc) -> usize {
        if self.active(doc) { self.total.max(1) } else { doc.folds.row_count(doc.line_count()) }
    }

    /// The line on `row` and which of its rows it is.
    pub fn row_line(&self, doc: &Doc, row: usize) -> (usize, usize) {
        if !self.active(doc) {
            return (doc.folds.line_of(row).min(doc.line_count().saturating_sub(1)), 0);
        }
        let n = self.counts.len();
        let row = row.min(self.total.saturating_sub(1)) as u64;
        let (mut pos, mut rem) = (0, row);
        let mut step = if n == 0 { 0 } else { 1 << (usize::BITS - 1 - n.leading_zeros()) };
        while step > 0 {
            if pos + step <= n && self.tree[pos + step] <= rem {
                pos += step;
                rem -= self.tree[pos];
            }
            step >>= 1;
        }
        let line = pos.min(n.saturating_sub(1));
        (line, (rem as usize).min(self.counts.get(line).map_or(0, |&c| c as usize - 1)))
    }

    /// The first row of `line` (a hidden line: the row of its fold).
    pub fn line_row(&self, doc: &Doc, line: usize) -> usize {
        let row = doc.folds.row_of(line);
        if !self.active(doc) {
            return row;
        }
        self.prefix(doc.folds.line_of(row)) as usize
    }

    /// Where the rows of `text` start after the first (none with wrap off).
    pub fn segments(&self, doc: &Doc, text: &str, out: &mut Vec<usize>) {
        if self.active(doc) {
            breaks(text, self.cols, out);
        } else {
            out.clear();
        }
    }

    /// The row of a place and the column its row starts at.
    pub fn place(&self, doc: &Doc, p: Pos) -> (usize, usize) {
        let row = self.line_row(doc, p.line);
        if !self.active(doc) {
            return (row, 0);
        }
        let mut b = Vec::new();
        breaks(doc.line(p.line), self.cols, &mut b);
        let sub = b.partition_point(|&x| x <= p.col);
        (row + sub, if sub == 0 { 0 } else { b[sub - 1] })
    }

    /// The columns of row `sub` of `line`: start, end, and if it is the last.
    pub fn segment(&self, doc: &Doc, line: usize, sub: usize) -> (usize, usize, bool) {
        let text = doc.line(line);
        let mut b = Vec::new();
        self.segments(doc, text, &mut b);
        let sub = sub.min(b.len());
        let a = if sub == 0 { 0 } else { b[sub - 1] };
        match b.get(sub) {
            Some(&e) => (a, e, false),
            None => (a, text.len(), true),
        }
    }

    /// The column at `x` (from the start of the row) in row `sub` of `line`.
    pub fn col_at(&self, doc: &Doc, line: usize, sub: usize, x: f32, m: &mut dyn Metrics) -> usize {
        let text = doc.line(line);
        let (a, b, last) = self.segment(doc, line, sub);
        let x0 = if a == 0 { 0.0 } else { m.x(line, text, a) };
        let col = m.col(line, text, x + x0).max(a);
        if col >= b && !last {
            // the end of a row that is not the last: the caret would be on the next row
            text[..b].char_indices().next_back().map_or(a, |(i, _)| i.max(a))
        } else {
            col
        }
    }
}

/// The caret `rows` rows up or down at x `goal` (from the start of its
/// row), over wrapped rows and folded lines: (offset, goal).
pub(crate) fn vertical(wrap: &Wrap, doc: &Doc, s: &Sel, rows: isize, m: &mut dyn Metrics) -> (usize, Option<f32>) {
    let p = doc.pos(s.head);
    let (row, a) = wrap.place(doc, p);
    let text = doc.line(p.line);
    let goal = s.goal.unwrap_or_else(|| m.x(p.line, text, p.col) - if a == 0 { 0.0 } else { m.x(p.line, text, a) });
    let target = row as isize + rows;
    if target < 0 {
        return (0, Some(goal));
    }
    if target >= wrap.rows(doc) as isize {
        return (doc.len(), Some(goal));
    }
    let (line, sub) = wrap.row_line(doc, target as usize);
    (doc.line_start(line) + wrap.col_at(doc, line, sub, goal, m), Some(goal))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, cols: usize) -> Vec<&str> {
        let mut b = Vec::new();
        breaks(text, cols, &mut b);
        let mut v = Vec::new();
        let mut a = 0;
        for &x in &b {
            v.push(&text[a..x]);
            a = x;
        }
        v.push(&text[a..]);
        v
    }

    #[test]
    fn breaks_after_spaces() {
        assert_eq!(rows("let a = 1;", 40), vec!["let a = 1;"]);
        assert_eq!(rows("one two three four", 9), vec!["one two ", "three ", "four"]);
        // a word longer than a row breaks inside
        assert_eq!(rows("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        // a tab is four cells
        assert_eq!(rows("\t\tab", 10).len(), 1);
        assert_eq!(rows("\t\tabcdef", 10), vec!["\t\t", "abcdef"]);
    }

    #[test]
    fn rows_and_lines() {
        let mut d = Doc::new("aaaa bbbb cccc\nx\nyyyy yyyy");
        let mut w = Wrap { on: true, ..Wrap::default() };
        w.sync(&d, 5, None);
        assert_eq!(w.rows(&d), 3 + 1 + 2);
        assert_eq!(w.row_line(&d, 0), (0, 0));
        assert_eq!(w.row_line(&d, 2), (0, 2));
        assert_eq!(w.row_line(&d, 3), (1, 0));
        assert_eq!(w.row_line(&d, 5), (2, 1));
        assert_eq!(w.line_row(&d, 2), 4);
        // an edit makes line 1 longer
        let at = d.line_start(1);
        d.apply(vec![super::super::model::TextEdit::new(at, at, "zzzzz ")], None, super::super::model::EditKind::Other);
        let c = d.take_line_changes();
        w.sync(&d, 5, c);
        assert_eq!(w.rows(&d), 3 + 2 + 2);
        // fold the first line into the second: line 1 is hidden
        d.folds.fold(0, 1);
        w.sync(&d, 5, None);
        assert_eq!(w.rows(&d), 3 + 2);
        assert_eq!(w.row_line(&d, 3), (2, 0));
        assert_eq!(w.line_row(&d, 1), 0);
    }
}
