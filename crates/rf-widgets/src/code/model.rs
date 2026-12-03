//! The editor's document without any drawing: the text, the carets and
//! selections, edits, undo, highlighting and everything tied to places in
//! the text (diagnostics, markers, folds, semantic tokens, find matches).
//!
//! Every change of the text goes through [`Doc::replace_many`]: it edits
//! the buffer from the last range to the first, tells the highlighter which
//! lines changed, moves every anchored range, and records a change event.
//! So an edit costs about its own size, also in a million lines.

use super::fold::Folds;
use super::find::Find;
use renderfi::TextBuffer;
use renderfi::rf_text::{Change, RichText, words};
use rf_syntax::{Grammar, Highlighter, Kind};
use std::sync::Arc;

/// A place in the text: line (from 0) and byte column in that line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }
}

/// A selection: from `anchor` to `head` (the caret), byte offsets. Empty
/// when they are equal.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
    /// The x the caret keeps while it moves up and down (None: where it is).
    pub goal: Option<f32>,
}

impl Sel {
    pub fn caret(at: usize) -> Sel {
        Sel { anchor: at, head: at, goal: None }
    }

    pub fn new(anchor: usize, head: usize) -> Sel {
        Sel { anchor, head, goal: None }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// How bad a diagnostic is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    #[default]
    Error,
    Warning,
    Info,
    Hint,
}

impl Severity {
    pub(crate) fn css_var(self) -> &'static str {
        match self {
            Severity::Error => "--rf-code-error",
            Severity::Warning => "--rf-code-warning",
            Severity::Info => "--rf-code-info",
            Severity::Hint => "--rf-code-hint",
        }
    }
}

/// A problem in the text, from the app (a compiler, a linter, a language
/// server). Drawn as a squiggly line; its message shows on hover.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diagnostic {
    pub start: Pos,
    pub end: Pos,
    pub severity: Severity,
    pub message: String,
    /// Who found it (`rustc`, `eslint`), shown before the message. May be empty.
    pub source: String,
}

/// What a gutter marker shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkerKind {
    /// A red dot.
    Breakpoint,
    /// A hollow dot.
    BreakpointDisabled,
    /// A bookmark (a small flag).
    Bookmark,
    /// A line added since the last commit (a green bar).
    Added,
    /// A changed line (a blue bar).
    Modified,
    /// Lines were deleted after this line (a red wedge).
    Deleted,
    /// The line where a debugger stopped (an arrow and a line color).
    Current,
}

/// A marker in the gutter, set by the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Marker {
    pub line: usize,
    pub kind: MarkerKind,
}

/// A label shown inside the text (a type hint, a parameter name). Kept
/// and moved with edits; not drawn yet (the API has room for it).
#[derive(Clone, Debug, PartialEq)]
pub struct InlayHint {
    pub at: Pos,
    pub label: String,
}

/// A range colored by a language server (it wins over the tokenizer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticToken {
    pub start: Pos,
    pub end: Pos,
    pub kind: Kind,
}

/// One change of the text, as a language server wants it: the range it
/// replaced, in the text before the change, and the new text. A group of
/// changes (all carets) comes in the order they were applied, so applying
/// them one after the other gives the new text.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeEvent {
    /// Byte range replaced, in the text before this change.
    pub offset: usize,
    pub removed: usize,
    pub start: Pos,
    pub end: Pos,
    /// The same columns in UTF-16 code units (LSP's columns).
    pub start_utf16: usize,
    pub end_utf16: usize,
    pub text: String,
}

/// An edit given as a byte range and the text that replaces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl TextEdit {
    pub fn new(start: usize, end: usize, text: impl Into<String>) -> TextEdit {
        TextEdit { start, end, text: text.into() }
    }
}

/// How an edit joins the undo history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Typed characters at the same carets merge into one step.
    Typing,
    /// Backspace and Delete runs merge too.
    Delete,
    /// A value that a drag or the color picker changes again and again:
    /// the changes of one drag merge.
    Live,
    /// Anything else is a step of its own.
    Other,
}

