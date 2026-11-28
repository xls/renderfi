//! Find and replace, and Ctrl+D (select the next match of the selection).
//!
//! The query is plain text or a regex (`rf_syntax::regex`: a lazy DFA
//! finds the lines with a match, a Pike VM the matches in them). Matches
//! are found line by line, so a match never spans a line break. They are
//! kept with the text: an edit moves them and finds them again in the
//! lines it changed only.

use super::model::{Doc, EditKind, EditMap, Pos, Sel, TextEdit};
use rf_syntax::regex::{self, Cache, Options, Regex};

/// How a query matches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    /// The query is a regex (else plain text).
    pub regex: bool,
    pub case_sensitive: bool,
    /// Only whole words match.
    pub whole_word: bool,
}

pub struct Find {
    pub query: String,
    pub options: FindOptions,
    re: Regex,
    cache: Cache,
    /// Every match, in order.
    pub matches: Vec<(Pos, Pos)>,
    /// Lines to search again (edited since).
    dirty: Vec<(usize, usize)>,
    /// Search everything again (a new text).
    pub stale: bool,
}

impl Find {
    fn compile(query: &str, o: FindOptions) -> Result<Regex, String> {
        let pat = if o.regex { query.to_string() } else { regex::escape(query) };
        let pat = if o.whole_word { format!(r"\b(?:{pat})\b") } else { pat };
        Regex::with_options(&pat, Options { case_insensitive: !o.case_sensitive }).map_err(|e| e.to_string())
    }

    pub(crate) fn edit(&mut self, m: &EditMap) {
        let (a, b) = (m.start.line, m.old_end.line);
        let delta = m.new_end.line as isize - b as isize;
        // matches on the edited lines are found again (a match is on one
        // line); the ones after move down or up when lines came or went
        let k0 = self.matches.partition_point(|x| x.0.line < a);
        let k1 = self.matches.partition_point(|x| x.0.line <= b);
        self.matches.drain(k0..k1);
        if delta != 0 {
            for (s, e) in &mut self.matches[k0..] {
                s.line = (s.line as isize + delta) as usize;
                e.line = s.line;
            }
        }
        for d in &mut self.dirty {
            let shift = |l: usize| if l > b { (l as isize + delta) as usize } else { l.min(m.new_end.line.max(a)) };
            *d = (shift(d.0), shift(d.1));
        }
        self.dirty.push((a, m.new_end.line));
    }

    fn search_line(&mut self, line: usize, text: &str, out: &mut Vec<(Pos, Pos)>) {
        for (s, e) in self.re.find_iter(&mut self.cache, text) {
            if e > s {
                out.push((Pos::new(line, s), Pos::new(line, e)));
            }
        }
    }
}

impl Doc {
    /// Search for `query`: every match is found and shown. Returns the
    /// number of matches, or why the regex is wrong. An empty query ends
    /// the search.
    pub fn find(&mut self, query: &str, options: FindOptions) -> Result<usize, String> {
        if query.is_empty() {
            self.find = None;
            return Ok(0);
        }
        let re = Find::compile(query, options)?;
        self.find = Some(Find { query: query.to_string(), options, re, cache: Cache::new(), matches: Vec::new(), dirty: Vec::new(), stale: true });
        self.find_refresh();
        Ok(self.find.as_ref().map_or(0, |f| f.matches.len()))
    }

    /// Search the lines that changed since the last search.
    pub fn find_refresh(&mut self) {
        let Some(f) = &mut self.find else { return };
        if f.stale {
            f.stale = false;
            f.dirty.clear();
            let mut out = Vec::new();
            for (line, (_, p)) in self.buf.paragraphs_from(0).enumerate() {
                f.search_line(line, &p.text, &mut out);
            }
            f.matches = out;
            return;
        }
        if f.dirty.is_empty() {
            return;
        }
        let mut dirty = std::mem::take(&mut f.dirty);
        dirty.sort_unstable();
        let n = self.buf.paragraph_count();
        let mut last = 0;
        for (a, b) in dirty {
            let a = a.max(last).min(n);
            let b = b.min(n.saturating_sub(1));
            if a > b {
                continue;
            }
            last = b + 1;
            let mut found = Vec::new();
            for (i, (_, p)) in self.buf.paragraphs_from(a).take(b + 1 - a).enumerate() {
                f.search_line(a + i, &p.text, &mut found);
            }
            let k = f.matches.partition_point(|m| m.0.line < a);
            let end = f.matches[k..].partition_point(|m| m.0.line <= b) + k;
            f.matches.splice(k..end, found);
        }
    }

