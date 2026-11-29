//! Folding: hidden line ranges, and the map between lines and the rows
//! the view shows.
//!
//! A fold keeps its first line and hides the lines after it up to its last
//! line. Folded lines are not laid out or painted: the view walks rows,
//! and a row is found from a line (and back) with a binary search over the
//! hidden runs, so a thousand folds cost nothing per frame.
//!
//! What can fold: ranges the app gives ([`super::set_fold_ranges`]), else
//! the grammar's rule: from a line whose brackets stay open to the line
//! before the closing bracket, or (Python, XML) a line and the lines below
//! it that are indented more.

use super::model::{Doc, EditMap};
use rf_syntax::{FoldBy, Kind, Token};

#[derive(Clone, Debug, Default)]
pub struct Folds {
    /// Folded ranges (first line, last line), sorted by first line. They may nest.
    folded: Vec<(usize, usize)>,
    /// Hidden runs, merged: (first hidden line, last hidden line, lines
    /// hidden before this run).
    runs: Vec<(usize, usize, usize)>,
    /// Ranges the app says can fold (first line, last line).
    pub ranges: Vec<(usize, usize)>,
}

impl Folds {
    fn rebuild(&mut self) {
        self.folded.sort_unstable();
        self.folded.dedup();
        self.runs.clear();
        let mut hidden = 0;
        for &(s, e) in &self.folded {
            let (a, b) = (s + 1, e);
            if a > b {
                continue;
            }
            match self.runs.last_mut() {
                Some(r) if a <= r.1 + 1 => {
                    if b > r.1 {
                        hidden += b - r.1;
                        r.1 = b;
                    }
                }
                _ => {
                    self.runs.push((a, b, hidden));
                    hidden += b - a + 1;
                }
            }
        }
    }

    /// The hidden runs: (first hidden line, last hidden line, lines
    /// hidden before the run). Word wrap counts its rows from them.
    pub(crate) fn runs(&self) -> &[(usize, usize, usize)] {
        &self.runs
    }

    /// The folded ranges.
    pub fn folded(&self) -> &[(usize, usize)] {
        &self.folded
    }

    /// Fold lines `first..=last` (the first stays visible).
    pub fn fold(&mut self, first: usize, last: usize) -> bool {
        if last <= first || self.folded.contains(&(first, last)) {
            return false;
        }
        self.folded.push((first, last));
        self.rebuild();
        true
    }

    /// Open the fold that starts at `line`.
    pub fn unfold(&mut self, line: usize) -> bool {
        let n = self.folded.len();
        self.folded.retain(|f| f.0 != line);
        self.rebuild();
        n != self.folded.len()
    }

    /// Open every fold that hides `line`.
    pub fn reveal(&mut self, line: usize) -> bool {
        if !self.is_hidden(line) {
            return false;
        }
        self.folded.retain(|&(s, e)| !(s < line && line <= e));
        self.rebuild();
        true
    }

    pub fn unfold_all(&mut self) {
        self.folded.clear();
        self.runs.clear();
    }

    /// A fold starts at `line` (and is closed).
    pub fn is_folded(&self, line: usize) -> bool {
        self.folded.iter().any(|f| f.0 == line && self.runs.iter().any(|r| r.0 == line + 1 || (r.0 <= line + 1 && line < r.1)))
    }

    /// The end of the fold that starts at `line`, if it is closed.
    pub fn folded_end(&self, line: usize) -> Option<usize> {
        let k = self.folded.partition_point(|f| f.0 < line);
        self.folded[k..].iter().take_while(|f| f.0 == line).map(|f| f.1).max().filter(|_| !self.is_hidden(line))
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        let k = self.runs.partition_point(|r| r.0 <= line);
        k > 0 && line <= self.runs[k - 1].1
    }

    /// The row a line shows on (a hidden line: the row of its fold).
    pub fn row_of(&self, line: usize) -> usize {
        let k = self.runs.partition_point(|r| r.0 <= line);
        if k == 0 {
            return line;
        }
        let r = self.runs[k - 1];
        if line <= r.1 { r.0 - 1 - r.2 } else { line - r.2 - (r.1 - r.0 + 1) }
    }

    /// The line shown on `row`.
    pub fn line_of(&self, row: usize) -> usize {
        let k = self.runs.partition_point(|r| r.0 - r.2 <= row);
        if k == 0 {
            return row;
        }
        let r = self.runs[k - 1];
        row + r.2 + (r.1 - r.0 + 1)
    }

    /// Rows for a text of `lines` lines.
    pub fn row_count(&self, lines: usize) -> usize {
        let hidden = self.runs.last().map_or(0, |r| r.2 + r.1 - r.0 + 1);
        lines.saturating_sub(hidden).max(1)
    }