/// One replaced range of a group, in both texts.
#[derive(Clone, Debug)]
struct Rec {
    /// Start in the text before the group and after it.
    old: usize,
    new: usize,
    removed: String,
    inserted: String,
}

/// One undo step: groups of edits done one after the other (merged typing
/// runs have several), and the carets before and after.
#[derive(Clone, Debug)]
struct Step {
    groups: Vec<Vec<Rec>>,
    before: Vec<Sel>,
    after: Vec<Sel>,
    kind: EditKind,
}

/// Most undo steps kept.
const UNDO_LIMIT: usize = 1000;
/// More change events than this (nobody takes them) are dropped for one
/// [`super::CodeEvent::Resync`].
const EVENT_LIMIT: usize = 10_000;
/// A group with more edits than this is reported as one change that
/// covers all of them.
const GROUP_EVENT_LIMIT: usize = 256;

/// What an edit did, to move things anchored in the text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditMap {
    pub start: Pos,
    pub old_end: Pos,
    pub new_end: Pos,
}

impl EditMap {
    /// Where `p` is after the edit. A place inside the replaced range goes
    /// to its start (or its new end with `to_end`).
    pub fn map(&self, p: Pos, to_end: bool) -> Pos {
        if p < self.start || (p == self.start && !to_end && self.start != self.old_end) {
            p
        } else if p >= self.old_end {
            if p.line == self.old_end.line {
                Pos::new(self.new_end.line, self.new_end.col + (p.col - self.old_end.col))
            } else {
                Pos::new(p.line + self.new_end.line - self.old_end.line, p.col)
            }
        } else if to_end {
            self.new_end
        } else {
            self.start
        }
    }

    /// The line `l` (a whole-line anchor such as a marker) after the edit:
    /// its start moves like a place (text inserted before it pushes it
    /// down; a removed line goes to the edit's first line).
    pub fn map_line(&self, l: usize) -> usize {
        self.map(Pos::new(l, 0), false).line
    }
}

/// Columns in UTF-16 code units of byte column `col` in `line`.
pub fn utf16_col(line: &str, col: usize) -> usize {
    let col = line.floor_char_boundary(col);
    // ASCII is one unit per byte: count only the rest
    line[..col].chars().map(char::len_utf16).sum()
}

/// The byte column of UTF-16 column `u` in `line` (clamped to the line,
/// and to a character start).
pub fn col_from_utf16(line: &str, u: usize) -> usize {
    let mut n = 0;
    for (i, c) in line.char_indices() {
        if n >= u {
            return i;
        }
        n += c.len_utf16();
    }
    line.len()
}

/// x positions of columns, for moves up and down and column selections.
/// The view measures the laid-out text; tests use [`Mono`].
pub trait Metrics {
    /// The x of byte column `col` of line `line` (whose text is `text`).
    fn x(&mut self, line: usize, text: &str, col: usize) -> f32;
    /// The byte column nearest to `x` in line `line`.
    fn col(&mut self, line: usize, text: &str, x: f32) -> usize;
}

/// Every character is `advance` wide, a tab four of them (as the text
/// layout draws it).
pub struct Mono {
    pub advance: f32,
}

impl Metrics for Mono {
    fn x(&mut self, _line: usize, text: &str, col: usize) -> f32 {
        text[..text.floor_char_boundary(col)].chars().map(|c| if c == '\t' { 4.0 } else { 1.0 }).sum::<f32>() * self.advance
    }

    fn col(&mut self, _line: usize, text: &str, x: f32) -> usize {
        let mut at = 0.0;
        for (i, c) in text.char_indices() {
            let w = if c == '\t' { 4.0 } else { 1.0 } * self.advance;
            if x < at + w / 2.0 {
                return i;
            }
            at += w;
        }
        text.len()
    }
}