    /// The match the primary caret is in or after: (its index, the count).
    pub fn find_position(&self) -> Option<(usize, usize)> {
        let f = self.find.as_ref()?;
        let s = self.primary_sel();
        let (a, b) = (self.pos(s.start()), self.pos(s.end()));
        let i = f.matches.iter().position(|m| m.0 == a && m.1 == b)?;
        Some((i, f.matches.len()))
    }

    /// Select the next match after the primary caret (or the one before
    /// with `back`), going round at the end.
    pub fn find_next(&mut self, back: bool) -> bool {
        self.find_refresh();
        let Some(f) = &self.find else { return false };
        if f.matches.is_empty() {
            return false;
        }
        let s = self.primary_sel();
        let (a, b) = (self.pos(s.start()), self.pos(s.end()));
        let i = if back {
            let k = f.matches.partition_point(|m| m.0 < a);
            if k == 0 { f.matches.len() - 1 } else { k - 1 }
        } else {
            let k = f.matches.partition_point(|m| m.0 < b || (m.0 == a && m.1 == b && a != b));
            if k >= f.matches.len() { 0 } else { k }
        };
        let (ms, me) = f.matches[i];
        let (x, y) = (self.offset(ms), self.offset(me));
        self.folds.reveal(ms.line);
        self.select(x, y);
        true
    }

    /// Replace the selected match (if the selection is one) and select the
    /// next. With a regex, `$1` in `with` is group 1.
    pub fn replace_next(&mut self, with: &str) -> bool {
        self.find_refresh();
        if let Some((i, _)) = self.find_position() {
            let f = self.find.as_mut().unwrap();
            let (ms, me) = f.matches[i];
            let (x, y) = (self.offset(ms), self.offset(me));
            let text = self.replacement(x, y, with);
            self.apply(vec![TextEdit::new(x, y, text.clone())], Some(vec![Sel::caret(x + text.len())]), EditKind::Other);
            self.find_refresh();
        }
        self.find_next(false)
    }

    /// The text that replaces the match `x..y`.
    fn replacement(&mut self, x: usize, y: usize, with: &str) -> String {
        if !self.find.as_ref().is_some_and(|f| f.options.regex) {
            return with.to_string();
        }
        let p = self.pos(x);
        let line = self.buf.paragraph(p.line).map_or(String::new(), |(_, t)| t.text.clone());
        let Some(f) = &mut self.find else { return with.to_string() };
        let mut out = String::new();
        match f.re.captures_at(&mut f.cache, &line, p.col) {
            Some(c) if c.get(0) == Some((p.col, p.col + (y - x))) => regex::expand(with, &c, &line, &mut out),
            _ => out.push_str(with),
        }
        out
    }

    /// Replace every match, as one undo step. Returns how many.
    pub fn replace_all(&mut self, with: &str) -> usize {
        self.find_refresh();
        let Some(f) = &self.find else { return 0 };
        let ranges: Vec<(usize, usize)> = f.matches.iter().map(|m| (self.offset(m.0), self.offset(m.1))).collect();
        let edits: Vec<TextEdit> = ranges.iter().map(|&(x, y)| TextEdit::new(x, y, self.replacement(x, y, with))).collect();
        let n = edits.len();
        self.apply(edits, None, EditKind::Other);
        self.find_refresh();
        n
    }

    /// Ctrl+D: with an empty primary selection select the word at it;
    /// else add a selection at the next match of the selected text (case
    /// sensitive, going round at the end). False when there is no other.
    pub fn select_next_match(&mut self) -> bool {
        let s = self.primary_sel();
        if s.is_empty() {
            let (a, b) = self.word_at(s.head);
            if a == b {
                return false;
            }
            let mut v = self.sels.clone();
            v[self.primary] = Sel::new(a, b);
            let p = self.primary;
            self.seal();
            self.set_sels(v, p);
            return true;
        }
        let needle = self.slice(s.start(), s.end());
        let from = s.end();
        let Some(at) = self.search_text(&needle, from) else { return false };
        if self.sels.iter().any(|x| x.start() == at && x.end() == at + needle.len()) {
            return false;
        }
        self.folds.reveal(self.pos(at).line);
        self.add_sel(Sel::new(at, at + needle.len()));
        true
    }

    /// Select every match of the primary selection (Ctrl+Shift+L).
    pub fn select_all_matches(&mut self) -> usize {
        let s = self.primary_sel();
        let (a, b) = if s.is_empty() { self.word_at(s.head) } else { (s.start(), s.end()) };
        if a == b {
            return 0;
        }
        let needle = self.slice(a, b);
        let mut v = Vec::new();
        let mut from = 0;
        while let Some(at) = self.search_text(&needle, from).filter(|&at| at >= from) {
            v.push(Sel::new(at, at + needle.len()));
            from = at + needle.len();
        }
        let n = v.len();
        let p = v.iter().position(|x| x.start() == a).unwrap_or(0);
        self.seal();
        self.set_sels(v, p);
        n
    }

