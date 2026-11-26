//! Text editing for `input` and `textarea` nodes: caret, selection, typing,
//! keys, mouse, undo.
//!
//! The text lives in the node's `text` property and every edit goes through
//! `Context::set`, like any other change. Positions are byte offsets, moved
//! by whole characters (a character and its combining marks move together,
//! as in rf-text). Moves by line use the field's laid-out text
//! (`NodeLayout::field`), so they follow wrapped lines. A one-line `input`
//! is a field with one line: the same code serves both.

use crate::input::{Action, DOUBLE_CLICK_TIME, DRAG_THRESHOLD, Key, Modifiers};
use crate::{NodeId, Ui, atoms};
use rf_core::{Atom, Value};
use rf_text::{TextBlock, grapheme};
use std::sync::Arc;

/// What a click selected: a double click a word, a triple click a line.
/// A drag that follows extends the selection by the same unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Unit {
    Char,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EditState {
    pub node: NodeId,
    /// Byte offset of the caret.
    pub caret: usize,
    /// Other end of the selection (== caret when nothing is selected).
    pub anchor: usize,
    /// A mouse drag is extending the selection.
    pub dragging: bool,
    /// The x the caret keeps while it moves up and down (None: where it is).
    pub goal_x: Option<f32>,
    /// The unit the last click selected, and what it selected.
    pub unit: Unit,
    pub unit_range: (usize, usize),
    /// Scroll the caret into view at the next frame.
    pub reveal: bool,
}

impl EditState {
    fn new(node: NodeId, caret: usize, anchor: usize) -> EditState {
        EditState { node, caret, anchor, dragging: false, goal_x: None, unit: Unit::Char, unit_range: (caret, caret), reveal: true }
    }

    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

/// How an edit joins the undo history: runs of typing (or of deleting)
/// at one place merge into one step.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Typing,
    Delete,
    Other,
}

/// One undo step: at `at`, `removed` was replaced by `inserted`.
struct Step {
    at: usize,
    removed: String,
    inserted: String,
    /// Caret and anchor before the edit (undo puts them back).
    before: (usize, usize),
    kind: Kind,
}

/// The undo history of one field.
#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The text after the last edit. When the field's text is another
    /// string, the app changed it: the history no longer fits and is dropped.
    text: Option<Arc<str>>,
    /// The caret moved since the last edit: the next edit starts a new step.
    sealed: bool,
}

/// Most undo steps kept per field.
const UNDO_LIMIT: usize = 500;

/// Start of the character before `i`. A character here is what a reader
/// sees as one: a grapheme cluster (a letter with its marks, an emoji
/// sequence like a family or a flag). The caret never stops inside one.
fn prev(text: &str, i: usize) -> usize {
    grapheme::prev_boundary(text, i)
}

/// End of the character at `i`.
fn next(text: &str, i: usize) -> usize {
    grapheme::next_boundary(text, i)
}

/// Word moves and double clicks see three kinds of characters: spaces,
/// word characters (letters, digits, `_`) and the rest (punctuation, emoji).
fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// The kind of the character before `i` (by its first code point: marks
/// and joiners count with their base).
fn class_before(text: &str, i: usize) -> Option<u8> {
    text[prev(text, i)..i].chars().next().map(class)
}

/// The kind of the character at `i`.
fn class_after(text: &str, i: usize) -> Option<u8> {
    text[i..].chars().next().map(class)
}

/// Ctrl+Left: back over spaces, then over one run of the same kind.
fn prev_word(text: &str, mut i: usize) -> usize {
    while class_before(text, i) == Some(0) {
        i = prev(text, i);
    }
    if let Some(k) = class_before(text, i) {
        while class_before(text, i) == Some(k) {
            i = prev(text, i);
        }
    }
    i
}

/// Ctrl+Right: over spaces, then to the end of the run of the same kind.
fn next_word(text: &str, mut i: usize) -> usize {
    while class_after(text, i) == Some(0) {
        i = next(text, i);
    }
    if let Some(k) = class_after(text, i) {
        while class_after(text, i) == Some(k) {
            i = next(text, i);
        }
    }
    i
}

