//! Text editing for `input` nodes: caret, selection, typing, keys, mouse.
//!
//! The text lives in the node's `text` property and every edit goes through
//! `Context::set`, like any other change. Positions are byte offsets, moved
//! by whole characters (a character and its combining marks move together,
//! as in rf-text).

use crate::input::{Action, Key, Modifiers};
use crate::{NodeId, Ui, atoms};
use rf_core::{Atom, Value};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EditState {
    pub node: NodeId,
    /// Byte offset of the caret.
    pub caret: usize,
    /// Other end of the selection (== caret when nothing is selected).
    pub anchor: usize,
    /// Horizontal scroll so the caret stays visible.
    pub scroll_x: f32,
    /// A mouse drag is extending the selection.
    pub dragging: bool,
}

impl EditState {
    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Start of the character before `i`.
fn prev(text: &str, i: usize) -> usize {
    let mut j = i.min(text.len());
    while let Some(c) = text[..j].chars().next_back() {
        j -= c.len_utf8();
        if !is_mark(c) {
            break;
        }
    }
    j
}

/// End of the character at `i` (with its combining marks).
fn next(text: &str, i: usize) -> usize {
    let mut chars = text[i.min(text.len())..].char_indices();
    match chars.next() {
        None => text.len(),
        Some(_) => {
            for (k, c) in chars {
                if !is_mark(c) {
                    return i + k;
                }
            }
            text.len()
        }
    }
}

fn prev_word(text: &str, mut i: usize) -> usize {
    while i > 0 && text[..i].ends_with(char::is_whitespace) {
        i = prev(text, i);
    }
    while i > 0 && !text[..i].ends_with(char::is_whitespace) {
        i = prev(text, i);
    }
    i
}

fn next_word(text: &str, mut i: usize) -> usize {
    while i < text.len() && text[i..].starts_with(char::is_whitespace) {
        i = next(text, i);
    }
    while i < text.len() && !text[i..].starts_with(char::is_whitespace) {
        i = next(text, i);
    }
    i
}

impl Ui {
    pub(crate) fn is_input(&self, node: NodeId) -> bool {
        self.is_type(node, atoms::INPUT)
    }

    fn text_of(&self, node: NodeId) -> Arc<str> {
        match self.ctx.get_set(node, atoms::TEXT) {
            Some(Value::String(s)) => s.clone(),
            _ => Arc::from(""),
        }
    }

    /// Byte offset under a point, from the last layout.
    fn offset_at(&self, node: NodeId, x: f32, y: f32, scroll_x: f32) -> usize {
        match self.frame.layout(node) {
            Some(l) if !l.placeholder => match &l.text {
                Some(t) => t.hit_test(x - l.content.x + scroll_x, y - l.content.y),
                None => 0,
            },
            _ => 0,
        }
    }

    /// Pointer went down on `hit`: start editing an input, or stop editing.
    pub(crate) fn edit_pointer_down(&mut self, hit: Option<NodeId>, x: f32, y: f32, mods: Modifiers) {
        match hit.filter(|&n| self.is_input(n)) {
            Some(n) => {
                let scroll_x = self.input.edit.filter(|e| e.node == n).map_or(0.0, |e| e.scroll_x);
                let at = self.offset_at(n, x, y, scroll_x);
                let anchor = match self.input.edit {
                    Some(e) if e.node == n && mods.shift => e.anchor,
                    _ => at,
                };
                self.input.edit = Some(EditState { node: n, caret: at, anchor, scroll_x, dragging: true });
            }
            None => self.input.edit = None,
        }
        self.frame.invalidate_paint();
    }

    pub(crate) fn edit_drag(&mut self, x: f32, y: f32) {
        if let Some(e) = self.input.edit.filter(|e| e.dragging) {
            let at = self.offset_at(e.node, x, y, e.scroll_x);
            if at != e.caret {
                self.input.edit = Some(EditState { caret: at, ..e });
                self.frame.invalidate_paint();
            }
        }
    }

    pub(crate) fn edit_pointer_up(&mut self) {
        if let Some(e) = self.input.edit.as_mut() {
            e.dragging = false;
        }
    }

    /// Show an IME composition at the caret (empty clears it). Needs a relayout:
    /// the field's text changes size.
    pub(crate) fn set_preedit(&mut self, text: String) {
        if self.input.edit.is_none() || text == self.input.preedit {
            return;
        }
        self.input.preedit = text;
        self.frame.invalidate();
    }

    /// Where the caret is, in window coordinates (logical): the place for an
    /// input method's candidate window. None when no field is edited.
    pub fn ime_area(&self) -> Option<crate::Rect> {
        let e = self.input.edit?;
        let l = self.frame.layout(e.node)?;
        let t = l.text.as_ref()?;
        let (x, top, h) = if l.placeholder { (0.0, 0.0, t.height) } else { t.caret(e.caret.min(t.text_len)) };
        Some(crate::Rect::new(l.content.x + x - e.scroll_x, l.content.y + top, 2.0, h))
    }

