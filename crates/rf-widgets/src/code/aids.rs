//! Editing commands: typing with auto-indent and bracket pairs, deleting,
//! paste over many carets, indent and outdent, comment toggling, moving
//! and duplicating lines, carets in a column, and bracket matching.
//!
//! Each command makes the edits of all carets at once and applies them
//! with [`Doc::apply`], so it is one undo step.

use super::model::{Doc, EditKind, Metrics, Pos, Sel, TextEdit};
use rf_syntax::{Kind, Token};

/// The lines a selection covers (a selection that ends at a line start
/// does not take that line).
fn line_span(d: &Doc, s: &Sel) -> (usize, usize) {
    let (a, b) = (d.pos(s.start()), d.pos(s.end()));
    let last = if b.col == 0 && b.line > a.line { b.line - 1 } else { b.line };
    (a.line, last)
}

/// The line spans of all selections, merged.
fn line_blocks(d: &Doc) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for s in &d.sels {
        let (a, b) = line_span(d, s);
        match out.last_mut() {
            Some(l) if a <= l.1 + 1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn leading_ws(t: &str) -> &str {
    &t[..t.len() - t.trim_start_matches([' ', '\t']).len()]
}

impl Doc {
    /// One level of indent: a tab or `tab_size` spaces.
    pub fn indent_unit(&self) -> String {
        if self.use_tabs { "\t".into() } else { " ".repeat(self.tab_size) }
    }

    fn char_before(&self, i: usize) -> Option<char> {
        let p = self.pos(i);
        self.line(p.line)[..p.col].chars().next_back()
    }

    fn char_after(&self, i: usize) -> Option<char> {
        let p = self.pos(i);
        self.line(p.line)[p.col..].chars().next()
    }

    /// Type `text` at every caret (replacing selections), with the editing
    /// aids: a typed opening bracket or quote gets its closing one (or
    /// wraps the selection), a typed closing one steps over the one that
    /// is there, and Enter keeps the indent (one more after `{`, and
    /// between `{}` the closing bracket gets its own line).
    pub fn type_text(&mut self, text: &str) {
        let text = super::model::normalize(text);
        let text = text.as_ref();
        if text.is_empty() {
            return;
        }
        let one = {
            let mut cs = text.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) => Some(c),
                _ => None,
            }
        };
        let pairs = self.grammar().map(|g| g.pairs.clone()).unwrap_or_else(|| vec![('(', ')'), ('[', ']'), ('{', '}'), ('"', '"')]);
        let indent_after = self.grammar().map(|g| g.indent_after.clone()).unwrap_or_else(|| vec!['{', '(', '[']);
        let unit = self.indent_unit();
        let mut edits = Vec::new();
        let mut after = Vec::new();
        // the new carets are offsets in the new text: track the shift
        let mut shift = 0isize;
        let at = |x: usize, shift: isize| (x as isize + shift) as usize;
        for s in self.sels.clone() {
            let (a, b) = (s.start(), s.end());
            let removed = (b - a) as isize;
            let next = self.char_after(b);
            match one {
                // step over a closing character that is there already
                Some(c) if s.is_empty() && next == Some(c) && pairs.iter().any(|p| p.1 == c) => {
                    after.push(Sel::caret(at(a + c.len_utf8(), shift)));
                }
                // a pair: wrap a selection, or add the closing one
                Some(c) if pairs.iter().any(|p| p.0 == c) => {
                    let close = pairs.iter().find(|p| p.0 == c).unwrap().1;
                    if !s.is_empty() {
                        let inner = self.slice(a, b);
                        let t = format!("{c}{inner}{close}");
                        edits.push(TextEdit::new(a, b, t));
                        let start = at(a, shift) + c.len_utf8();
                        after.push(Sel::new(start, start + inner.len()));
                        shift += (c.len_utf8() + close.len_utf8()) as isize;
                        continue;
                    }
                    let prev = self.char_before(a);
                    let quote = c == close;
                    let room = next.is_none_or(|n| n.is_whitespace() || pairs.iter().any(|p| p.1 == n) || ",;:".contains(n));
                    let after_word = prev.is_some_and(|p| p.is_alphanumeric() || p == '_' || (quote && p == c));
                    if room && !(quote && after_word) {
                        edits.push(TextEdit::new(a, b, format!("{c}{close}")));
                        after.push(Sel::caret(at(a, shift) + c.len_utf8()));
                        shift += (c.len_utf8() + close.len_utf8()) as isize - removed;
                    } else {
                        edits.push(TextEdit::new(a, b, c.to_string()));
                        after.push(Sel::caret(at(a, shift) + c.len_utf8()));
                        shift += c.len_utf8() as isize - removed;
                    }
                }
                Some('\n') => {
                    let p = self.pos(a);
                    let line = self.line(p.line);
                    let indent = leading_ws(&line[..p.col.max(leading_ws(line).len()).min(line.len())]).to_string();
                    let indent = if p.col < indent.len() { indent[..p.col].to_string() } else { indent };
                    let before = line[..p.col].trim_end();
                    let opens = before.chars().next_back().is_some_and(|ch| indent_after.contains(&ch));
                    let closes = opens && next.is_some_and(|n| pairs.iter().any(|pr| before.ends_with(pr.0) && pr.1 == n));
                    let inner = if opens { format!("{indent}{unit}") } else { indent.clone() };
                    // spaces before the caret on the old line go
                    let a2 = a - (line[..p.col].len() - line[..p.col].trim_end_matches([' ', '\t']).len()).min(p.col - indent.len().min(p.col));
                    let t = if closes { format!("\n{inner}\n{indent}") } else { format!("\n{inner}") };
                    edits.push(TextEdit::new(a2, b, t));
                    after.push(Sel::caret(at(a2, shift) + 1 + inner.len()));
                    shift += (if closes { 2 + inner.len() + indent.len() } else { 1 + inner.len() }) as isize - (b - a2) as isize;
                }
                _ => {
                    edits.push(TextEdit::new(a, b, text.to_string()));
                    after.push(Sel::caret(at(a, shift) + text.len()));
                    shift += text.len() as isize - removed;
                }
            }
        }
        let kind = if one.is_some_and(|c| c != '\n') { EditKind::Typing } else { EditKind::Other };
        if edits.is_empty() {
            let p = self.primary;
            self.seal();
            self.set_sels(after, p);
            return;
        }
        let p = self.primary;
        self.apply(edits, Some(after.clone()), kind);
        // keep the primary caret's index
        self.set_sels(after, p);
    }

    /// Paste: with as many lines as carets, each caret gets its line;
    /// else every caret gets the whole text.
    pub fn paste(&mut self, text: &str) {
        let text = super::model::normalize(text).into_owned();
        let n = self.sels.len();
        if n == 1 {
            // (one caret: a big paste is not split into lines)
            let s = self.sels[0];
            self.apply(vec![TextEdit::new(s.start(), s.end(), text)], None, EditKind::Other);
            return;
        }
        let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or(&text).split('\n').collect();
        let per = lines.len() == n;
        let edits: Vec<TextEdit> = self.sels.iter().enumerate().map(|(i, s)| TextEdit::new(s.start(), s.end(), if per { lines[i].to_string() } else { text.clone() })).collect();
        self.apply(edits, None, EditKind::Other);
    }

    /// Delete the selections, or the character (with `word`: the word)
    /// before each caret. Between a pair (`(|)`) both go; in the indent,
    /// back to the last indent stop.
    pub fn backspace(&mut self, word: bool) {
        let pairs = self.grammar().map(|g| g.pairs.clone()).unwrap_or_default();
        let ts = self.tab_size.max(1);
        let edits = self
            .sels
            .iter()
            .map(|s| {
                if !s.is_empty() {
                    return TextEdit::new(s.start(), s.end(), "");
                }
                let i = s.head;
                if word {
                    return TextEdit::new(self.word_left(i), i, "");
                }
                let (prev, next) = (self.char_before(i), self.char_after(i));
                if let (Some(p), Some(n)) = (prev, next)
                    && pairs.contains(&(p, n))
                {
                    return TextEdit::new(i - p.len_utf8(), i + n.len_utf8(), "");
                }
                let pos = self.pos(i);
                let line = self.line(pos.line);
                if !self.use_tabs && pos.col > 0 && line[..pos.col].bytes().all(|b| b == b' ') {
                    let back = (pos.col - 1) % ts + 1;
                    return TextEdit::new(i - back, i, "");
                }
                TextEdit::new(self.left_of(i), i, "")
            })
            .collect();
        self.apply(edits, None, EditKind::Delete);
    }

    /// Delete the selections, or the character (word) after each caret.
    pub fn delete_forward(&mut self, word: bool) {
        let edits = self.sels.iter().map(|s| if !s.is_empty() { TextEdit::new(s.start(), s.end(), "") } else { TextEdit::new(s.head, if word { self.word_right(s.head) } else { self.right_of(s.head) }, "") }).collect();
        self.apply(edits, None, EditKind::Delete);
    }

    /// Tab: indent the selected lines, or insert an indent at every caret
    /// when no selection covers more than a line.
    pub fn tab(&mut self) {
        let multi = self.sels.iter().any(|s| !s.is_empty() && self.pos(s.start()).line != self.pos(s.end()).line);
        if multi {
            self.indent_lines(false);
            return;
        }
        let ts = self.tab_size.max(1);
        let edits = self
            .sels
            .iter()
            .map(|s| {
                let text = if self.use_tabs {
                    "\t".to_string()
                } else {
                    // up to the next indent stop
                    let col = self.pos(s.start()).col;
                    " ".repeat(ts - col % ts)
                };
                TextEdit::new(s.start(), s.end(), text)
            })
            .collect();
        self.apply(edits, None, EditKind::Typing);
    }

    /// Indent (or outdent) every line a selection touches.
    pub fn indent_lines(&mut self, outdent: bool) {
        let unit = self.indent_unit();
        let ts = self.tab_size.max(1);
        let mut edits = Vec::new();
        for (a, b) in line_blocks(self) {
            for l in a..=b {
                let t = self.line(l);
                let start = self.line_start(l);
                if outdent {
                    let n = if t.starts_with('\t') { 1 } else { t.bytes().take(ts).take_while(|&c| c == b' ').count() };
                    if n > 0 {
                        edits.push(TextEdit::new(start, start + n, ""));
                    }
                } else if !t.is_empty() {
                    edits.push(TextEdit::new(start, start, unit.clone()));
                }
            }
        }
        self.apply(edits, None, EditKind::Other);
    }

    /// Ctrl+/: comment or uncomment the selected lines with the
    /// grammar's line comment (or its block comment around them).
    pub fn toggle_comment(&mut self) {
        let Some(g) = self.grammar().cloned() else { return };
        let blocks = line_blocks(self);
        let mut edits = Vec::new();
        if let Some(lc) = &g.line_comment {
            for (a, b) in blocks {
                let lines: Vec<usize> = (a..=b).filter(|&l| !self.line(l).trim().is_empty()).collect();
                if lines.is_empty() {
                    continue;
                }
                let all = lines.iter().all(|&l| self.line(l).trim_start().starts_with(lc.as_str()));
                let col = lines.iter().map(|&l| leading_ws(self.line(l)).len()).min().unwrap_or(0);
                for l in lines {
                    let t = self.line(l);
                    let s = self.line_start(l);
                    if all {
                        // (as `all` found the mark: after any white space, also a Unicode space)
                        let at = t.len() - t.trim_start().len();
                        let n = lc.len() + t[at + lc.len()..].starts_with(' ') as usize;
                        edits.push(TextEdit::new(s + at, s + at + n, ""));
                    } else {
                        edits.push(TextEdit::new(s + col, s + col, format!("{lc} ")));
                    }
                }
            }
        } else if let Some((open, close)) = &g.block_comment {
            for (a, b) in blocks {
                let (fs, lt) = (self.line(a), self.line(b));
                let (s, e) = (self.line_start(a) + leading_ws(fs).len(), self.line_start(b) + lt.trim_end().len());
                let inner = self.slice(s, e);
                let (o, c) = (format!("{open} "), format!(" {close}"));
                if inner.starts_with(open.as_str()) && inner.ends_with(close.as_str()) && inner.len() >= open.len() + close.len() {
                    let ol = if inner.starts_with(&o) { o.len() } else { open.len() };
                    let cl = if inner.ends_with(&c) && inner.len() >= ol + c.len() { c.len() } else { close.len() };
                    edits.push(TextEdit::new(s, s + ol, ""));
                    edits.push(TextEdit::new(e - cl, e, ""));
                } else {
                    edits.push(TextEdit::new(s, s, o));
                    edits.push(TextEdit::new(e, e, c));
                }
            }
        }
        self.apply(edits, None, EditKind::Other);
    }

    /// Alt+Up / Alt+Down: move the selected lines past the line above or below.
    pub fn move_lines(&mut self, up: bool) {
        let blocks = line_blocks(self);
        let n = self.line_count();
        if (up && blocks.first().is_some_and(|b| b.0 == 0)) || (!up && blocks.last().is_some_and(|b| b.1 + 1 >= n)) {
            return;
        }
        let mut edits = Vec::new();
        let mut moves: Vec<(usize, usize, isize)> = Vec::new();
        for (a, b) in blocks {
            // the block and the line it trades places with, as one range
            let (x, y) = if up { (a - 1, b) } else { (a, b + 1) };
            let (s, e) = (self.line_start(x), self.line_end(y));
            let lines: Vec<&str> = (x..=y).map(|l| self.line(l)).collect();
            let text = if up { [&lines[1..], &lines[..1]].concat().join("\n") } else { [&lines[lines.len() - 1..], &lines[..lines.len() - 1]].concat().join("\n") };
            edits.push(TextEdit::new(s, e, text));
            let other = if up { self.line(a - 1).len() + 1 } else { self.line(b + 1).len() + 1 };
            moves.push((self.line_start(a), self.line_end(b), if up { -(other as isize) } else { other as isize }));
        }
        let sels: Vec<Sel> = self
            .sels
            .iter()
            .map(|s| {
                let d = moves.iter().find(|m| s.start() >= m.0 && s.start() <= m.1).map_or(0, |m| m.2);
                Sel::new((s.anchor as isize + d) as usize, (s.head as isize + d) as usize)
            })
            .collect();
        self.apply(edits, Some(sels), EditKind::Other);
    }

    /// Shift+Alt+Down: copy the selected lines below themselves; the
    /// carets go to the copy.
    pub fn duplicate_lines(&mut self) {
        self.copy_lines(false);
    }

    /// Shift+Alt+Up: copy the selected lines above themselves; the carets
    /// stay on the upper copy.
    pub fn duplicate_lines_up(&mut self) {
        self.copy_lines(true);
    }

    fn copy_lines(&mut self, up: bool) {
        let blocks = line_blocks(self);
        let mut edits = Vec::new();
        let mut shift = 0usize;
        let mut sels = Vec::new();
        for (a, b) in &blocks {
            let (s, e) = (self.line_start(*a), self.line_end(*b));
            let text = self.slice(s, e);
            edits.push(TextEdit::new(e, e, format!("\n{text}")));
            for sel in self.sels.iter().filter(|x| x.start() >= s && x.start() <= e) {
                let d = shift + if up { 0 } else { text.len() + 1 };
                sels.push(Sel::new(sel.anchor + d, sel.head + d));
            }
            shift += text.len() + 1;
        }
        self.apply(edits, Some(sels), EditKind::Other);
    }

    /// Ctrl+Shift+K: delete the selected lines.
    pub fn delete_lines(&mut self) {
        let n = self.line_count();
        let edits = line_blocks(self)
            .into_iter()
            .map(|(a, b)| if b + 1 < n { TextEdit::new(self.line_start(a), self.line_start(b + 1), "") } else { TextEdit::new(self.line_end(a.max(1) - 1).min(self.line_start(a)), self.len(), "") })
            .collect();
        self.apply(edits, None, EditKind::Other);
    }

    /// Ctrl+Alt+Up/Down: a new caret on the line above or below the
    /// primary one, at the same x.
    pub fn add_caret_vertical(&mut self, rows: isize, m: &mut dyn Metrics) {
        let s = if rows < 0 { self.sels[0] } else { self.sels[self.sels.len() - 1] };
        let (to, goal) = self.vertical(&s, rows, m);
        if self.pos(to).line == self.pos(s.head).line {
            return;
        }
        self.add_sel(Sel { anchor: to, head: to, goal });
    }

    /// Alt+drag: one selection per line from `from` to `to`, between the
    /// two x positions (lines too short get a caret at their end, or none
    /// when the whole column is past them).
    pub fn column_select(&mut self, from: (usize, f32), to: (usize, f32), m: &mut dyn Metrics) {
        let (l0, l1) = (from.0.min(to.0), from.0.max(to.0));
        let mut v = Vec::new();
        for l in l0..=l1.min(self.line_count().saturating_sub(1)) {
            if self.folds.is_hidden(l) {
                continue;
            }
            let t = self.line(l);
            let (a, b) = (m.col(l, t, from.1), m.col(l, t, to.1));
            let s = self.line_start(l);
            if a == b && a == t.len() && m.x(l, t, t.len()) < from.1.min(to.1) - 1.0 && l != from.0 {
                continue;
            }
            v.push(Sel::new(s + a, s + b));
        }
        if v.is_empty() {
            return;
        }
        let p = if to.0 >= from.0 { v.len() - 1 } else { 0 };
        self.seal();
        self.set_sels(v, p);
    }

    /// The bracket next to `i` (after it, else before it) and its partner:
    /// (bracket offset, partner offset). Brackets in strings and comments
    /// do not count; the search looks at most 2000 lines away.
    pub fn matching_bracket(&mut self, i: usize) -> Option<(usize, usize)> {
        let brackets = self.grammar().map(|g| g.brackets.clone()).unwrap_or_else(|| vec![('(', ')'), ('[', ']'), ('{', '}')]);
        let mut toks = Vec::new();
        let p = self.pos(i);
        self.tokens_of(p.line, &mut toks);
        let skip = |toks: &[Token], col: usize| {
            let k = toks.partition_point(|t| t.end as usize <= col);
            toks.get(k).is_some_and(|t| matches!(t.kind, Kind::String | Kind::Comment | Kind::Escape))
        };
        let line = self.line(p.line).to_string();
        let mut at = None;
        for col in [Some(p.col), p.col.checked_sub(1)].into_iter().flatten() {
            if let Some(c) = line.get(col..).and_then(|rest| rest.chars().next())
                && brackets.iter().any(|b| (b.0 == c || b.1 == c) && b.0 != b.1)
                && !skip(&toks, col)
            {
                at = Some((col, c));
                break;
            }
        }
        let (col, c) = at?;
        let &(open, close) = brackets.iter().find(|b| b.0 == c || b.1 == c)?;
        let forward = c == open;
        let mut depth = 0isize;
        let n = self.line_count();
        let mut l = p.line;
        loop {
            let text = self.line(l).to_string();
            if l != p.line {
                self.tokens_of(l, &mut toks);
            }
            let chars: Vec<(usize, char)> = text.char_indices().collect();
            let range: Box<dyn Iterator<Item = &(usize, char)>> = if forward { Box::new(chars.iter()) } else { Box::new(chars.iter().rev()) };
            for &(k, ch) in range {
                if l == p.line && ((forward && k < col) || (!forward && k > col)) {
                    continue;
                }
                if ch != open && ch != close || skip(&toks, k) {
                    continue;
                }
                depth += if (ch == open) == forward { 1 } else { -1 };
                if depth == 0 {
                    let s = self.line_start(p.line) + col;
                    return Some((s, self.line_start(l) + k));
                }
            }
            if (forward && l + 1 >= n) || (!forward && l == 0) || l.abs_diff(p.line) > 2000 {
                return None;
            }
            l = if forward { l + 1 } else { l - 1 };
        }
    }

    /// The tokens of line `l` (empty for plain text).
    pub fn tokens_of(&mut self, l: usize, out: &mut Vec<Token>) -> bool {
        out.clear();
        let text = self.buf.paragraph(l).map_or("", |(_, p)| p.text.as_str());
        match &mut self.hl {
            Some(h) => h.tokens(l, text, out),
            None => true,
        }
    }

    /// The selection as positions (for the API).
    pub fn sel_positions(&self) -> Vec<(Pos, Pos)> {
        self.sels.iter().map(|s| (self.pos(s.anchor), self.pos(s.head))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::Mono;
    use super::*;

    fn rust(text: &str) -> Doc {
        let mut d = Doc::new(text);
        d.set_grammar(rf_syntax::grammar("rust"));
        d
    }

    fn carets(d: &Doc) -> Vec<usize> {
        d.sels.iter().map(|s| s.head).collect()
    }

    #[test]
    fn pairs_and_step_over() {
        let mut d = rust("");
        d.type_text("f");
        d.type_text("(");
        assert_eq!((d.text().as_str(), carets(&d)), ("f()", vec![2]));
        d.type_text("x");
        d.type_text(")");
        assert_eq!((d.text().as_str(), carets(&d)), ("f(x)", vec![4]));
        // a selection is wrapped
        d.select(2, 3);
        d.type_text("[");
        assert_eq!(d.text(), "f([x])");
        assert_eq!(d.sels[0], Sel::new(3, 4));
        // Backspace between a pair takes both
        let mut d = rust("");
        d.type_text("\"");
        assert_eq!(d.text(), "\"\"");
        d.backspace(false);
        assert_eq!(d.text(), "");
        // no pair before a word
        let mut d = rust("x");
        d.select(0, 0);
        d.type_text("(");
        assert_eq!(d.text(), "(x");
    }

    #[test]
    fn enter_indents() {
        let mut d = rust("fn a() {}");
        d.select(8, 8);
        d.type_text("\n");
        assert_eq!(d.text(), "fn a() {\n    \n}");
        assert_eq!(carets(&d), vec![13]);
        d.type_text("x;");
        d.type_text("\n");
        assert_eq!(d.text(), "fn a() {\n    x;\n    \n}");
        // Backspace in the indent goes back one indent stop
        d.backspace(false);
        assert_eq!(d.text(), "fn a() {\n    x;\n\n}");
    }

    #[test]
    fn multi_caret_typing_delete_copy_paste() {
        let mut d = rust("a\nb\nc");
        d.set_sels(vec![Sel::caret(1), Sel::caret(3), Sel::caret(5)], 0);
        d.type_text("1");
        d.type_text("2");
        assert_eq!(d.text(), "a12\nb12\nc12");
        d.backspace(false);
        assert_eq!(d.text(), "a1\nb1\nc1");
        // one step for the typing and the delete each
        d.undo();
        assert_eq!(d.text(), "a12\nb12\nc12");
        d.undo();
        assert_eq!(d.text(), "a\nb\nc");
        // copy with empty carets copies their lines; paste spreads lines over carets
        assert_eq!(d.copy_text(), "a\nb\nc\n");
        d.paste("X\nY\nZ");
        assert_eq!(d.text(), "aX\nbY\ncZ");
        d.select(0, 0);
        d.paste("p\nq");
        assert_eq!(d.text(), "p\nqaX\nbY\ncZ");
    }

    #[test]
    fn indent_comment_move_duplicate() {
        let mut d = rust("a\nb\nc");
        d.select(0, 3);
        d.tab();
        assert_eq!(d.text(), "    a\n    b\nc");
        d.indent_lines(true);
        assert_eq!(d.text(), "a\nb\nc");
        d.toggle_comment();
        assert_eq!(d.text(), "// a\n// b\nc");
        d.toggle_comment();
        assert_eq!(d.text(), "a\nb\nc");
        d.select(0, 0);
        d.move_lines(false);
        assert_eq!(d.text(), "b\na\nc");
        assert_eq!(carets(&d), vec![2]);
        d.move_lines(true);
        assert_eq!(d.text(), "a\nb\nc");
        d.duplicate_lines();
        assert_eq!(d.text(), "a\na\nb\nc");
        assert_eq!(carets(&d), vec![2]);
        d.delete_lines();
        assert_eq!(d.text(), "a\nb\nc");
        // Shift+Alt+Up: the copy goes below, the caret stays on the upper line
        d.select(3, 3);
        d.duplicate_lines_up();
        assert_eq!(d.text(), "a\nb\nb\nc");
        assert_eq!(carets(&d), vec![3]);
        d.undo();
        assert_eq!(d.text(), "a\nb\nc");
        // a block comment for CSS
        let mut c = Doc::new("a { color: red }");
        c.set_grammar(rf_syntax::grammar("css"));
        c.toggle_comment();
        assert_eq!(c.text(), "/* a { color: red } */");
        c.toggle_comment();
        assert_eq!(c.text(), "a { color: red }");
    }

    #[test]
    fn columns_and_brackets() {
        let mut d = rust("abcd\nab\nabcdef");
        let mut m = Mono { advance: 10.0 };
        d.column_select((0, 10.0), (2, 30.0), &mut m);
        assert_eq!(d.sels, vec![Sel::new(1, 3), Sel::new(6, 7), Sel::new(9, 11)]);
        d.type_text("X");
        assert_eq!(d.text(), "aXd\naX\naXdef");
        d.select(0, 0);
        d.add_caret_vertical(1, &mut m);
        assert_eq!(d.sels.len(), 2);
        let mut d = rust("f(a, \")\", [b])\n{\n  x\n}");
        assert_eq!(d.matching_bracket(1), Some((1, 13)));
        assert_eq!(d.matching_bracket(14), Some((13, 1)));
        assert_eq!(d.matching_bracket(15), Some((15, 21)));
    }
}
