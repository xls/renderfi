//! Text editing for `input` and `textarea` nodes: caret, selection, typing,
//! keys, mouse, undo.
//!
//! The text lives in the field's buffer (`rf_text::TextBuffer`, kept in
//! textfield.rs), which writes it to the node's `text` property. Positions
//! are byte offsets, moved by whole characters (a character and its
//! combining marks move together, as in rf-text). Character and word moves
//! look only at the paragraphs around the caret, so they cost the same in
//! a big text. Moves by line use the field's laid-out text
//! (`NodeLayout::field`), so they follow wrapped lines. A one-line `input`
//! is a field with one line: the same code serves both.
//!
//! An input method's composition is part of the text, as on the web: each
//! new composition replaces the one before in the buffer, so the field's
//! `text`, its `{bind}` signal and `on-change` see it at once. A commit
//! takes its place. When the field loses the focus, the caret moves or the
//! input method finishes, the composition stays as typed text, and the
//! input method is told to drop its own ([`Ui::take_ime_reset`]).

use crate::input::{Action, DOUBLE_CLICK_TIME, DRAG_THRESHOLD, Key, Modifiers};
use crate::{FieldStyle, NodeId, Ui, atoms};
use rf_core::{Atom, Value};
use rf_text::words::{next, next_word, prev, prev_word, word_at};
use rf_text::{RichText, TextBlock, TextBuffer, grapheme};
use std::borrow::Cow;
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
    /// The caret is where a line wraps, drawn at the end of the wrapped
    /// line (after End or a click right of it) rather than at the start of
    /// the next line. Both are the same offset.
    pub upstream: bool,
}

impl EditState {
    fn new(node: NodeId, caret: usize, anchor: usize) -> EditState {
        EditState { node, caret, anchor, dragging: false, goal_x: None, unit: Unit::Char, unit_range: (caret, caret), reveal: true, upstream: false }
    }

    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

/// How an edit joins the undo history: runs of typing (or of deleting)
/// at one place merge into one step, and so do the changes of one
/// composition and its commit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Typing,
    Delete,
    Compose,
    Other,
}

/// An input method's composition in a field. It is part of the field's
/// text, at `start..start + text.len()`, and the caret is at its end.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Composing {
    pub node: NodeId,
    pub start: usize,
    pub text: String,
    /// The version of the field's buffer: the app set another text when it
    /// grew, and the composition is over.
    version: u64,
}

/// One undo step: at `at`, `removed` was replaced by `inserted` (with
/// their styles; a change of style only replaces text with itself).
pub(crate) struct Step {
    pub at: usize,
    pub removed: RichText,
    pub inserted: RichText,
    /// Caret and anchor before the edit (undo puts them back).
    pub before: (usize, usize),
    pub kind: Kind,
}

/// The undo history of one field.
#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The version of the field's buffer it belongs to. When the app sets
    /// another text the version grows: the history no longer fits and is
    /// dropped.
    version: u64,
    /// The caret moved since the last edit: the next edit starts a new step.
    sealed: bool,
}

/// Most undo steps kept per field.
const UNDO_LIMIT: usize = 500;

/// The line (text between line breaks) at `i`, for a triple click.
fn line_at(text: &str, i: usize) -> (usize, usize) {
    let a = text[..i].rfind('\n').map_or(0, |k| k + 1);
    let b = text[i..].find('\n').map_or(text.len(), |k| i + k);
    (a, b)
}

/// Run `f` (a function of a text and an offset in it, giving a range) on
/// the paragraphs around `i` instead of the whole text. While its answer
/// touches the edge of that window, the window grows. Returns the answer as
/// offsets in the whole text.
fn near(doc: &TextBuffer, i: usize, f: impl Fn(&str, usize) -> (usize, usize)) -> (usize, usize) {
    let mut k = 1;
    loop {
        let (start, text) = doc.window(i, k);
        let (a, b) = f(&text, i - start);
        let open = (a == 0 && start > 0) || (b == text.len() && start + text.len() < doc.len());
        if !open || k >= doc.paragraph_count() {
            return (start + a, start + b);
        }
        k *= 8;
    }
}

/// Like [`near`] for a function that gives one offset.
fn near1(doc: &TextBuffer, i: usize, f: impl Fn(&str, usize) -> usize) -> usize {
    near(doc, i, |t, j| {
        let r = f(t, j);
        (r, r)
    })
    .0
}

/// `i` clamped to the text and moved back to the start of the character
/// (grapheme cluster) it is in. Clusters never cross a line break, so the
/// paragraph of `i` is enough.
fn fit(doc: &TextBuffer, i: usize) -> usize {
    let i = i.min(doc.len());
    match doc.paragraph(doc.paragraph_of(i)) {
        Some((start, p)) => start + snap(&p.text, i - start),
        None => 0,
    }
}

/// `i` clamped to the text and moved back to the start of the character
/// (grapheme cluster) it is in.
pub(crate) fn snap(text: &str, i: usize) -> usize {
    grapheme::floor_boundary(text, i.min(text.len()))
}

/// The attributes of a field that say what the keyboard on the screen
/// should be like ([`Ui::text_input_hints`]). Every node keeps them.
pub(crate) const KEYBOARD_ATTRIBUTES: [&str; 7] = ["type", "inputmode", "enterkeyhint", "autocapitalize", "autocorrect", "spellcheck", "autocomplete"];