/// The word (or run of spaces or punctuation) at `i`, for a double click.
/// Just after a word (on a space or at a line end) it is that word.
fn word_at(text: &str, i: usize) -> (usize, usize) {
    // a line break is no part of any run
    let kind = |c: Option<u8>, ch: Option<char>| c.filter(|_| ch != Some('\n'));
    let after = |i: usize| kind(class_after(text, i), text[i..].chars().next());
    let before = |i: usize| kind(class_before(text, i), text[..i].chars().next_back());
    let k = match (after(i), before(i)) {
        (Some(0) | None, Some(b)) if b != 0 => b,
        (Some(a), _) => a,
        (None, _) => return (i, i),
    };
    let (mut a, mut b) = (i, i);
    while before(a) == Some(k) {
        a = prev(text, a);
    }
    while after(b) == Some(k) {
        b = next(text, b);
    }
    (a, b)
}

/// The line (text between line breaks) at `i`, for a triple click.
fn line_at(text: &str, i: usize) -> (usize, usize) {
    let a = text[..i].rfind('\n').map_or(0, |k| k + 1);
    let b = text[i..].find('\n').map_or(text.len(), |k| i + k);
    (a, b)
}

/// `i` clamped to the text and moved back to the start of the character
/// (grapheme cluster) it is in.
fn snap(text: &str, i: usize) -> usize {
    grapheme::floor_boundary(text, i.min(text.len()))
}

impl Ui {
    /// A text field: an `input` or a `textarea`.
    pub(crate) fn is_input(&self, node: NodeId) -> bool {
        self.is_type(node, atoms::INPUT)
    }

    pub(crate) fn is_textarea(&self, node: NodeId) -> bool {
        self.is_type(node, atoms::TEXTAREA)
    }

    fn text_of(&self, node: NodeId) -> Arc<str> {
        match self.ctx.get_set(node, atoms::TEXT) {
            Some(Value::String(s)) => s.clone(),
            _ => Arc::from(""),
        }
    }

    /// The laid-out text of a field (None while it shows its placeholder).
    fn field_text(&self, node: NodeId) -> Option<Arc<TextBlock>> {
        self.frame.layout(node).filter(|l| !l.placeholder)?.field.clone()
    }

    /// The edit state, with the caret and the anchor put back inside the
    /// text. The app may set the `text` of the field being edited (clear it,
    /// shorten it); the old offsets then point past its end.
    fn fitted_edit(&self) -> Option<EditState> {
        let e = self.input.edit?;
        let text = self.text_of(e.node);
        let fit = |i: usize| snap(&text, i);
        let (caret, anchor) = (fit(e.caret), fit(e.anchor));
        if (caret, anchor) == (e.caret, e.anchor) {
            return Some(e);
        }
        Some(EditState { caret, anchor, goal_x: None, unit: Unit::Char, unit_range: (caret, caret), reveal: true, ..e })
    }

    /// Like [`Ui::fitted_edit`], and keeps the fixed state.
    fn edit_state(&mut self) -> Option<EditState> {
        let e = self.fitted_edit()?;
        self.input.edit = Some(e);
        Some(e)
    }

    /// Byte length of the IME composition shown in `node` (0: none).
    fn preedit_in(&self, node: NodeId) -> usize {
        match self.input.edit {
            Some(e) if e.node == node && !self.is_password(node) => self.input.preedit.len(),
            _ => 0,
        }
    }

    /// A text offset as an offset in the layout, which holds the IME
    /// composition at the caret.
    fn layout_offset(&self, e: &EditState, i: usize) -> usize {
        if self.is_password(e.node) {
            return crate::frame::mask_offset(&self.text_of(e.node), i);
        }
        if i > e.caret { i + self.preedit_in(e.node) } else { i }
    }

    /// Where the caret is drawn in the layout: after the IME composition.
    fn caret_offset(&self, e: &EditState) -> usize {
        if self.is_password(e.node) { self.layout_offset(e, e.caret) } else { e.caret + self.input.preedit.len() }
    }