    /// Move with an edit. A fold whose hidden lines the edit touched opens.
    pub(crate) fn edit(&mut self, m: &EditMap) {
        if self.folded.is_empty() && self.ranges.is_empty() {
            return;
        }
        let touched = |&(s, e): &(usize, usize)| m.start.line <= e && m.old_end.line > s;
        let moved = |v: &mut Vec<(usize, usize)>| {
            v.retain(|f| !touched(f));
            for f in v.iter_mut() {
                *f = (m.map_line(f.0), m.map_line(f.1));
            }
            v.retain(|f| f.1 > f.0);
        };
        moved(&mut self.folded);
        moved(&mut self.ranges);
        self.rebuild();
    }
}

fn indent_of(line: &str) -> Option<usize> {
    let t = line.trim_start_matches([' ', '\t']);
    (!t.is_empty()).then(|| line[..line.len() - t.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum())
}

impl Doc {
    /// Net brackets a line opens (closing ones count down), skipping
    /// brackets inside strings and comments (`tokens` of the line).
    /// How many blocks a line opens, skipping brackets inside strings and
    /// comments (`tokens` of the line). `} else {` closes one and opens
    /// one: it still opens a block.
    pub(crate) fn bracket_balance(&self, text: &str, tokens: &[Token]) -> isize {
        let (depth, low) = self.bracket_balance_signed(text, tokens);
        if low < 0 && depth >= 0 { depth - low } else { depth }
    }

    fn line_tokens(&mut self, line: usize, out: &mut Vec<Token>) {
        out.clear();
        let text = self.buf.paragraph(line).map_or("", |(_, p)| p.text.as_str());
        if let Some(h) = &mut self.hl {
            h.tokens(line, text, out);
        }
    }

    /// The last line of the block that can fold at `line`, if any.
    pub fn fold_end(&mut self, line: usize) -> Option<usize> {
        if line >= self.line_count() {
            return None;
        }
        if let Some(r) = self.folds.ranges.iter().filter(|r| r.0 == line).map(|r| r.1).max() {
            return Some(r);
        }
        let by = self.grammar().map_or(FoldBy::Brackets, |g| g.fold);
        let n = self.line_count();
        match by {
            FoldBy::Indent => {
                let base = indent_of(self.line(line))?;
                let mut end = None;
                for l in line + 1..n {
                    match indent_of(self.line(l)) {
                        Some(i) if i <= base => break,
                        Some(_) => end = Some(l),
                        None => {}
                    }
                }
                end
            }
            FoldBy::Brackets => {
                let mut toks = Vec::new();
                self.line_tokens(line, &mut toks);
                let mut depth = self.bracket_balance(self.line(line), &toks);
                if depth <= 0 {
                    return None;
                }
                // scan on (a fold of a huge block may look far)
                for l in line + 1..n.min(line + 200_000) {
                    self.line_tokens(l, &mut toks);
                    let text = self.line(l).to_string();
                    let b = self.bracket_balance_signed(&text, &toks);
                    if depth + b.1 <= 0 {
                        // up to the line before the closing one, unless the
                        // closing line has code before its bracket
                        let closes_first = text.trim_start().starts_with(['}', ')', ']']);
                        let end = if closes_first { l - 1 } else { l };
                        return (end > line).then_some(end);
                    }
                    depth += b.0;
                }
                None
            }
        }
    }

    /// (net change, lowest point) of the bracket depth along a line.
    fn bracket_balance_signed(&self, text: &str, tokens: &[Token]) -> (isize, isize) {
        let brackets: &[(char, char)] = match self.grammar() {
            Some(g) => &g.brackets,
            None => &[('(', ')'), ('[', ']'), ('{', '}')],
        };
        let (mut depth, mut low) = (0isize, 0isize);
        let mut ti = 0;
        for (i, c) in text.char_indices() {
            while ti < tokens.len() && (tokens[ti].end as usize) <= i {
                ti += 1;
            }
            if tokens.get(ti).is_some_and(|t| matches!(t.kind, Kind::String | Kind::Comment | Kind::Escape)) {
                continue;
            }
            if brackets.iter().any(|b| b.0 == c && c != '<') {
                depth += 1;
            } else if brackets.iter().any(|b| b.1 == c && c != '>') {
                depth -= 1;
                low = low.min(depth);
            }
        }
        (depth, low)
    }

    /// Can `line` fold? A quick test for the gutter (`tokens`: the line's).
    pub(crate) fn foldable(&self, line: usize, tokens: &[Token]) -> bool {
        if self.folds.ranges.iter().any(|r| r.0 == line) {
            return true;
        }
        match self.grammar().map_or(FoldBy::Brackets, |g| g.fold) {
            FoldBy::Brackets => self.bracket_balance(self.line(line), tokens) > 0,
            FoldBy::Indent => {
                let Some(base) = indent_of(self.line(line)) else { return false };
                (line + 1..self.line_count().min(line + 50)).find_map(|l| indent_of(self.line(l))).is_some_and(|i| i > base)
            }
        }
    }

    /// Fold or unfold the block at `line`. True when something changed.
    pub fn toggle_fold(&mut self, line: usize) -> bool {
        if self.folds.folded_end(line).is_some() {
            return self.folds.unfold(line);
        }
        match self.fold_end(line) {
            Some(end) => {
                let changed = self.folds.fold(line, end);
                self.carets_out_of_folds();
                changed
            }
            None => false,
        }
    }

    /// Fold every block that can fold (outermost first).
    pub fn fold_all(&mut self) {
        let mut line = 0;
        while line < self.line_count() {
            match self.fold_end(line) {
                Some(end) => {
                    self.folds.fold(line, end);
                    line = end + 1;
                }
                None => line += 1,
            }
        }
        self.carets_out_of_folds();
    }

    /// Carets inside folded lines go to the end of the fold's first line.
    pub(crate) fn carets_out_of_folds(&mut self) {
        if self.sels.iter().any(|s| self.folds.is_hidden(self.pos(s.head).line)) {
            let v: Vec<_> = self
                .sels
                .iter()
                .map(|s| {
                    let l = self.pos(s.head).line;
                    if self.folds.is_hidden(l) {
                        let first = self.folds.line_of(self.folds.row_of(l));
                        super::model::Sel::caret(self.line_end(first))
                    } else {
                        *s
                    }
                })
                .collect();
            let p = self.primary;
            self.set_sels(v, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_lines_map_both_ways() {
        let mut f = Folds::default();
        f.fold(2, 5); // hides 3..=5
        f.fold(10, 12); // hides 11..=12
        f.fold(3, 4); // nested, inside the first
        assert_eq!(f.row_count(20), 15);
        for (line, row) in [(0, 0), (2, 2), (3, 2), (5, 2), (6, 3), (10, 7), (11, 7), (13, 8), (19, 14)] {
            assert_eq!(f.row_of(line), row, "row of {line}");
        }
        for (row, line) in [(0, 0), (2, 2), (3, 6), (7, 10), (8, 13), (14, 19)] {
            assert_eq!(f.line_of(row), line, "line of {row}");
        }
        assert!(f.is_hidden(4) && !f.is_hidden(2) && !f.is_hidden(6));
        assert_eq!(f.folded_end(2), Some(5));
        f.unfold(2);
        // the nested fold stays closed
        assert!(f.is_hidden(4) && !f.is_hidden(5));
    }

    #[test]
    fn folds_by_brackets_and_indent() {
        let mut d = Doc::new("fn a() {\n    let s = \"{\";\n    if x {\n        y();\n    }\n}\nfn b() {}");
        d.set_grammar(rf_syntax::grammar("rust"));
        assert_eq!(d.fold_end(0), Some(4));
        assert_eq!(d.fold_end(2), Some(3));
        assert_eq!(d.fold_end(6), None, "closes on its own line");
        assert_eq!(d.fold_end(1), None, "a bracket in a string does not count");
        assert!(d.toggle_fold(0));
        assert_eq!(d.folds.row_of(6), 2);
        let mut p = Doc::new("def f():\n    a = 1\n\n    b = 2\nx = 3");
        p.set_grammar(rf_syntax::grammar("python"));
        assert_eq!(p.fold_end(0), Some(3));
        assert_eq!(p.fold_end(1), None);
    }

    #[test]
    fn edits_move_folds_and_open_touched_ones() {
        let mut d = Doc::new("a {\nb\nc\n}\nd {\ne\n}");
        d.set_grammar(rf_syntax::grammar("rust"));
        d.toggle_fold(0);
        d.toggle_fold(4);
        assert_eq!(d.folds.folded(), &[(0, 2), (4, 5)]);
        // a line inserted at the top moves both
        d.apply(vec![super::super::model::TextEdit::new(0, 0, "x\n")], None, super::super::model::EditKind::Other);
        assert_eq!(d.folds.folded(), &[(1, 3), (5, 6)]);
        // an edit inside the hidden lines of the second opens it
        let at = d.line_start(6);
        d.apply(vec![super::super::model::TextEdit::new(at, at, "!")], None, super::super::model::EditKind::Other);
        assert_eq!(d.folds.folded(), &[(1, 3)]);
    }
}