    /// Start editing an input with its whole text selected.
    pub fn start_edit(&mut self, node: NodeId) {
        if !self.is_input(node) {
            return;
        }
        let len = self.text_of(node).len();
        self.input.edit = Some(EditState { node, caret: len, anchor: 0, scroll_x: 0.0, dragging: false });
        self.input.preedit.clear();
        self.frame.invalidate_paint();
    }

    /// Stop editing (the text stays as it is).
    pub fn stop_edit(&mut self) {
        if self.input.edit.take().is_some() {
            self.input.preedit.clear();
            self.frame.invalidate_paint();
        }
    }

    /// The node being edited, if any.
    pub fn editing(&self) -> Option<NodeId> {
        self.input.edit.map(|e| e.node)
    }

    /// Selected byte range of the edited input (empty range = just a caret).
    pub fn selection(&self) -> Option<(NodeId, usize, usize)> {
        self.input.edit.map(|e| {
            let (a, b) = e.selection();
            (e.node, a, b)
        })
    }

    /// The selected text, for copy (the app owns the clipboard).
    pub fn selected_text(&self) -> Option<String> {
        let (n, a, b) = self.selection()?;
        (a < b).then(|| self.text_of(n)[a..b].to_string())
    }

    /// Replace the selection with `s` (typing, paste).
    pub fn insert_text(&mut self, s: &str) -> Vec<Action> {
        let Some(e) = self.input.edit else { return Vec::new() };
        // one line: drop control characters and line breaks
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        let text = self.text_of(e.node);
        let (a, b) = e.selection();
        if clean.is_empty() && a == b {
            return Vec::new();
        }
        let new = format!("{}{}{}", &text[..a], clean, &text[b..]);
        let caret = a + clean.len();
        self.commit_edit(e, new, caret)
    }

    fn commit_edit(&mut self, e: EditState, new: String, caret: usize) -> Vec<Action> {
        let _ = self.ctx.set(e.node, atoms::TEXT, new);
        self.input.edit = Some(EditState { caret, anchor: caret, ..e });
        self.frame.invalidate_paint();
        self.handler(e.node, atoms::ON_CHANGE, "change").into_iter().collect()
    }

    /// Keys while an input is being edited. Returns actions (change, submit).
    pub(crate) fn edit_key(&mut self, key: &Key, mods: Modifiers) -> Vec<Action> {
        let Some(e) = self.input.edit else { return Vec::new() };
        let text = self.text_of(e.node);
        let (a, b) = e.selection();
        let word = mods.ctrl || mods.alt;
        let moved = |to: usize| -> EditState {
            EditState { caret: to, anchor: if mods.shift { e.anchor } else { to }, ..e }
        };
        let new_state = match key {
            Key::Left if a != b && !mods.shift => Some(EditState { caret: a, anchor: a, ..e }),
            Key::Right if a != b && !mods.shift => Some(EditState { caret: b, anchor: b, ..e }),
            Key::Left => Some(moved(if word { prev_word(&text, e.caret) } else { prev(&text, e.caret) })),
            Key::Right => Some(moved(if word { next_word(&text, e.caret) } else { next(&text, e.caret) })),
            Key::Home | Key::Up => Some(moved(0)),
            Key::End | Key::Down => Some(moved(text.len())),
            Key::Char('a') if mods.ctrl => Some(EditState { caret: text.len(), anchor: 0, ..e }),
            Key::Escape => {
                self.input.edit = None;
                self.input.preedit.clear();
                self.frame.invalidate_paint();
                return Vec::new();
            }
            Key::Enter => return self.handler(e.node, atoms::ON_SUBMIT, "submit").into_iter().collect(),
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
                let new = format!("{}{}", &text[..from], &text[to..]);
                return self.commit_edit(e, new, from);
            }
            _ => None,
        };
        if let Some(s) = new_state
            && s != e {
                self.input.edit = Some(s);
                self.frame.invalidate_paint();
            }
        Vec::new()
    }

    /// Keep the caret inside the visible part of the input (after layout).
    pub(crate) fn edit_scroll_into_view(&mut self) {
        let Some(e) = self.input.edit else { return };
        let Some(l) = self.frame.layout(e.node) else {
            self.input.edit = None;
                self.input.preedit.clear(); // the node is gone
            return;
        };
        let (caret_x, width) = match &l.text {
            Some(t) if !l.placeholder => (t.caret(e.caret.min(t.text_len)).0, t.width),
            _ => (0.0, 0.0),
        };
        let view = l.content.width.max(1.0);
        let mut s = e.scroll_x;
        if caret_x - s > view - 2.0 {
            s = caret_x - view + 2.0;
        }
        if caret_x - s < 0.0 {
            s = caret_x;
        }
        s = s.clamp(0.0, (width + 2.0 - view).max(0.0));
        if s != e.scroll_x {
            self.input.edit = Some(EditState { scroll_x: s, ..e });
            self.frame.invalidate_paint();
        }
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
    }
}