    /// A field with `password` set: its layout holds one dot per character.
    pub(crate) fn is_password(&self, node: NodeId) -> bool {
        crate::frame::is_password(&self.ctx, node)
    }

    /// An offset in the layout as a text offset (see `layout_offset`).
    fn text_offset(&self, node: NodeId, i: usize, text: &str) -> usize {
        if self.is_password(node) {
            return crate::frame::unmask_offset(text, i);
        }
        let pre = self.preedit_in(node);
        let i = match self.input.edit {
            Some(e) if pre > 0 && i > e.caret => i.saturating_sub(pre).max(e.caret),
            _ => i,
        };
        snap(text, i)
    }

    /// Byte offset under a point, from the last layout.
    fn offset_at(&self, node: NodeId, x: f32, y: f32) -> usize {
        let (Some(l), Some(b)) = (self.frame.layout(node), self.field_text(node)) else { return 0 };
        let (sx, sy) = self.scroll_offset(node);
        let i = b.hit_test(x - l.content.x + sx, y - l.content.y + sy);
        self.text_offset(node, i, &self.text_of(node))
    }

    /// Lay out what changed before a move that needs the lines (the text
    /// may have changed since the last frame).
    fn fresh_layout(&mut self) {
        let (w, h) = self.viewport;
        if w > 0.0 && h > 0.0 {
            self.update(w, h);
        }
    }

    /// The caret moved without an edit: the next edit is a new undo step.
    fn seal_history(&mut self, node: NodeId) {
        if let Some(h) = self.input.history.get_mut(&node) {
            h.sealed = true;
        }
    }

    /// Pointer went down on `hit`: start editing a field, or stop editing.
    /// A second click selects a word, a third the line.
    pub(crate) fn edit_pointer_down(&mut self, hit: Option<NodeId>, x: f32, y: f32, mods: Modifiers) {
        let Some(n) = hit.filter(|&n| self.is_input(n)) else {
            self.stop_edit();
            return;
        };
        let at = self.offset_at(n, x, y);
        let now = self.now();
        let clicks = match self.input.text_clicks {
            Some((m, c, t, (px, py))) if m == n && now - t <= DOUBLE_CLICK_TIME && (x - px).hypot(y - py) <= DRAG_THRESHOLD => c % 3 + 1,
            _ => 1,
        };
        self.input.text_clicks = Some((n, clicks, now, (x, y)));
        let text = self.text_of(n);
        let (unit, range) = match clicks {
            2 => (Unit::Word, word_at(&text, at)),
            3 => (Unit::Line, line_at(&text, at)),
            _ => (Unit::Char, (at, at)),
        };
        let old = self.input.edit;
        if old.is_some_and(|e| e.node != n) {
            self.stop_edit();
        }
        let mut s = EditState::new(n, range.1, range.0);
        if let Some(e) = old.filter(|e| e.node == n && mods.shift && clicks == 1) {
            s.anchor = e.anchor;
        }
        s.dragging = true;
        s.unit = unit;
        s.unit_range = range;
        self.seal_history(n);
        self.input.edit = Some(s);
        self.frame.invalidate_paint();
    }

    pub(crate) fn edit_drag(&mut self, x: f32, y: f32) {
        let Some(e) = self.input.edit.filter(|e| e.dragging) else { return };
        let at = self.offset_at(e.node, x, y);
        let (caret, anchor) = match e.unit {
            Unit::Char => (at, e.anchor),
            unit => {
                // whole words or lines, keeping the first one selected
                let text = self.text_of(e.node);
                let r = if unit == Unit::Word { word_at(&text, at) } else { line_at(&text, at) };
                let (a, b) = e.unit_range;
                if at < a { (r.0, b) } else { (r.1.max(b), a) }
            }
        };
        if (caret, anchor) != (e.caret, e.anchor) {
            self.input.edit = Some(EditState { caret, anchor, goal_x: None, ..e });
            self.frame.invalidate_paint();
        }
    }

    pub(crate) fn edit_pointer_up(&mut self) {
        if let Some(e) = self.input.edit.as_mut() {
            e.dragging = false;
        }
        self.input.autoscroll = None;
    }