    /// The next place of `needle` at or after `from`, going round to the
    /// start. Lines are searched one by one; a needle with line breaks
    /// is checked from its first line.
    pub fn search_text(&self, needle: &str, from: usize) -> Option<usize> {
        if needle.is_empty() {
            return None;
        }
        let first = needle.split('\n').next().unwrap_or("");
        let multi = needle.contains('\n');
        let start = self.pos(from);
        let n = self.line_count();
        // (the end of a match is on a character: a place inside one cannot match)
        let check = |line_start: usize, col: usize| {
            let (a, b) = (line_start + col, line_start + col + needle.len());
            !multi || (b <= self.len() && self.fit(b) == b && self.slice(a, b) == needle)
        };
        let scan = |lines: std::ops::Range<usize>, min_col: usize| -> Option<usize> {
            for (i, (ls, p)) in self.buf.paragraphs_from(lines.start).take(lines.len()).enumerate() {
                let t = &p.text;
                let mut col = if i == 0 { min_col.min(t.len()) } else { 0 };
                loop {
                    let found = if multi {
                        // the first line of the needle must end the line
                        t.ends_with(first).then(|| t.len() - first.len()).filter(|&c| c >= col)
                    } else {
                        t[col..].find(first).map(|k| col + k)
                    };
                    match found {
                        Some(c) if check(ls, c) => return Some(ls + c),
                        Some(c) if !multi => col = c + 1,
                        _ => break,
                    }
                    if col > t.len() {
                        break;
                    }
                }
            }
            None
        };
        scan(start.line..n, start.col).or_else(|| scan(0..start.line + 1, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_and_replace_with_groups() {
        let mut d = Doc::new("let a = 1;\nlet bb = 22;\nconst c = 3;");
        let o = FindOptions { regex: true, case_sensitive: true, whole_word: false };
        assert_eq!(d.find(r"let (\w+)", o), Ok(2));
        assert!(d.find("(", o).is_err());
        d.find(r"let (\w+)", o).unwrap();
        assert!(d.find_next(false));
        assert_eq!(d.find_position(), Some((0, 2)));
        assert_eq!(d.replace_all("var $1"), 2);
        assert_eq!(d.text(), "var a = 1;\nvar bb = 22;\nconst c = 3;");
        // one undo step
        d.undo();
        assert_eq!(d.text(), "let a = 1;\nlet bb = 22;\nconst c = 3;");
    }

    #[test]
    fn matches_follow_edits() {
        let mut d = Doc::new("ab ab\nx\nab");
        d.find("ab", FindOptions { case_sensitive: true, ..FindOptions::default() }).unwrap();
        assert_eq!(d.find.as_ref().unwrap().matches.len(), 3);
        // typing a new match in line 1, and a line above everything
        let at = d.line_start(1);
        d.apply(vec![TextEdit::new(at, at, "ab")], None, EditKind::Other);
        d.apply(vec![TextEdit::new(0, 0, "\n")], None, EditKind::Other);
        d.find_refresh();
        let m: Vec<_> = d.find.as_ref().unwrap().matches.iter().map(|m| (m.0.line, m.0.col)).collect();
        assert_eq!(m, vec![(1, 0), (1, 3), (2, 0), (3, 0)]);
        // whole words and case
        let mut d = Doc::new("Ab abc ab");
        assert_eq!(d.find("ab", FindOptions { whole_word: true, ..FindOptions::default() }), Ok(2));
    }

    #[test]
    fn ctrl_d_adds_the_next_match() {
        let mut d = Doc::new("foo bar\nfoo\nbaz foo");
        d.select(1, 1);
        assert!(d.select_next_match());
        assert_eq!(d.sels, vec![Sel::new(0, 3)]);
        assert!(d.select_next_match());
        assert!(d.select_next_match());
        assert_eq!(d.sels.iter().map(|s| s.start()).collect::<Vec<_>>(), vec![0, 8, 16]);
        assert!(!d.select_next_match(), "all are selected");
        // typing replaces all three as one step
        let edits = d.sels.iter().map(|s| TextEdit::new(s.start(), s.end(), "q")).collect();
        d.apply(edits, None, EditKind::Typing);
        assert_eq!(d.text(), "q bar\nq\nbaz q");
        d.undo();
        assert_eq!(d.text(), "foo bar\nfoo\nbaz foo");
        let mut d = Doc::new("a.b a.b a.b");
        d.select(0, 3);
        assert_eq!(d.select_all_matches(), 3);
        assert_eq!(d.search_text("b\na", 0), None);
        let d = Doc::new("x b\na y b\na");
        assert_eq!(d.search_text("b\na", 0), Some(2));
        assert_eq!(d.search_text("b\na", 3), Some(8));
    }
}