impl Ui {
    /// A text field: an `input` or a `textarea`.
    pub(crate) fn is_input(&self, node: NodeId) -> bool {
        self.is_type(node, atoms::INPUT)
    }

    /// A field with `readonly` set: the user cannot change its text.
    fn is_readonly(&self, node: NodeId) -> bool {
        matches!(self.ctx.get_set(node, atoms::READONLY), Some(Value::Bool(true)))
    }

    pub(crate) fn is_textarea(&self, node: NodeId) -> bool {
        self.is_type(node, atoms::TEXTAREA)
    }

    /// The `text` property (for a password, whose input always keeps it
    /// up to date).
    fn text_of(&self, node: NodeId) -> Arc<str> {
        match self.ctx.get_set(node, atoms::TEXT) {
            Some(Value::String(s)) => s.clone(),
            _ => Arc::from(""),
        }
    }

    /// The text of a field: its buffer (textfield.rs), or one made from
    /// the property when the app has just set another text.
    pub(crate) fn doc_view(&self, node: NodeId) -> Cow<'_, TextBuffer> {
        match self.frame.fields.synced(&self.ctx, node) {
            Some(f) => Cow::Borrowed(&f.doc),
            None => Cow::Owned(TextBuffer::new(&self.text_of(node))),
        }
    }

    /// The field of `node`, its buffer brought in line with its property.
    pub(crate) fn field(&mut self, node: NodeId) -> &mut crate::textfield::Field {
        self.frame.fields.field(&self.ctx, node)
    }

    /// The laid-out text of a field (None while it shows its placeholder).
    fn field_text(&self, node: NodeId) -> Option<Arc<TextBlock>> {
        self.frame.layout(node).filter(|l| !l.placeholder)?.field.clone()
    }

    /// The edit state, with the caret and the anchor put back inside the
    /// text. The app may set the `text` of the field being edited (clear it,
    /// shorten it); the old offsets then point past its end.
    pub(crate) fn fitted_edit(&self) -> Option<EditState> {
        let e = self.input.edit?;
        let doc = self.doc_view(e.node);
        let (caret, anchor) = (fit(&doc, e.caret), fit(&doc, e.anchor));
        if (caret, anchor) == (e.caret, e.anchor) {
            return Some(e);
        }
        Some(EditState { caret, anchor, goal_x: None, unit: Unit::Char, unit_range: (caret, caret), reveal: true, upstream: false, ..e })
    }

    /// Like [`Ui::fitted_edit`], and keeps the fixed state (and the field's
    /// buffer in line with its property).
    pub(crate) fn edit_state(&mut self) -> Option<EditState> {
        let node = self.input.edit?.node;
        self.field(node);
        let e = self.fitted_edit()?;
        if self.input.edit != Some(e) {
            // the caret was put back inside the text: show it there
            self.input.edit = Some(e);
            self.frame.repaint();
        }
        Some(e)
    }

    /// Where the caret is drawn in the layout (a password's layout holds
    /// one dot per character).
    fn caret_offset(&self, e: &EditState) -> usize {
        if self.is_password(e.node) { crate::frame::mask_offset(&self.text_of(e.node), e.caret) } else { e.caret }
    }

    /// The caret of `e` in its layout: (x, line top, line height).
    fn caret_in(&self, b: &TextBlock, e: &EditState) -> (f32, f32, f32) {
        b.caret_at(self.caret_offset(e), e.upstream)
    }

    /// A field with `password` set: its layout holds one dot per character.
    /// Tools (the inspector, the tree dump, rf-testkit) show its text as
    /// dots too: see [`Ui::shown_value`].
    pub fn is_password(&self, node: NodeId) -> bool {
        crate::frame::is_password(&self.ctx, node)
    }

    /// An offset in the layout as a text offset (a password's layout holds
    /// one dot per character).
    fn text_offset(&self, node: NodeId, i: usize) -> usize {
        if self.is_password(node) {
            return crate::frame::unmask_offset(&self.text_of(node), i);
        }
        fit(&self.doc_view(node), i)
    }

    /// Byte offset under a window point, from the last layout, and whether
    /// it is the end of a wrapped line (see `EditState::upstream`). The
    /// scrolling and transforms of the field and of the nodes above it are
    /// undone first.
    pub(crate) fn offset_at(&self, node: NodeId, x: f32, y: f32) -> (usize, bool) {
        let Some(b) = self.field_text(node) else { return (0, false) };
        let (px, py) = self.frame.point_in(&self.ctx, &self.input.scroll, node, x, y);
        let (sx, sy) = self.scroll_offset(node);
        let (i, upstream) = b.hit(px + sx, py + sy);
        (self.text_offset(node, i), upstream)
    }

    /// Lay out what changed before a move that needs the lines (the text
    /// may have changed since the last frame).
    pub(crate) fn fresh_layout(&mut self) {
        let (w, h) = self.viewport;
        if w > 0.0 && h > 0.0 {
            self.update(w, h);
        }
    }

    /// The caret moved without an edit: the next edit is a new undo step.
    pub(crate) fn seal_history(&mut self, node: NodeId) {
        if let Some(h) = self.input.history.get_mut(&node) {
            h.sealed = true;
        }
    }

    /// Pointer went down on `hit`: start editing a field, or stop editing.
    /// A second click selects a word, a third the line.
    pub(crate) fn edit_pointer_down(&mut self, hit: Option<NodeId>, x: f32, y: f32, mods: Modifiers) {
        // editable content (rich/) keeps its own caret and selection
        if self.rich_pointer_down(hit, x, y, mods) {
            self.stop_edit();
            self.clear_text_selection();
            return;
        }
        let Some(n) = hit.filter(|&n| self.is_input(n)) else {
            self.stop_edit();
            self.text_select_down(hit, x, y, mods);
            return;
        };
        self.clear_text_selection();
        self.field(n);
        let (at, upstream) = self.offset_at(n, x, y);
        let now = self.now();
        let clicks = match self.input.text_clicks {
            Some((m, c, t, (px, py))) if m == n && now - t <= DOUBLE_CLICK_TIME && (x - px).hypot(y - py) <= DRAG_THRESHOLD => c % 3 + 1,
            _ => 1,
        };
        self.input.text_clicks = Some((n, clicks, now, (x, y)));
        let (unit, range) = match clicks {
            2 => (Unit::Word, near(&self.doc_view(n), at, word_at)),
            3 => (Unit::Line, near(&self.doc_view(n), at, line_at)),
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
        s.upstream = upstream && unit == Unit::Char;
        self.seal_history(n);
        self.input.edit = Some(s);
        self.frame.repaint();
    }

    pub(crate) fn edit_drag(&mut self, x: f32, y: f32) {
        self.rich_drag(x, y);
        self.text_select_drag(x, y);
        let Some(e) = self.input.edit.filter(|e| e.dragging) else { return };
        let (at, mut upstream) = self.offset_at(e.node, x, y);
        let (caret, anchor) = match e.unit {
            Unit::Char => (at, e.anchor),
            unit => {
                // whole words or lines, keeping the first one selected
                upstream = false;
                let r = near(&self.doc_view(e.node), at, if unit == Unit::Word { word_at } else { line_at });
                let (a, b) = e.unit_range;
                if at < a { (r.0, b) } else { (r.1.max(b), a) }
            }
        };
        if (caret, anchor, upstream) != (e.caret, e.anchor, e.upstream) {
            self.input.edit = Some(EditState { caret, anchor, upstream, goal_x: None, ..e });
            self.frame.repaint();
        }
    }

    pub(crate) fn edit_pointer_up(&mut self) {
        self.rich_pointer_up();
        if let Some(e) = self.input.edit.as_mut() {
            e.dragging = false;
        }
        if let Some(s) = self.input.text_sel.as_mut() {
            s.dragging = false;
        }
        self.input.autoscroll = None;
    }

    /// How fast a drag selection scrolls its field when the pointer is
    /// outside it: `base` pixels per second, plus `per_px` for each pixel
    /// the pointer is out. The default is 60 and 10.
    pub fn set_drag_scroll_speed(&mut self, base: f32, per_px: f32) {
        self.input.drag_scroll = crate::input::DragScroll(base.max(0.0), per_px.max(0.0));
    }

    /// While a drag selection is outside the field, scroll towards the
    /// pointer (faster the further out it is) and extend the selection.
    /// Runs every update; `is_animating` stays true meanwhile.
    pub(crate) fn edit_autoscroll(&mut self) {
        let over = |p: f32, size: f32| if p < 0.0 { p } else if p > size { p - size } else { 0.0 };
        let target = self.input.edit.filter(|e| e.dragging).and_then(|e| {
            let (px, py) = self.input.pointer?;
            let c = self.frame.layout(e.node)?.content;
            // the pointer as seen from the field (scrolled or moved containers undone)
            let (lx, ly) = self.frame.point_in(&self.ctx, &self.input.scroll, e.node, px, py);
            Some((e.node, px, py, over(lx, c.width), over(ly, c.height)))
        });
        let Some((node, px, py, ox, oy)) = target.filter(|t| t.3 != 0.0 || t.4 != 0.0) else {
            self.input.autoscroll = None;
            return;
        };
        let now = self.now();
        let dt = self.input.autoscroll.map_or(0.0, |t| (now - t).clamp(0.0, 0.1)) as f32;
        self.input.autoscroll = Some(now);
        let crate::input::DragScroll(base, per_px) = self.input.drag_scroll;
        let speed = |o: f32| if o == 0.0 { 0.0 } else { o.signum() * (o.abs() * per_px + base) * dt };
        let (sx, sy) = self.scroll_offset(node);
        self.set_scroll_offset(node, sx + speed(ox), sy + speed(oy));
        self.edit_drag(px, py);
    }

    /// The composition of the edited field, while it holds: the caret is
    /// at its end, its text is in the field, and the app did not set
    /// another text.
    pub(crate) fn composition(&self) -> Option<&Composing> {
        let c = self.input.composing.as_ref()?;
        let e = self.input.edit?;
        let f = self.frame.fields.synced(&self.ctx, c.node)?;
        let end = c.start + c.text.len();
        let holds = e.node == c.node && e.caret == end && e.anchor == end && f.version == c.version && end <= f.doc.len() && f.doc.slice(c.start, end) == c.text;
        holds.then_some(c)
    }

    /// Is an input method composing in the edited field? Its composition
    /// is then part of the field's text (see
    /// [`Input::ImePreedit`](crate::Input::ImePreedit)), like `isComposing`
    /// on the web.
    pub fn is_composing(&self) -> bool {
        self.composition().is_some()
    }

    /// True once after the UI ended an input method's composition itself:
    /// the field lost the focus, the caret moved, the app set another
    /// text. The composition stays in the field as typed text. An app loop
    /// then tells the input method to drop its own (rf-platform's
    /// `Window::reset_ime`; rf-app does it), so that a later commit does
    /// not type the text twice.
    pub fn take_ime_reset(&mut self) -> bool {
        self.check_composition();
        std::mem::take(&mut self.input.ime_reset)
    }

    /// A composition that no longer holds (see `Ui::composition`) is over:
    /// its text stays.
    pub(crate) fn check_composition(&mut self) {
        if self.input.composing.is_some() && self.composition().is_none() {
            self.end_composition(true);
        }
    }

    /// End the composition: its text stays as typed text. `reset`: the UI
    /// ended it, not the input method, which must drop its own.
    fn end_composition(&mut self, reset: bool) -> Option<Composing> {
        let c = self.input.composing.take()?;
        self.input.ime_reset |= reset;
        self.seal_history(c.node);
        // (the underline goes)
        self.frame.repaint();
        Some(c)
    }

    /// Text for field `node`: an input drops line breaks and control
    /// characters; a textarea keeps line breaks (as `\n`) and tabs.
    fn clean_text(&self, node: NodeId, s: &str) -> String {
        if self.is_textarea(node) {
            s.replace("\r\n", "\n").chars().map(|c| if c == '\r' { '\n' } else { c }).filter(|&c| !c.is_control() || c == '\n' || c == '\t').collect()
        } else {
            s.chars().filter(|c| !c.is_control()).collect()
        }
    }

    /// An input method's composition (empty takes it away). In a field it
    /// takes the place of the one before, or of the selection, in the
    /// text; the `on-change` it gives is marked
    /// [`Action::composing`](crate::Action::composing).
    pub(crate) fn set_preedit(&mut self, text: String) -> Vec<Action> {
        if self.input.edit.is_none() && self.rich_focused().is_some() {
            self.rich_preedit(text);
            return Vec::new();
        }
        self.check_composition();
        let Some(e) = self.edit_state().filter(|e| !self.is_readonly(e.node)) else { return Vec::new() };
        let range = match &self.input.composing {
            Some(c) => (c.start, c.start + c.text.len()),
            None if text.is_empty() => return Vec::new(),
            None => e.selection(),
        };
        let clean = self.clean_text(e.node, &text);
        let clean = self.fit_max_length(e.node, range, &clean).to_string();
        if self.input.composing.as_ref().is_some_and(|c| c.text == clean) {
            return Vec::new();
        }
        let version = self.field(e.node).version;
        let t = self.styled(&e, range.0, &clean);
        let mut out = self.replace(e, range, &t, Kind::Compose);
        if clean.is_empty() {
            // taken away: what it replaced does not come back (as on the web)
            self.end_composition(false);
        } else {
            self.input.composing = Some(Composing { node: e.node, start: range.0, text: clean, version });
            for a in &mut out {
                a.composing = true;
            }
        }
        out
    }

    /// Committed text from the input method (`Input::Text`): it takes the
    /// place of the composition, or of the selection when there is none.
    pub(crate) fn ime_text(&mut self, s: &str) -> Vec<Action> {
        self.check_composition();
        let Some(c) = self.input.composing.take() else {
            // editable content (rich/): the commit takes the place of its composition
            if self.input.edit.is_none() {
                self.rich_preedit(String::new());
            }
            return self.insert_text(s);
        };
        if let Some(e) = self.input.edit.as_mut() {
            e.anchor = c.start;
        }
        let mut out = self.insert_text_now(s, Some(Kind::Compose));
        self.seal_history(c.node);
        self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
        out
    }

    /// The input method finished its composition (`Input::ImeFinish`): it
    /// stays as typed text, and `on-change` comes once more, not composing.
    pub(crate) fn finish_composition(&mut self) -> Vec<Action> {
        if self.input.edit.is_none() {
            return self.rich_finish_preedit();
        }
        self.check_composition();
        match self.end_composition(false) {
            Some(c) => self.handler(c.node, atoms::ON_CHANGE, "change").into_iter().collect(),
            None => Vec::new(),
        }
    }

    /// Where the caret is, in window coordinates (logical): the place for an
    /// input method's candidate window. For a focused native widget: the
    /// area it gave with `WidgetCx::set_ime_area`. Else, while no field is
    /// edited, the area set with [`Ui::set_ime_area`]; else None. Scrolled
    /// and transformed containers around the field are taken into account.
    pub fn ime_area(&self) -> Option<crate::Rect> {
        let Some(e) = self.input.edit else { return self.rich_ime_area().or_else(|| self.native_ime_area()).or(self.input.ime_area) };
        let l = self.frame.layout(e.node)?;
        let b = l.field.as_ref()?;
        let (x, top, h) = if l.placeholder { (0.0, 0.0, b.height) } else { self.caret_in(b, &e) };
        let (sx, sy) = self.scroll_offset(e.node);
        Some(self.frame.rect_out(&self.ctx, &self.input.scroll, e.node, crate::Rect::new(x - sx, top - sy, 2.0, h)))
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
            EditState::new(node, self.field(node).doc.len(), 0)
        };
        self.input.edit = Some(s);
        self.frame.repaint();
    }

    /// Stop editing (the text stays as it is, and is written to the `text`
    /// property). A one-line field shows its start again.
    pub fn stop_edit(&mut self) {
        // a composition stays as typed text, as a blur does on the web;
        // `on-change` comes once more, not composing
        if self.composition().is_some()
            && let Some(c) = self.end_composition(true)
            && let Some(a) = self.handler(c.node, atoms::ON_CHANGE, "change")
        {
            self.input.pending.push(a);
        }
        self.end_composition(true);
        let Some(e) = self.input.edit.take() else { return };
        if !self.is_textarea(e.node) && self.input.scroll.remove(&e.node).is_some_and(|o| o != (0.0, 0.0)) {
            self.frame.scroll_version += 1;
        }
        self.frame.fields.sync(&mut self.ctx, e.node);
        self.input.autoscroll = None;
        self.input.typing = None;
        self.frame.repaint();
    }

    /// Write the text of every field whose `text` property is behind its
    /// buffer. A long text (over 64 KB) is not written after each edit, so
    /// typing stays fast; [`Ui::get`] and the end of the edit see the new
    /// text anyway. Call this before reading `text` through
    /// [`Ui::context`] or another thread.
    pub fn sync_field_text(&mut self) {
        self.frame.fields.sync_all(&mut self.ctx);
    }

    /// The node being edited, if any.
    pub fn editing(&self) -> Option<NodeId> {
        self.input.edit.map(|e| e.node)
    }

    /// Does the focused node take typed text? True while a text field
    /// (`input`, `textarea`) is edited, while a `contenteditable` node has
    /// the focus, and while a native widget that says it takes text has the
    /// focus ([`NativeWidget::takes_text`](crate::NativeWidget::takes_text):
    /// a code editor, not a 3D viewport or a chart).
    /// An app loop turns the input method on then
    /// (`Window::set_ime_allowed`), places its window at [`Ui::ime_area`]
    /// and passes the typed text on; else it drops the text, and letter
    /// keys may be shortcuts of the app.
    pub fn takes_text(&self) -> bool {
        self.input.edit.is_some() || self.native_takes_text() || self.input.focused.is_some_and(|f| self.is_contenteditable(f))
    }

    /// What the keyboard on the screen should be like for the field that
    /// takes text now: its kind (`inputmode`, or what `type` implies), the
    /// label of the Enter key (`enterkeyhint`), capitals
    /// (`autocapitalize`), corrections (`autocorrect`, `spellcheck`) and
    /// autofill (`autocomplete`). These attributes work on any node, in
    /// plain RFML and with the HTML preset: an `input`, a `textarea`, a
    /// `contenteditable` node. A password field is `secure`, a text area
    /// and a `contenteditable` node `multiline`. An app loop gives it to
    /// the platform with the input method (`Window::set_text_input`; rf-app
    /// does it). `None` while no field takes text; a native widget that
    /// takes text gets the default.
    pub fn text_input_hints(&self) -> Option<rf_util::TextInputHints> {
        if !self.takes_text() {
            return None;
        }
        let Some(node) = self.input.edit.map(|e| e.node).or(self.input.focused) else {
            return Some(rf_util::TextInputHints::from_html(|_| None, false, false));
        };
        Some(self.field_hints(node))
    }

    /// The hints of `node` from its attributes (see
    /// [`Ui::text_input_hints`]).
    pub(crate) fn field_hints(&self, node: NodeId) -> rf_util::TextInputHints {
        // the attribute on the field, or on the widget around it (the
        // HTML preset makes `<input type="number">` a `number-field` whose
        // inner input is the one edited): the nearest of a few ancestors
        let attr = |name: &str| -> Option<&str> {
            let atom = self.ctx.lookup_atom(name)?;
            let mut n = Some(node);
            for _ in 0..4 {
                let here = n?;
                match self.ctx.get_set(here, atom) {
                    Some(Value::String(s)) => return Some(s.as_ref()),
                    // `spellcheck` is a property of its own: a boolean
                    Some(Value::Bool(b)) => return Some(if *b { "true" } else { "false" }),
                    _ => n = self.ctx.node(here).and_then(|x| x.parent),
                }
            }
            None
        };
        let multiline = self.is_textarea(node) || self.is_contenteditable(node);
        let secure = crate::frame::is_password(&self.ctx, node);
        rf_util::TextInputHints::from_html(attr, multiline, secure)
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
        self.frame.repaint();
    }

    /// The selected text: of the edited field, else of the focused native
    /// widget (the code editor), else of plain text (see
    /// [`Ui::text_selection`]; the text nodes are joined by line breaks).
    pub fn selected_text(&self) -> Option<String> {
        if self.input.edit.is_none()
            && let Some(t) = self.rich_selected_text()
        {
            return Some(t);
        }
        let Some((n, a, b)) = self.selection() else { return self.unedited_clip().map(|c| c.text) };
        // a password is never copied
        (a < b && !self.is_password(n)).then(|| self.doc_view(n).slice(a, b))
    }

    /// `s` in the style that typing at `at` gives: the style chosen at the
    /// caret (see [`Ui::field_toggle_style`]), else that of the character
    /// before (without its link).
    pub(crate) fn styled(&self, e: &EditState, at: usize, s: &str) -> RichText {
        let mut t = RichText::default();
        t.push(s, &self.typing_attrs(e, at));
        t
    }

    /// The style typing at `at` gives (see [`Ui::styled`]).
    pub(crate) fn typing_attrs(&self, e: &EditState, at: usize) -> rf_text::Attrs {
        match &self.input.typing {
            Some((c, t)) if *c == e.caret => t.clone(),
            _ => {
                let mut a = self.doc_view(e.node).attrs_at(at);
                a.link = None;
                a
            }
        }
    }

    /// Replace the selection with `s` (typing, paste); with no field being
    /// edited, a focused native widget gets it as `Event::Text`. An input drops line
    /// breaks and control characters; a textarea keeps line breaks (as
    /// `\n`) and tabs.
    pub fn insert_text(&mut self, s: &str) -> Vec<Action> {
        // (a composition stays as it is: this is other text)
        self.end_composition(true);
        let mut out = self.insert_text_now(s, None);
        self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
        out
    }

    /// `kind`: how it joins the undo history (None: as typing or a paste).
    fn insert_text_now(&mut self, s: &str, kind: Option<Kind>) -> Vec<Action> {
        self.input.serial += 1; // pasted text is input too (see `input_serial`)
        // editable content (rich/)
        if self.input.edit.is_none()
            && let Some(out) = self.rich_text(s)
        {
            return out;
        }
        // (a focused native widget, such as a code editor, gets it as text)
        let Some(e) = self.edit_state() else { return self.native_text(s) };
        let clean = self.clean_text(e.node, s);
        let (a, b) = e.selection();
        let clean = self.fit_max_length(e.node, (a, b), &clean);
        if clean.is_empty() && a == b {
            return Vec::new();
        }
        // one typed character joins the typing run; a paste is a step of its own
        let typed = clean.chars().count() == 1 && clean != "\n";
        let t = self.styled(&e, a, clean);
        self.replace(e, (a, b), &t, kind.unwrap_or(if typed { Kind::Typing } else { Kind::Other }))
    }

    /// What of `s` fits into field `node` in place of `a..b`: as in a
    /// browser, `max-length` (HTML's maxlength) stops typing and pasting
    /// at the limit, counted in UTF-16 units. Text set by code is not cut,
    /// and a field already over the limit takes nothing new.
    pub(crate) fn fit_max_length<'s>(&self, node: NodeId, (a, b): (usize, usize), s: &'s str) -> &'s str {
        let max = match self.ctx.get_set(node, atoms::MAX_LENGTH) {
            Some(&Value::Int(m)) if m > 0 => m as usize,
            _ => return s,
        };
        let doc = self.doc_view(node);
        let units = |t: &str| t.encode_utf16().count();
        let kept = units(&doc.text()).saturating_sub(units(&doc.slice(a, b)));
        let mut room = max.saturating_sub(kept);
        let mut end = 0;
        for (i, c) in s.char_indices() {
            if c.len_utf16() > room {
                break;
            }
            room -= c.len_utf16();
            end = i + c.len_utf8();
        }
        // (whole characters only: a mark is not split from its letter)
        &s[..snap(s, end)]
    }

    /// The one way text changes: replace `from..to` with `insert`, record it
    /// for undo, put the caret after it.
    pub(crate) fn replace(&mut self, e: EditState, (from, to): (usize, usize), insert: &RichText, kind: Kind) -> Vec<Action> {
        if self.is_readonly(e.node) {
            return Vec::new();
        }
        let f = self.field(e.node);
        let removed = f.doc.slice_rich(from, to);
        let version = f.version;
        let change = f.doc.replace(from, to, insert);
        let step = Step { at: from, removed, inserted: insert.clone(), before: (e.caret, e.anchor), kind };
        self.record(e.node, version, step);
        let caret = from + insert.len();
        self.input.edit = Some(EditState { caret, anchor: caret, goal_x: None, unit: Unit::Char, reveal: true, upstream: false, ..e });
        self.field_changed(e.node, change, true)
    }

    /// After the buffer of `node` changed: lay out and paint again, write
    /// the property (see `textfield.rs`), and send `on-change`.
    pub(crate) fn field_changed(&mut self, node: NodeId, change: rf_text::Change, text_changed: bool) -> Vec<Action> {
        // (a textarea that is as large as its text measures the property)
        let eager = !self.is_textarea(node) || self.frame.layout(node).is_some_and(|l| l.style.text.bits & rf_core::style::TextStyle::FIELD_CONTENT != 0);
        self.frame.fields.edited(&mut self.ctx, node, change, text_changed, eager);
        self.frame.repaint_node(node);
        // the user edited a field autofill filled in: no longer `:autofill`
        if text_changed && self.ctx.get_set(node, atoms::AUTOFILLED) == Some(&Value::Bool(true)) {
            let _ = self.ctx.set(node, atoms::AUTOFILLED, false);
        }
        self.handler(node, atoms::ON_CHANGE, "change").into_iter().collect()
    }

    /// Add an edit to the undo history of `node` (`version`: of the field's
    /// buffer before the edit).
    pub(crate) fn record(&mut self, node: NodeId, version: u64, step: Step) {
        if self.input.history.len() > 32 && !self.input.history.contains_key(&node) {
            self.input.history.retain(|n, _| self.ctx.node(*n).is_some());
        }
        let h = self.input.history.entry(node).or_default();
        if h.version != version {
            *h = History { version, ..History::default() };
        }
        h.redo.clear();
        let merged = !h.sealed
            && match h.undo.last_mut() {
                Some(last) if last.kind == step.kind => match step.kind {
                    // typing on where the last typing ended
                    Kind::Typing if step.removed.is_empty() && last.at + last.inserted.len() == step.at => {
                        last.inserted.push_rich(&step.inserted);
                        true
                    }
                    // Backspace just before the last deletion
                    Kind::Delete if step.at + step.removed.len() == last.at => {
                        let mut r = step.removed.clone();
                        r.push_rich(&last.removed);
                        last.removed = r;
                        last.at = step.at;
                        true
                    }
                    // Delete at the same place
                    Kind::Delete if step.at == last.at => {
                        last.removed.push_rich(&step.removed);
                        true
                    }
                    // the next composition (or its commit) in place of the last
                    Kind::Compose if step.at == last.at && step.removed.len() == last.inserted.len() => {
                        last.inserted = step.inserted.clone();
                        true
                    }
                    _ => false,
                },
                _ => false,
            };
        if merged && h.undo.last().is_some_and(|l| l.removed.is_empty() && l.inserted.is_empty()) {
            // a composition taken away changed nothing
            h.undo.pop();
        } else if !merged {
            h.undo.push(step);
            if h.undo.len() > UNDO_LIMIT {
                h.undo.remove(0);
            }
        }
        h.sealed = false;
    }

    /// Undo (Ctrl+Z) or redo: take back the last step, or do it again.
    pub(crate) fn undo(&mut self, redo: bool) -> Vec<Action> {
        let Some(e) = self.edit_state().filter(|e| !self.is_readonly(e.node)) else { return Vec::new() };
        let version = self.field(e.node).version;
        let Some(h) = self.input.history.get_mut(&e.node).filter(|h| h.version == version) else { return Vec::new() };
        let Some(s) = (if redo { h.redo.pop() } else { h.undo.pop() }) else { return Vec::new() };
        h.sealed = true;
        let (gone, put) = if redo { (&s.removed, &s.inserted) } else { (&s.inserted, &s.removed) };
        let change = self.field(e.node).doc.replace(s.at, s.at + gone.len(), put);
        let sel = if redo { (s.at + put.len(), s.at + put.len()) } else { s.before };
        if let Some(h) = self.input.history.get_mut(&e.node) {
            if redo { h.undo.push(s) } else { h.redo.push(s) }
        }
        self.input.edit = Some(EditState { caret: sel.0, anchor: sel.1, goal_x: None, unit: Unit::Char, reveal: true, upstream: false, ..e });
        self.field_changed(e.node, change, true)
    }

    /// Keys while a field is being edited. Returns actions (change, submit).
    pub(crate) fn edit_key(&mut self, key: &Key, mods: Modifiers) -> Vec<Action> {
        let Some(e) = self.edit_state() else { return Vec::new() };
        let multi = self.is_textarea(e.node);
        let (a, b) = e.selection();
        let word = mods.ctrl || mods.alt;
        // in a password, word moves go to the ends: they would tell where the words are
        let password = self.is_password(e.node);
        let prev_word = |t: &str, i| if password { 0 } else { prev_word(t, i) };
        let next_word = |t: &str, i| if password { t.len() } else { next_word(t, i) };
        let ctrl = |c: char| mods.ctrl && matches!(key, Key::Char(k) if k.eq_ignore_ascii_case(&c));
        // copy, cut, paste, select all, undo and redo: the keys of the
        // platform (clipboard.rs); the clipboard keys only when the UI
        // serves them (else they are the app's)
        // (Shift+Delete with nothing selected deletes, as Delete does)
        if let Some(cmd) = self.edit_command_of(key, mods).filter(|_| !(*key == Key::Delete && a == b)) {
            if cmd.uses_clipboard() && !self.clipboard_keys() {
                return Vec::new();
            }
            return self.field_command(cmd);
        }
        if self.field(e.node).rich {
            let style = [('b', FieldStyle::Bold), ('i', FieldStyle::Italic), ('u', FieldStyle::Underline)].into_iter().find(|&(c, _)| ctrl(c));
            if let Some((_, style)) = style {
                self.field_toggle_style(e.node, style);
                return self.handler(e.node, atoms::ON_CHANGE, "change").into_iter().collect();
            }
        }
        match key {
            Key::Escape => {
                self.stop_edit();
                return Vec::new();
            }
            Key::Enter | Key::Tab if multi && !(*key == Key::Enter && mods.ctrl) => {
                let (s, kind) = if *key == Key::Enter { ("\n", Kind::Other) } else { ("\t", Kind::Typing) };
                let s = self.fit_max_length(e.node, (a, b), s);
                if s.is_empty() && a == b {
                    return Vec::new();
                }
                let t = self.styled(&e, a, s);
                return self.replace(e, (a, b), &t, kind);
            }
            Key::Enter => return self.handler(e.node, atoms::ON_SUBMIT, "submit").into_iter().collect(),
            Key::Backspace | Key::Delete => {
                let doc = self.doc_view(e.node);
                let (from, to) = if a != b {
                    (a, b)
                } else if *key == Key::Backspace {
                    (if word { near1(&doc, a, prev_word) } else { near1(&doc, a, prev) }, a)
                } else {
                    (a, if word { near1(&doc, a, next_word) } else { near1(&doc, a, next) })
                };
                drop(doc);
                if from == to {
                    return Vec::new();
                }
                return self.replace(e, (from, to), &RichText::default(), if a != b { Kind::Other } else { Kind::Delete });
            }
            _ => {}
        }
        let vertical = matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
        if vertical || (matches!(key, Key::Home | Key::End) && !mods.ctrl) {
            self.fresh_layout();
        }
        let len = self.doc_view(e.node).len();
        let mut goal_x = None;
        let mut upstream = false;
        let (caret, anchor) = match key {
            Key::Left if a != b && !mods.shift => (a, a),
            Key::Right if a != b && !mods.shift => (b, b),
            Key::Left => (if word { near1(&self.doc_view(e.node), e.caret, prev_word) } else { near1(&self.doc_view(e.node), e.caret, prev) }, e.anchor),
            Key::Right => (if word { near1(&self.doc_view(e.node), e.caret, next_word) } else { near1(&self.doc_view(e.node), e.caret, next) }, e.anchor),
            Key::Home if mods.ctrl => (0, e.anchor),
            Key::End if mods.ctrl => (len, e.anchor),
            Key::Home | Key::End => {
                let (to, up) = self.line_edge(&e, *key == Key::End);
                upstream = up;
                (to, e.anchor)
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let (to, gx, up) = self.vertical(&e, key);
                goal_x = gx;
                upstream = up;
                (to, e.anchor)
            }
            _ => return Vec::new(),
        };
        let anchor = if mods.shift { anchor } else { caret };
        let s = EditState { caret, anchor, goal_x, upstream, unit: Unit::Char, reveal: true, ..e };
        self.seal_history(e.node);
        if s != e {
            self.input.edit = Some(s);
            self.frame.repaint();
        }
        Vec::new()
    }

    /// Home and End: the start or end of the visual line of the caret.
    /// End on a wrapped line goes to its end, and the caret stays there
    /// (`upstream`) instead of showing at the start of the next line.
    fn line_edge(&self, e: &EditState, end: bool) -> (usize, bool) {
        let line = self.field_text(e.node).and_then(|b| b.line_of(self.caret_offset(e), e.upstream));
        match line {
            Some(ln) if end => (self.text_offset(e.node, ln.end), ln.soft),
            Some(ln) => (self.text_offset(e.node, ln.start), false),
            None if end => (self.doc_view(e.node).len(), false),
            None => (0, false),
        }
    }

    /// Up, Down, PageUp and PageDown: the place one line or one view above or
    /// below, at the x the caret keeps. Past the first or last line: the
    /// start or end of the text. A page also scrolls the view by a page.
    fn vertical(&mut self, e: &EditState, key: &Key) -> (usize, Option<f32>, bool) {
        let up = matches!(key, Key::Up | Key::PageUp);
        let len = self.doc_view(e.node).len();
        let (Some(b), Some(view)) = (self.field_text(e.node), self.frame.layout(e.node).map(|l| l.content.height)) else {
            return (if up { 0 } else { len }, None, false);
        };
        let (x, top, h) = b.caret_at(self.caret_offset(e), e.upstream);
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
        let (to, upstream) = if y < 0.0 {
            (0, false)
        } else if y >= b.height {
            (len, false)
        } else {
            let (i, upstream) = b.hit(gx, y);
            (self.text_offset(e.node, i), upstream)
        };
        (to, Some(gx), upstream)
    }

    /// Tab types a tab in the edited field (a textarea with `tab-inserts`).
    pub(crate) fn tab_inserts(&self) -> bool {
        self.input.edit.is_some_and(|e| self.is_textarea(e.node) && self.ctx.get(e.node, atoms::TAB_INSERTS) == Ok(Value::Bool(true)))
    }

    /// After a move or an edit, scroll the field so the caret is in view
    /// (after layout). Other scrolling (the wheel) leaves the caret alone.
    pub(crate) fn edit_scroll_into_view(&mut self) {
        self.rich_reveal(); // the caret of an editable node (rich/)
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
            Some(b) => self.caret_in(&b, &e),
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
    pub(crate) fn handler(&self, node: NodeId, prop: Atom, event: &'static str) -> Option<Action> {
        let name = self.handler_of(node, prop)?;
        Some(Action { name, event, node, target: node, x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, button: crate::PointerButton::Primary, key: None, mods: Modifiers::default(), payload: Value::Null, ..Default::default() })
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
        assert_eq!(fit(&TextBuffer::new("é"), 1), 0);
    }

    #[test]
    fn moves_look_at_the_paragraphs_near_the_caret() {
        // the window grows until the answer is inside it
        let doc = TextBuffer::new("one two



three");
        assert_eq!(near1(&doc, 10, prev_word), 4, "back over three empty lines to the word");
        assert_eq!(near1(&doc, 7, next_word), 16, "on over the empty lines");
        assert_eq!(near(&doc, 12, word_at), (11, 16));
        assert_eq!(near(&doc, 9, line_at), (9, 9));
        assert_eq!(near1(&doc, 8, prev), 7);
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