/// The document of one editor.
pub struct Doc {
    pub buf: TextBuffer,
    /// The selections, sorted and not overlapping. Never empty.
    pub sels: Vec<Sel>,
    /// The main one (the last added): Ctrl+D searches from it, the view
    /// follows it.
    pub primary: usize,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The carets moved since the last edit: the next edit starts a step.
    sealed: bool,
    pub hl: Option<Highlighter>,
    pub folds: Folds,
    pub diagnostics: Vec<Diagnostic>,
    pub markers: Vec<Marker>,
    pub semantic: Vec<SemanticToken>,
    pub hints: Vec<InlayHint>,
    pub find: Option<Find>,
    /// Change events not taken yet.
    pub changes: Vec<ChangeEvent>,
    /// Too many change events were dropped: the app should read the whole text.
    pub resync: bool,
    /// Lines changed since the view last looked (`take_line_changes`).
    line_changes: Option<Change>,
    /// Grows with every change of the text.
    pub version: u64,
    /// Spaces per indent level (Tab inserts them when `use_tabs` is off).
    pub tab_size: usize,
    pub use_tabs: bool,
    pub read_only: bool,
    /// The selection changed (for the `on-cursor` action).
    pub cursor_moved: bool,
}

impl Default for Doc {
    fn default() -> Doc {
        Doc::new("")
    }
}

