//! Input method (IME) pre-edit state, shared by all backends.
//!
//! Each backend reads its own IME protocol and hands every update to
//! [`Preedit::update`]. That function decides which `ImePreedit` and `Text`
//! events the app sees, so the app sees the same order on every OS:
//!
//! 1. `ImePreedit` with empty text, if a pre-edit is shown and text is
//!    committed now (the commit replaces the pre-edit);
//! 2. `Text` with the committed text;
//! 3. `ImePreedit` with the new pre-edit, if it differs from what is shown.

// iOS and Android have no pre-edit yet: marked text needs `UITextInput`
// (docs/platforms/ios.md) and an `InputConnection` (docs/platforms/android.md).
#![cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]

use crate::{Event, WindowId};

/// The pre-edit text that the app shows now.
#[derive(Default, Debug)]
pub struct Preedit {
    text: String,
    cursor: Option<(usize, usize)>,
}

impl Preedit {
    /// Applies one IME update. `commit` is text to insert (may be empty),
    /// `text` the new pre-edit, `cursor` a byte range in `text`. A range that
    /// is out of bounds or splits a character is dropped (no cursor).
    pub fn update(
        &mut self,
        window: WindowId,
        commit: Option<String>,
        text: String,
        cursor: Option<(usize, usize)>,
        out: &mut Vec<Event>,
    ) {
        let cursor = cursor
            .map(|(a, b)| (a.min(b), a.max(b)))
            .filter(|&(a, b)| b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b))
            .filter(|_| !text.is_empty());
        if let Some(commit) = commit.filter(|c| !c.is_empty()) {
            if !self.text.is_empty() {
                self.set(window, String::new(), None, out);
            }
            out.push(Event::Text { window, text: commit });
        }
        if text != self.text || cursor != self.cursor {
            self.set(window, text, cursor, out);
        }
    }

    /// The pre-edit text shown now (empty: none).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Removes the pre-edit (focus lost, IME turned off). Sends an event
    /// only if one was shown.
    pub fn clear(&mut self, window: WindowId, out: &mut Vec<Event>) {
        self.update(window, None, String::new(), None, out);
    }

    fn set(&mut self, window: WindowId, text: String, cursor: Option<(usize, usize)>, out: &mut Vec<Event>) {
        out.push(Event::ImePreedit { window, text: text.clone(), cursor });
        self.text = text;
        self.cursor = cursor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: WindowId = WindowId(7);

    fn pre(text: &str, cursor: Option<(usize, usize)>) -> Event {
        Event::ImePreedit { window: W, text: text.into(), cursor }
    }

    #[test]
    fn typing_then_commit() {
        let mut p = Preedit::default();
        let mut ev = Vec::new();
        p.update(W, None, "ni".into(), Some((2, 2)), &mut ev);
        p.update(W, None, "nih".into(), Some((3, 3)), &mut ev);
        // The same state again sends nothing.
        p.update(W, None, "nih".into(), Some((3, 3)), &mut ev);
        // Commit with no new pre-edit: clear, then text.
        p.update(W, Some("你好".into()), String::new(), None, &mut ev);
        assert_eq!(
            ev,
            vec![
                pre("ni", Some((2, 2))),
                pre("nih", Some((3, 3))),
                pre("", None),
                Event::Text { window: W, text: "你好".into() }
            ]
        );
    }

    #[test]
    fn commit_and_new_preedit_in_one_update() {
        let mut p = Preedit::default();
        let mut ev = Vec::new();
        p.update(W, None, "a".into(), None, &mut ev);
        p.update(W, Some("A".into()), "b".into(), Some((1, 0)), &mut ev);
        assert_eq!(
            ev,
            vec![pre("a", None), pre("", None), Event::Text { window: W, text: "A".into() }, pre("b", Some((0, 1)))]
        );
    }

    #[test]
    fn commit_without_preedit_is_just_text() {
        let mut p = Preedit::default();
        let mut ev = Vec::new();
        p.update(W, Some("x".into()), String::new(), None, &mut ev);
        // An empty commit is nothing.
        p.update(W, Some(String::new()), String::new(), None, &mut ev);
        assert_eq!(ev, vec![Event::Text { window: W, text: "x".into() }]);
    }

    #[test]
    fn bad_cursors_are_dropped() {
        let mut p = Preedit::default();
        let mut ev = Vec::new();
        // Inside the 3-byte character.
        p.update(W, None, "日本".into(), Some((1, 1)), &mut ev);
        // Past the end.
        p.update(W, None, "日".into(), Some((0, 9)), &mut ev);
        // Fine: the whole first character.
        p.update(W, None, "日本".into(), Some((0, 3)), &mut ev);
        assert_eq!(ev, vec![pre("日本", None), pre("日", None), pre("日本", Some((0, 3)))]);
    }

    #[test]
    fn clear_only_when_shown() {
        let mut p = Preedit::default();
        let mut ev = Vec::new();
        p.clear(W, &mut ev);
        assert!(ev.is_empty());
        p.update(W, None, "k".into(), Some((1, 1)), &mut ev);
        p.clear(W, &mut ev);
        p.clear(W, &mut ev);
        assert_eq!(ev, vec![pre("k", Some((1, 1))), pre("", None)]);
    }
}