    /// While a drag selection is outside the field, scroll towards the
    /// pointer (faster the further out it is) and extend the selection.
    /// Runs every update; `is_animating` stays true meanwhile.
    pub(crate) fn edit_autoscroll(&mut self) {
        let over = |p: f32, lo: f32, size: f32| if p < lo { p - lo } else if p > lo + size { p - lo - size } else { 0.0 };
        let target = self.input.edit.filter(|e| e.dragging).and_then(|e| {
            let (px, py) = self.input.pointer?;
            let c = self.frame.layout(e.node)?.content;
            Some((e.node, px, py, over(px, c.x, c.width), over(py, c.y, c.height)))
        });
        let Some((node, px, py, ox, oy)) = target.filter(|t| t.3 != 0.0 || t.4 != 0.0) else {
            self.input.autoscroll = None;
            return;
        };
        let now = self.now();
        let dt = self.input.autoscroll.map_or(0.0, |t| (now - t).clamp(0.0, 0.1)) as f32;
        self.input.autoscroll = Some(now);
        let speed = |o: f32| if o == 0.0 { 0.0 } else { o.signum() * (o.abs() * 10.0 + 60.0) * dt };
        let (sx, sy) = self.scroll_offset(node);
        self.set_scroll_offset(node, sx + speed(ox), sy + speed(oy));
        self.edit_drag(px, py);
    }

    /// Show an IME composition at the caret (empty clears it). Needs a relayout:
    /// the field's text changes size.
    pub(crate) fn set_preedit(&mut self, text: String) {
        if self.input.edit.is_none() || text == self.input.preedit {
            return;
        }
        self.input.preedit = text;
        if let Some(e) = self.input.edit.as_mut() {
            e.reveal = true;
        }
        self.frame.invalidate();
    }

    /// Where the caret is, in window coordinates (logical): the place for an
    /// input method's candidate window. For a focused native widget: the
    /// area it gave with `WidgetCx::set_ime_area`. Else, while no field is
    /// edited, the area set with [`Ui::set_ime_area`]; else None.
    pub fn ime_area(&self) -> Option<crate::Rect> {
        let Some(e) = self.input.edit else { return self.native_ime_area().or(self.input.ime_area) };
        let l = self.frame.layout(e.node)?;
        let b = l.field.as_ref()?;
        let (x, top, h) = if l.placeholder { (0.0, 0.0, b.height) } else { b.caret(self.caret_offset(&e)) };
        let (sx, sy) = self.scroll_offset(e.node);
        Some(crate::Rect::new(l.content.x + x - sx, l.content.y + top - sy, 2.0, h))
    }

    /// The IME area of a view that takes typed text its own way (a terminal
    /// puts its cursor cell here), in window coordinates (logical). Used by
    /// [`Ui::ime_area`] while no field is edited. `None` clears it.
    pub fn set_ime_area(&mut self, area: Option<crate::Rect>) {
        self.input.ime_area = area;
    }

    /// Start editing a field: an input with its whole text selected, a
    /// textarea with the caret at the start (its scroll stays).
    pub fn start_edit(&mut self, node: NodeId) {
        if !self.is_input(node) {
            return;
        }
        if self.input.edit.is_some_and(|e| e.node != node) {
            self.stop_edit();
        }
        let s = if self.is_textarea(node) {
            EditState { reveal: false, ..EditState::new(node, 0, 0) }
        } else {
            EditState::new(node, self.text_of(node).len(), 0)
        };
        self.input.edit = Some(s);
        self.frame.invalidate_paint();
    }

    /// Stop editing (the text stays as it is). A one-line field shows its
    /// start again.
    pub fn stop_edit(&mut self) {
        let Some(e) = self.input.edit.take() else { return };
        if !self.input.preedit.is_empty() {
            self.input.preedit.clear();
            self.frame.invalidate();
        }
        if !self.is_textarea(e.node) {
            self.input.scroll.remove(&e.node);
        }
        self.input.autoscroll = None;
        self.frame.invalidate_paint();
    }