/// `text` with `\r\n` and lone `\r` turned into `\n`.
pub(crate) fn normalize(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('\r') { std::borrow::Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n")) } else { std::borrow::Cow::Borrowed(text) }
}

impl Doc {
    /// For memory reports: about the bytes of the text, the undo history,
    /// the selections and what the language services gave.
    pub fn heap_bytes(&self) -> usize {
        use renderfi::mem::vec_bytes;
        let step = |s: &Step| {
            size_of::<Step>() + vec_bytes(&s.before) + vec_bytes(&s.after) + s.groups.iter().map(|g| vec_bytes(g) + g.iter().map(|r| r.removed.capacity() + r.inserted.capacity()).sum::<usize>()).sum::<usize>()
        };
        self.buf.len()
            + self.undo.iter().chain(&self.redo).map(step).sum::<usize>()
            + vec_bytes(&self.sels)
            + vec_bytes(&self.diagnostics)
            + vec_bytes(&self.markers)
            + vec_bytes(&self.semantic)
            + vec_bytes(&self.hints)
            + vec_bytes(&self.changes)
    }

    pub fn new(text: &str) -> Doc {
        let buf = TextBuffer::new(&normalize(text));
        Doc {
            buf,
            sels: vec![Sel::caret(0)],
            primary: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            sealed: true,
            hl: None,
            folds: Folds::default(),
            diagnostics: Vec::new(),
            markers: Vec::new(),
            semantic: Vec::new(),
            hints: Vec::new(),
            find: None,
            changes: Vec::new(),
            resync: false,
            line_changes: None,
            version: 0,
            tab_size: 4,
            use_tabs: false,
            read_only: false,
            cursor_moved: false,
        }
    }

    // ---- reading ---------------------------------------------------------

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.buf.paragraph_count()
    }

    /// Line `i` without its `\n` ("" past the end).
    pub fn line(&self, i: usize) -> &str {
        self.buf.paragraph(i).map_or("", |(_, p)| p.text.as_str())
    }

    /// The byte offset where line `i` starts (the text end past the last line).
    pub fn line_start(&self, i: usize) -> usize {
        self.buf.paragraph(i).map_or(self.len(), |(s, _)| s)
    }

    pub fn line_end(&self, i: usize) -> usize {
        self.buf.paragraph(i).map_or(self.len(), |(s, p)| s + p.text.len())
    }

    pub fn text(&self) -> String {
        self.buf.text()
    }

    /// The text from `a` to `b` (byte offsets, fitted to the text: see [`Doc::fit`]).
    pub fn slice(&self, a: usize, b: usize) -> String {
        let a = self.fit(a);
        self.buf.slice(a, self.fit(b).max(a))
    }

    /// Line and column of a byte offset. An offset past the end is the
    /// end; one inside a character is the start of that character.
    pub fn pos(&self, offset: usize) -> Pos {
        let offset = offset.min(self.len());
        let line = self.buf.paragraph_of(offset);
        Pos::new(line, self.line(line).floor_char_boundary(offset - self.line_start(line)))
    }

    /// A byte offset from outside (the app, a language server, an answer
    /// that comes late) as an offset of this text: not past the end and
    /// not inside a character.
    pub fn fit(&self, offset: usize) -> usize {
        let p = self.pos(offset);
        self.line_start(p.line) + p.col
    }

    /// The byte offset of a place (clamped to the line and the text).
    pub fn offset(&self, p: Pos) -> usize {
        if p.line >= self.line_count() {
            return self.len();
        }
        let text = self.line(p.line);
        let mut col = p.col.min(text.len());
        while !text.is_char_boundary(col) {
            col -= 1;
        }
        self.line_start(p.line) + col
    }

    /// A place with a UTF-16 column (LSP's), as a byte offset.
    pub fn offset_utf16(&self, line: usize, col16: usize) -> usize {
        self.line_start(line) + col_from_utf16(self.line(line), col16)
    }

    /// The UTF-16 column of a byte offset: (line, column).
    pub fn pos_utf16(&self, offset: usize) -> (usize, usize) {
        let p = self.pos(offset);
        (p.line, utf16_col(self.line(p.line), p.col))
    }

    /// `i` moved back to the start of the character (grapheme) it is in.
    pub fn snap(&self, i: usize) -> usize {
        let p = self.pos(i);
        self.line_start(p.line) + renderfi::rf_text::grapheme::floor_boundary(self.line(p.line), p.col)
    }

    pub fn primary_sel(&self) -> Sel {
        self.sels[self.primary.min(self.sels.len() - 1)]
    }

    /// The lines changed since the last call (for the view's caches).
    pub(crate) fn take_line_changes(&mut self) -> Option<Change> {
        self.line_changes.take()
    }

    // ---- the text -------------------------------------------------------

    /// A new text: undo, folds, diagnostics and markers start over.
    pub fn set_text(&mut self, text: &str) {
        let text = normalize(text);
        let old_lines = self.line_count();
        self.buf = TextBuffer::new(&text);
        self.sels = vec![Sel::caret(0)];
        self.primary = 0;
        self.undo.clear();
        self.redo.clear();
        self.sealed = true;
        if let Some(h) = &mut self.hl {
            h.reset(self.buf.paragraph_count());
        }
        self.folds = Folds::default();
        self.diagnostics.clear();
        self.markers.clear();
        self.semantic.clear();
        self.hints.clear();
        if let Some(f) = &mut self.find {
            f.matches.clear();
            f.stale = true;
        }
        self.changes.clear();
        self.resync = true;
        self.line_changes = Some(self.line_changes.map_or(Change { first: 0, removed: old_lines, inserted: self.line_count() }, |c| c.then(Change { first: 0, removed: old_lines, inserted: self.line_count() })));
        self.version += 1;
        self.cursor_moved = true;
    }

    /// Color the text with `grammar` (None: plain text).
    pub fn set_grammar(&mut self, grammar: Option<Arc<Grammar>>) {
        self.hl = grammar.map(|g| Highlighter::new(g, self.line_count()));
        let n = self.line_count();
        self.line_changes = Some(Change { first: 0, removed: n, inserted: n });
    }

    pub fn grammar(&self) -> Option<&Arc<Grammar>> {
        self.hl.as_ref().map(|h| h.grammar())
    }

    /// Replace byte ranges (sorted, not overlapping, in the current text)
    /// with new text. Returns the record for undo. Everything anchored in
    /// the text moves along.
    fn replace_many(&mut self, edits: &[TextEdit]) -> Vec<Rec> {
        debug_assert!(edits.windows(2).all(|w| w[0].end <= w[1].start), "edits must be sorted and apart");
        let mut recs = Vec::with_capacity(edits.len());
        let mut delta = 0isize;
        for e in edits {
            let removed = self.buf.slice(e.start, e.end);
            recs.push(Rec { old: e.start, new: (e.start as isize + delta) as usize, removed, inserted: e.text.clone() });
            delta += e.text.len() as isize - (e.end - e.start) as isize;
        }
        let many = recs.len() > GROUP_EVENT_LIMIT;
        let span = many.then(|| {
            let (a, b) = (recs[0].old, recs.last().map_or(0, |r| r.old + r.removed.len()));
            (a, b, self.pos(a), self.pos(b))
        });
        // from the last to the first: the earlier offsets stay right
        for r in recs.iter().rev() {
            self.replace_one(r.old, r.old + r.removed.len(), &r.inserted, !many);
        }
        if let Some((a, b, pa, pb)) = span {
            // one event for the whole span (its new text)
            let last = recs.last().unwrap();
            let new_end = last.new + last.inserted.len();
            let ev = ChangeEvent {
                offset: a,
                removed: b - a,
                start: pa,
                end: pb,
                start_utf16: 0,
                end_utf16: 0,
                text: self.buf.slice(a, new_end),
            };
            // (UTF-16 columns of the old text: the lines before the span did not change)
            let ev = ChangeEvent { start_utf16: utf16_col(self.line(pa.line), pa.col), end_utf16: pb.col, ..ev };
            self.push_change(ev);
        }
        self.version += 1;
        recs
    }

    fn push_change(&mut self, ev: ChangeEvent) {
        if self.changes.len() >= EVENT_LIMIT {
            self.changes.clear();
            self.resync = true;
        }
        if !self.resync {
            self.changes.push(ev);
        }
    }

    /// Replace `a..b` with `text` and move everything along.
    fn replace_one(&mut self, a: usize, b: usize, text: &str, event: bool) {
        let (start, old_end) = (self.pos(a), self.pos(b));
        let ev = event.then(|| {
            let (ls, le) = (self.line(start.line), self.line(old_end.line));
            (utf16_col(ls, start.col), utf16_col(le, old_end.col))
        });
        let ch = self.buf.replace(a, b, &RichText::plain(text));
        let new_end = self.pos(a + text.len());
        if let Some((su, eu)) = ev {
            self.push_change(ChangeEvent { offset: a, removed: b - a, start, end: old_end, start_utf16: su, end_utf16: eu, text: text.to_string() });
        }
        let m = EditMap { start, old_end, new_end };
        if let Some(h) = &mut self.hl {
            h.edit(ch.first, ch.removed, ch.inserted);
        }
        self.line_changes = Some(self.line_changes.map_or(ch, |c| c.then(ch)));
        self.folds.edit(&m);
        for d in &mut self.diagnostics {
            d.start = m.map(d.start, false);
            d.end = m.map(d.end, true);
        }
        self.semantic.retain_mut(|t| {
            t.start = m.map(t.start, false);
            t.end = m.map(t.end, true);
            t.start < t.end
        });
        for h in &mut self.hints {
            h.at = m.map(h.at, false);
        }
        for mk in &mut self.markers {
            mk.line = m.map_line(mk.line);
        }
        if let Some(f) = &mut self.find {
            f.edit(&m);
        }
    }

    /// Apply edits as one undo step and put the carets at `after` (None:
    /// each caret moves with the text: one inside an edited range goes to
    /// the end of its new text).
    pub fn apply(&mut self, mut edits: Vec<TextEdit>, after: Option<Vec<Sel>>, kind: EditKind) -> bool {
        if self.read_only {
            return false;
        }
        edits.sort_by_key(|e| (e.start, e.end));
        edits.dedup_by(|b, a| a.start == b.start && a.end == b.end && a.text == b.text);
        // overlapping edits: keep the first of each overlap
        let mut kept: Vec<TextEdit> = Vec::with_capacity(edits.len());
        for e in edits {
            let start = self.fit(e.start);
            let e = TextEdit { start, end: self.fit(e.end).max(start), text: normalize(&e.text).into_owned() };
            if kept.last().is_none_or(|l| l.end <= e.start) {
                kept.push(e);
            }
        }
        kept.retain(|e| e.start != e.end || !e.text.is_empty());
        if kept.is_empty() {
            if let Some(a) = after {
                self.set_sels(a, self.primary);
            }
            return false;
        }
        let before = self.sels.clone();
        let recs = self.replace_many(&kept);
        let sels = match after {
            Some(s) => s,
            None => self.sels.iter().map(|s| Sel { anchor: map_offset(s.anchor, &recs), head: map_offset(s.head, &recs), goal: None }).collect(),
        };
        let primary = self.primary;
        self.set_sels(sels, primary);
        self.record(recs, before, kind);
        true
    }

    fn record(&mut self, recs: Vec<Rec>, before: Vec<Sel>, kind: EditKind) {
        self.redo.clear();
        let after = self.sels.clone();
        if let Some(last) = self.undo.last_mut()
            && !self.sealed
            && kind != EditKind::Other
            && last.kind == kind
            && last.after.len() == before.len()
        {
            last.groups.push(recs);
            last.after = after;
        } else {
            self.undo.push(Step { groups: vec![recs], before, after, kind });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.sealed = kind == EditKind::Other;
    }

    /// Start a new undo step at the next edit (the carets moved).
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Undo the last step (all carets of it at once).
    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else { return false };
        for g in step.groups.iter().rev() {
            // the new text of each edit goes back to the old one
            let edits: Vec<TextEdit> = g.iter().map(|r| TextEdit::new(r.new, r.new + r.inserted.len(), r.removed.clone())).collect();
            self.replace_many(&edits);
        }
        self.set_sels(step.before.clone(), usize::MAX);
        self.redo.push(step);
        self.sealed = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else { return false };
        for g in &step.groups {
            let edits: Vec<TextEdit> = g.iter().map(|r| TextEdit::new(r.old, r.old + r.removed.len(), r.inserted.clone())).collect();
            self.replace_many(&edits);
        }
        self.set_sels(step.after.clone(), usize::MAX);
        self.undo.push(step);
        self.sealed = true;
        true
    }

    // ---- selections -------------------------------------------------------

    /// Set the selections: sorted, overlapping ones merged, clamped to the
    /// text. `primary` is the index of the main one in `sels` (usize::MAX:
    /// the last).
    pub fn set_sels(&mut self, sels: Vec<Sel>, primary: usize) {
        let primary = primary.min(sels.len().saturating_sub(1));
        let mut v: Vec<(Sel, bool)> = sels.into_iter().enumerate().map(|(i, s)| (Sel { anchor: self.fit(s.anchor), head: self.fit(s.head), goal: s.goal }, i == primary)).collect();
        if v.is_empty() {
            v.push((Sel::caret(0), true));
        }
        v.sort_by_key(|(s, _)| (s.start(), s.end()));
        let mut out: Vec<(Sel, bool)> = Vec::with_capacity(v.len());
        for (s, p) in v {
            match out.last_mut() {
                // overlapping, two at one place, or a caret at the end of a selection: merge
                Some((l, lp)) if s.start() < l.end() || s.start() == l.start() || (s.is_empty() && s.start() == l.end()) => {
                    let (a, b) = (l.start().min(s.start()), l.end().max(s.end()));
                    let forward = l.head >= l.anchor;
                    *l = if forward { Sel::new(a, b) } else { Sel::new(b, a) };
                    *lp |= p;
                }
                _ => out.push((s, p)),
            }
        }
        let old_heads: Vec<usize> = self.sels.iter().map(|s| s.head).collect();
        self.primary = out.iter().position(|(_, p)| *p).unwrap_or(out.len() - 1);
        self.sels = out.into_iter().map(|(s, _)| s).collect();
        if old_heads.len() != self.sels.len() || old_heads.iter().zip(&self.sels).any(|(h, s)| *h != s.head) {
            self.cursor_moved = true;
        }
    }

    /// One caret (or selection) only.
    pub fn select(&mut self, anchor: usize, head: usize) {
        self.seal();
        self.set_sels(vec![Sel::new(anchor, head)], 0);
    }

    /// Add a selection; it becomes the primary one.
    pub fn add_sel(&mut self, s: Sel) {
        self.seal();
        let mut v = self.sels.clone();
        v.push(s);
        let n = v.len() - 1;
        self.set_sels(v, n);
    }

    /// The selected text of every selection, joined by line breaks. An
    /// empty selection copies its whole line (with its line break).
    pub fn copy_text(&self) -> String {
        if self.sels.iter().all(Sel::is_empty) {
            let mut out = String::new();
            let mut last_line = usize::MAX;
            for s in &self.sels {
                let l = self.pos(s.head).line;
                if l != last_line {
                    out.push_str(self.line(l));
                    out.push('\n');
                    last_line = l;
                }
            }
            return out;
        }
        let parts: Vec<String> = self.sels.iter().filter(|s| !s.is_empty()).map(|s| self.slice(s.start(), s.end())).collect();
        parts.join("\n")
    }

    // ---- caret moves (no text change) ---------------------------------------

    /// Move every caret with `f` (from its head); `extend` keeps the anchors.
    pub fn move_carets(&mut self, extend: bool, mut f: impl FnMut(&Doc, &Sel) -> (usize, Option<f32>)) {
        self.seal();
        let v: Vec<Sel> = self
            .sels
            .iter()
            .map(|s| {
                let (h, goal) = f(self, s);
                Sel { anchor: if extend { s.anchor } else { h }, head: h, goal }
            })
            .collect();
        let p = self.primary;
        self.set_sels(v, p);
    }

    /// The offset one character left of `i` (to the end of the previous line at a line start).
    pub fn left_of(&self, i: usize) -> usize {
        let p = self.pos(i);
        if p.col == 0 {
            return i.saturating_sub(1);
        }
        self.line_start(p.line) + words::prev(self.line(p.line), p.col)
    }

    pub fn right_of(&self, i: usize) -> usize {
        let p = self.pos(i);
        let t = self.line(p.line);
        if p.col >= t.len() {
            return (i + 1).min(self.len());
        }
        self.line_start(p.line) + words::next(t, p.col)
    }

    pub fn word_left(&self, i: usize) -> usize {
        let p = self.pos(i);
        if p.col == 0 {
            return i.saturating_sub(1);
        }
        self.line_start(p.line) + words::prev_word(self.line(p.line), p.col)
    }

    pub fn word_right(&self, i: usize) -> usize {
        let p = self.pos(i);
        let t = self.line(p.line);
        if p.col >= t.len() {
            return (i + 1).min(self.len());
        }
        self.line_start(p.line) + words::next_word(t, p.col)
    }

    /// The word at `i` (for a double click and Ctrl+D).
    pub fn word_at(&self, i: usize) -> (usize, usize) {
        let p = self.pos(i);
        let s = self.line_start(p.line);
        let (a, b) = words::word_at(self.line(p.line), p.col);
        (s + a, s + b)
    }

    /// Home: to the first character that is not a space, or to the line
    /// start when already there.
    pub fn home_of(&self, i: usize) -> usize {
        let p = self.pos(i);
        let t = self.line(p.line);
        let indent = t.len() - t.trim_start_matches([' ', '\t']).len();
        self.line_start(p.line) + if p.col == indent { 0 } else { indent }
    }

    /// The caret one visible line up or down (`dir` -1 or 1) at x `goal`,
    /// over folded lines: (offset, goal).
    pub fn vertical(&self, s: &Sel, rows: isize, m: &mut dyn Metrics) -> (usize, Option<f32>) {
        let p = self.pos(s.head);
        let goal = s.goal.unwrap_or_else(|| m.x(p.line, self.line(p.line), p.col));
        let row = self.folds.row_of(p.line) as isize;
        let max_row = self.folds.row_count(self.line_count()) as isize - 1;
        let target = row + rows;
        if target < 0 {
            return (0, Some(goal));
        }
        if target > max_row {
            return (self.len(), Some(goal));
        }
        let line = self.folds.line_of(target as usize);
        let col = m.col(line, self.line(line), goal);
        (self.line_start(line) + col, Some(goal))
    }
}

/// Where offset `i` is after the edits of `recs`: a place inside an edited
/// range goes to the end of its new text.
fn map_offset(i: usize, recs: &[Rec]) -> usize {
    // the last edit that starts at or before i
    let k = recs.partition_point(|r| r.old <= i);
    if k == 0 {
        return i;
    }
    let r = &recs[k - 1];
    let end = r.old + r.removed.len();
    if i < end || (i == end && r.removed.is_empty()) || i == r.old {
        r.new + r.inserted.len()
    } else {
        (i as isize + (r.new as isize + r.inserted.len() as isize - end as isize)) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_move_carets_and_undo_as_one_step() {
        let mut d = Doc::new("one\ntwo\nthree");
        d.set_sels(vec![Sel::caret(0), Sel::caret(4), Sel::caret(8)], 2);
        let edits = d.sels.iter().map(|s| TextEdit::new(s.head, s.head, "> ")).collect();
        d.apply(edits, None, EditKind::Typing);
        assert_eq!(d.text(), "> one\n> two\n> three");
        assert_eq!(d.sels.iter().map(|s| s.head).collect::<Vec<_>>(), vec![2, 8, 14]);
        assert_eq!(d.primary, 2);
        d.undo();
        assert_eq!(d.text(), "one\ntwo\nthree");
        assert_eq!(d.sels.iter().map(|s| s.head).collect::<Vec<_>>(), vec![0, 4, 8]);
        d.redo();
        assert_eq!(d.text(), "> one\n> two\n> three");
    }

    #[test]
    fn typing_runs_merge_and_a_caret_move_seals() {
        let mut d = Doc::new("");
        for c in ["a", "b", "c"] {
            let h = d.sels[0].head;
            d.apply(vec![TextEdit::new(h, h, c)], None, EditKind::Typing);
        }
        d.move_carets(false, |_, _| (0, None));
        d.apply(vec![TextEdit::new(0, 0, "X")], None, EditKind::Typing);
        assert_eq!(d.text(), "Xabc");
        d.undo();
        assert_eq!(d.text(), "abc");
        d.undo();
        assert_eq!(d.text(), "");
        assert!(!d.undo());
    }

    #[test]
    fn change_events_apply_in_order() {
        let mut d = Doc::new("aé\nb\nc");
        d.changes.clear();
        d.apply(vec![TextEdit::new(0, 1, "XX"), TextEdit::new(3, 6, "Y\nZ")], None, EditKind::Other);
        // applying the events one by one to the old text gives the new one
        let mut t = String::from("aé\nb\nc");
        for e in &d.changes {
            t.replace_range(e.offset..e.offset + e.removed, &e.text);
        }
        assert_eq!(t, d.text());
        // the last edit comes first; its columns are UTF-16 too
        let e = &d.changes[0];
        assert_eq!((e.start, e.end, e.start_utf16, e.text.as_str()), (Pos::new(0, 3), Pos::new(2, 0), 2, "Y\nZ"));
        assert_eq!(utf16_col("a😀b", 5), 3);
        assert_eq!(col_from_utf16("a😀b", 3), 5);
        assert_eq!(d.pos_utf16(d.offset_utf16(0, 3)), (0, 3));
    }

    #[test]
    fn anchors_follow_edits() {
        let mut d = Doc::new("fn a() {}\nlet x = 1;\nlet y = 2;");
        d.diagnostics.push(Diagnostic { start: Pos::new(1, 4), end: Pos::new(1, 5), ..Diagnostic::default() });
        d.markers.push(Marker { line: 2, kind: MarkerKind::Breakpoint });
        // a new line at the top moves both one line down
        d.apply(vec![TextEdit::new(0, 0, "// c\n")], None, EditKind::Other);
        assert_eq!((d.diagnostics[0].start, d.markers[0].line), (Pos::new(2, 4), 3));
        // typing before the diagnostic on its line moves its columns
        let at = d.offset(Pos::new(2, 0));
        d.apply(vec![TextEdit::new(at, at, "  ")], None, EditKind::Other);
        assert_eq!((d.diagnostics[0].start, d.diagnostics[0].end), (Pos::new(2, 6), Pos::new(2, 7)));
        // deleting the marker's line moves it to the line before
        let (a, b) = (d.line_end(2), d.line_end(3));
        d.apply(vec![TextEdit::new(a, b, "")], None, EditKind::Other);
        assert_eq!(d.markers[0].line, 2);
    }

    #[test]
    fn selections_merge() {
        let mut d = Doc::new("hello world");
        d.set_sels(vec![Sel::new(0, 5), Sel::new(3, 8), Sel::caret(10), Sel::caret(10)], 3);
        assert_eq!(d.sels, vec![Sel::new(0, 8), Sel::caret(10)]);
        assert_eq!(d.primary, 1);
        assert_eq!(d.copy_text(), "hello wo");
    }
}