    /// The node being edited, if any.
    pub fn editing(&self) -> Option<NodeId> {
        self.input.edit.map(|e| e.node)
    }

    /// Selected byte range of the edited field (empty range = just a caret).
    pub fn selection(&self) -> Option<(NodeId, usize, usize)> {
        self.fitted_edit().map(|e| {
            let (a, b) = e.selection();
            (e.node, a, b)
        })
    }

    /// Selects the bytes `start..end` of a text field (equal: only the
    /// caret there), as a user would: the field gets the focus and is
    /// edited. Offsets are clamped and snap to whole characters. A screen
    /// reader moves the caret with this.
    pub fn select_text(&mut self, node: NodeId, start: usize, end: usize) {
        if self.editing() != Some(node) {
            self.focus(Some(node));
        }
        let Some(e) = self.input.edit.filter(|e| e.node == node) else { return };
        let text = self.text_of(node);
        let (anchor, caret) = (snap(&text, start.min(text.len())), snap(&text, end.min(text.len())));
        self.seal_history(node);
        self.input.edit = Some(EditState { caret, anchor, goal_x: None, unit: Unit::Char, reveal: true, ..e });
        self.frame.invalidate_paint();
    }

    /// The selected text, for copy (the app owns the clipboard).
    pub fn selected_text(&self) -> Option<String> {
        let (n, a, b) = self.selection()?;
        // a password is never copied
        (a < b && !self.is_password(n)).then(|| self.text_of(n)[a..b].to_string())
    }

    /// Replace the selection with `s` (typing, paste). An input drops line
    /// breaks and control characters; a textarea keeps line breaks (as
    /// `\n`) and tabs.
    pub fn insert_text(&mut self, s: &str) -> Vec<Action> {
        self.input.serial += 1; // pasted text is input too (see `input_serial`)
        let Some(e) = self.edit_state() else { return Vec::new() };
        let clean: String = if self.is_textarea(e.node) {
            s.replace("\r\n", "\n").chars().map(|c| if c == '\r' { '\n' } else { c }).filter(|&c| !c.is_control() || c == '\n' || c == '\t').collect()
        } else {
            s.chars().filter(|c| !c.is_control()).collect()
        };
        let (a, b) = e.selection();
        if clean.is_empty() && a == b {
            return Vec::new();
        }
        // one typed character joins the typing run; a paste is a step of its own
        let typed = clean.chars().count() == 1 && clean != "\n";
        self.replace(e, (a, b), &clean, if typed { Kind::Typing } else { Kind::Other })
    }

    /// The one way text changes: replace `from..to` with `insert`, record it
    /// for undo, put the caret after it.
    fn replace(&mut self, e: EditState, (from, to): (usize, usize), insert: &str, kind: Kind) -> Vec<Action> {
        let text = self.text_of(e.node);
        let mut new = String::with_capacity(text.len() - (to - from) + insert.len());
        new.push_str(&text[..from]);
        new.push_str(insert);
        new.push_str(&text[to..]);
        let step = Step { at: from, removed: text[from..to].to_string(), inserted: insert.to_string(), before: (e.caret, e.anchor), kind };
        self.record(e.node, &text, step);
        let caret = from + insert.len();
        self.set_field_text(e, new, (caret, caret))
    }

    fn set_field_text(&mut self, e: EditState, new: String, (caret, anchor): (usize, usize)) -> Vec<Action> {
        let _ = self.ctx.set(e.node, atoms::TEXT, new);
        let text = self.text_of(e.node);
        if let Some(h) = self.input.history.get_mut(&e.node) {
            h.text = Some(text);
        }
        self.input.edit = Some(EditState { caret, anchor, goal_x: None, unit: Unit::Char, reveal: true, ..e });
        self.frame.invalidate_paint();
        self.handler(e.node, atoms::ON_CHANGE, "change").into_iter().collect()
    }

    /// Add an edit to the undo history of `node` (`old` is the text before it).
    fn record(&mut self, node: NodeId, old: &Arc<str>, step: Step) {
        if self.input.history.len() > 32 && !self.input.history.contains_key(&node) {
            self.input.history.retain(|n, _| self.ctx.node(*n).is_some());
        }
        let h = self.input.history.entry(node).or_default();
        if !h.text.as_ref().is_some_and(|t| Arc::ptr_eq(t, old)) {
            *h = History::default();
        }
        h.redo.clear();
        let merged = !h.sealed
            && match h.undo.last_mut() {
                Some(last) if last.kind == step.kind => match step.kind {
                    // typing on where the last typing ended
                    Kind::Typing if step.removed.is_empty() && last.at + last.inserted.len() == step.at => {
                        last.inserted.push_str(&step.inserted);
                        true
                    }
                    // Backspace just before the last deletion
                    Kind::Delete if step.at + step.removed.len() == last.at => {
                        last.removed.insert_str(0, &step.removed);
                        last.at = step.at;
                        true
                    }
                    // Delete at the same place
                    Kind::Delete if step.at == last.at => {
                        last.removed.push_str(&step.removed);
                        true
                    }
                    _ => false,
                },
                _ => false,
            };
        if !merged {
            h.undo.push(step);
            if h.undo.len() > UNDO_LIMIT {
                h.undo.remove(0);
            }
        }
        h.sealed = false;
    }

    /// Ctrl+Z: take back the last step.
    fn undo(&mut self, redo: bool) -> Vec<Action> {
        let Some(e) = self.input.edit else { return Vec::new() };
        let text = self.text_of(e.node);
        let Some(h) = self.input.history.get_mut(&e.node).filter(|h| h.text.as_ref().is_some_and(|t| Arc::ptr_eq(t, &text))) else {
            return Vec::new();
        };
        let Some(s) = (if redo { h.redo.pop() } else { h.undo.pop() }) else { return Vec::new() };
        let (gone, put) = if redo { (&s.removed, &s.inserted) } else { (&s.inserted, &s.removed) };
        let new = format!("{}{put}{}", &text[..s.at], &text[s.at + gone.len()..]);
        let sel = if redo { (s.at + put.len(), s.at + put.len()) } else { s.before };
        h.sealed = true;
        if redo { h.undo.push(s) } else { h.redo.push(s) }
        self.set_field_text(e, new, sel)
    }

    /// Keys while a field is being edited. Returns actions (change, submit).
    pub(crate) fn edit_key(&mut self, key: &Key, mods: Modifiers) -> Vec<Action> {
        let Some(e) = self.edit_state() else { return Vec::new() };
        let multi = self.is_textarea(e.node);
        let text = self.text_of(e.node);
        let (a, b) = e.selection();
        let word = mods.ctrl || mods.alt;
        // in a password, word moves go to the ends: they would tell where the words are
        let password = self.is_password(e.node);
        let prev_word = |t: &str, i| if password { 0 } else { prev_word(t, i) };
        let next_word = |t: &str, i| if password { t.len() } else { next_word(t, i) };
        let ctrl = |c: char| mods.ctrl && matches!(key, Key::Char(k) if k.eq_ignore_ascii_case(&c));
        if ctrl('z') {
            return self.undo(mods.shift);
        }
        if ctrl('y') {
            return self.undo(true);
        }
        match key {
            Key::Escape => {
                self.stop_edit();
                return Vec::new();
            }
            Key::Enter if multi && !mods.ctrl => return self.replace(e, (a, b), "\n", Kind::Other),
            Key::Enter => return self.handler(e.node, atoms::ON_SUBMIT, "submit").into_iter().collect(),
            Key::Tab if multi => return self.replace(e, (a, b), "\t", Kind::Typing),
            Key::Backspace | Key::Delete => {
                let (from, to) = if a != b {
                    (a, b)
                } else if *key == Key::Backspace {
                    (if word { prev_word(&text, a) } else { prev(&text, a) }, a)
                } else {
                    (a, if word { next_word(&text, a) } else { next(&text, a) })
                };
                if from == to {
                    return Vec::new();
                }
                return self.replace(e, (from, to), "", if a != b { Kind::Other } else { Kind::Delete });
            }
            _ => {}
        }
        let vertical = matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
        if vertical || (matches!(key, Key::Home | Key::End) && !mods.ctrl) {
            self.fresh_layout();
        }
        let mut goal_x = None;
        let (caret, anchor) = match key {
            _ if ctrl('a') => (text.len(), 0),
            Key::Left if a != b && !mods.shift => (a, a),
            Key::Right if a != b && !mods.shift => (b, b),
            Key::Left => (if word { prev_word(&text, e.caret) } else { prev(&text, e.caret) }, e.anchor),
            Key::Right => (if word { next_word(&text, e.caret) } else { next(&text, e.caret) }, e.anchor),
            Key::Home if mods.ctrl => (0, e.anchor),
            Key::End if mods.ctrl => (text.len(), e.anchor),
            Key::Home | Key::End => (self.line_edge(&e, *key == Key::End, &text), e.anchor),
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let (to, gx) = self.vertical(&e, key, &text);
                goal_x = gx;
                (to, e.anchor)
            }
            _ => return Vec::new(),
        };
        let anchor = if mods.shift || ctrl('a') { anchor } else { caret };
        let s = EditState { caret, anchor, goal_x, unit: Unit::Char, reveal: true, ..e };
        self.seal_history(e.node);
        if s != e {
            self.input.edit = Some(s);
            self.frame.invalidate_paint();
        }
        Vec::new()
    }

    /// Home and End: the start or end of the visual line of the caret.
    /// End on a wrapped line stops before its last character (the space it
    /// wraps at), because the line's end offset is drawn on the next line.
    fn line_edge(&self, e: &EditState, end: bool, text: &str) -> usize {
        let line = self.field_text(e.node).and_then(|b| b.line_of(self.layout_offset(e, e.caret)));
        match line {
            Some(ln) => self.text_offset(e.node, if !end { ln.start } else if ln.soft { ln.last_unit } else { ln.end }, text),
            None if end => text.len(),
            None => 0,
        }
    }

    /// Up, Down, PageUp and PageDown: the place one line or one view above or
    /// below, at the x the caret keeps. Past the first or last line: the
    /// start or end of the text. A page also scrolls the view by a page.
    fn vertical(&mut self, e: &EditState, key: &Key, text: &str) -> (usize, Option<f32>) {
        let up = matches!(key, Key::Up | Key::PageUp);
        let (Some(b), Some(view)) = (self.field_text(e.node), self.frame.layout(e.node).map(|l| l.content.height)) else {
            return (if up { 0 } else { text.len() }, None);
        };
        let (x, top, h) = b.caret(self.layout_offset(e, e.caret));
        let gx = e.goal_x.unwrap_or(x);
        let page = (view - h).max(h);
        let y = match key {
            Key::Up => top - 0.5,
            Key::Down => top + h + 0.5,
            Key::PageUp => top + h * 0.5 - page,
            _ => top + h * 0.5 + page,
        };
        if matches!(key, Key::PageUp | Key::PageDown) {
            let (sx, sy) = self.scroll_offset(e.node);
            self.set_scroll_offset(e.node, sx, if up { sy - page } else { sy + page });
        }
        let to = if y < 0.0 {
            0
        } else if y >= b.height {
            text.len()
        } else {
            self.text_offset(e.node, b.hit_test(gx, y), text)
        };
        (to, Some(gx))
    }

    /// Tab types a tab in the edited field (a textarea with `tab-inserts`).
    pub(crate) fn tab_inserts(&self) -> bool {
        self.input.edit.is_some_and(|e| self.is_textarea(e.node) && self.ctx.get(e.node, atoms::TAB_INSERTS) == Ok(Value::Bool(true)))
    }

    /// After a move or an edit, scroll the field so the caret is in view
    /// (after layout). Other scrolling (the wheel) leaves the caret alone.
    pub(crate) fn edit_scroll_into_view(&mut self) {
        let Some(e) = self.input.edit else { return };
        let Some(l) = self.frame.layout(e.node) else {
            self.stop_edit(); // the node is gone
            return;
        };
        if !e.reveal {
            return;
        }
        let (vw, vh) = (l.content.width.max(1.0), l.content.height.max(1.0));
        let (x, top, h) = match self.field_text(e.node) {
            Some(b) => b.caret(self.caret_offset(&e)),
            None => (0.0, 0.0, 0.0),
        };
        let (mut sx, mut sy) = self.scroll_offset(e.node);
        if x - sx > vw - 2.0 {
            sx = x - vw + 2.0;
        }
        if x < sx {
            sx = x;
        }
        if top + h - sy > vh {
            sy = top + h - vh;
        }
        if top < sy {
            sy = top;
        }
        self.input.edit = Some(EditState { reveal: false, ..e });
        self.set_scroll_offset(e.node, sx, sy);
    }

    /// The action for handler property `prop` on `node` itself (no bubbling).
    fn handler(&self, node: NodeId, prop: Atom, event: &'static str) -> Option<Action> {
        let name = self.handler_of(node, prop)?;
        Some(Action { name, event, node, target: node, x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, button: 0, key: None, mods: Modifiers::default(), payload: Value::Null })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_steps_keep_marks_together() {
        let t = "ae\u{0301}b"; // e + combining acute
        assert_eq!(next(t, 0), 1);
        assert_eq!(next(t, 1), 4);
        assert_eq!(prev(t, 4), 1);
        assert_eq!(prev(t, 1), 0);
        assert_eq!(prev(t, 0), 0);
        assert_eq!(next(t, t.len()), t.len());
    }

    #[test]
    fn word_steps() {
        let t = "hello big world";
        assert_eq!(next_word(t, 0), 5);
        assert_eq!(next_word(t, 5), 9);
        assert_eq!(prev_word(t, t.len()), 10);
        assert_eq!(prev_word(t, 10), 6);
        // punctuation is a run of its own
        let t = "foo.bar(x)";
        assert_eq!(next_word(t, 0), 3);
        assert_eq!(next_word(t, 3), 4);
        assert_eq!(prev_word(t, 7), 4);
    }

    #[test]
    fn words_and_lines_for_clicks() {
        let t = "one two\nthree, four";
        assert_eq!(word_at(t, 1), (0, 3));
        assert_eq!(word_at(t, 3), (0, 3), "just after a word: that word");
        assert_eq!(word_at(t, 7), (4, 7), "at the line end: the word before");
        assert_eq!(word_at(t, 12), (8, 13));
        assert_eq!(word_at(t, 13), (13, 14), "punctuation is a word of its own");
        assert_eq!(line_at(t, 2), (0, 7));
        assert_eq!(line_at(t, 10), (8, t.len()));
        assert_eq!(snap("é", 1), 0);
    }

    #[test]
    fn steps_go_over_whole_clusters() {
        // a family (7 code points), a flag (2), a thumb with a skin tone (2),
        // a keycap (3), e with two marks (3)
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
        let parts = ["a", family, "\u{1F1E9}\u{1F1EA}", "\u{1F44D}\u{1F3FD}", "1\u{FE0F}\u{20E3}", "e\u{301}\u{302}", "z"];
        let text: String = parts.concat();
        let mut edges = vec![0];
        for p in parts {
            edges.push(edges[edges.len() - 1] + p.len());
        }
        for w in edges.windows(2) {
            assert_eq!(next(&text, w[0]), w[1]);
            assert_eq!(prev(&text, w[1]), w[0]);
            // an offset inside a cluster snaps to its start
            for inside in w[0] + 1..w[1] {
                assert_eq!(snap(&text, inside), w[0], "offset {inside}");
            }
        }
        assert_eq!((prev(&text, 0), next(&text, text.len())), (0, text.len()));
        // words: marks belong to their letter, emoji are a run of their own
        let t = "ne\u{301}e \u{1F600}\u{1F600} ok";
        assert_eq!(word_at(t, 1), (0, 5));
        assert_eq!(next_word(t, 0), 5);
        assert_eq!(next_word(t, 5), 14);
        assert_eq!(prev_word(t, 14), 6);
        assert_eq!(word_at(t, 10), (6, 14));
    }
}
