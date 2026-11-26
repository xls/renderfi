//! Text offsets for screen readers: characters (not bytes), and the
//! character, word, sentence and line around an offset.
//!
//! Without a layout, lines are the text's own lines (split at `\n`). With
//! one ([`TextGeometry`]), lines are the lines as drawn, split where the
//! text wraps too, and each character has its box on the screen.

use renderfi::{Rect, TextBlock};
use std::sync::Arc;

/// What to find around an offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Char,
    /// A word and the spaces after it, up to the next word.
    Word,
    /// A sentence and the spaces after it.
    Sentence,
    /// A line with its `\n`.
    Line,
}

pub fn char_count(s: &str) -> usize {
    s.chars().count()
}

/// The text from character `start` to character `end` (clamped).
pub fn slice(s: &str, start: usize, end: usize) -> &str {
    let (a, b) = (byte_of(s, start), byte_of(s, end.max(start)));
    &s[a..b]
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\''
}

/// Like [`range_at`], with the lines as drawn when they are known
/// (`lines`: from [`TextGeometry::lines`]).
pub fn range_in(s: &str, offset: usize, unit: Unit, lines: Option<&[(usize, usize)]>) -> (usize, usize) {
    match (unit, lines) {
        (Unit::Line, Some(lines)) if !lines.is_empty() => {
            let i = lines.partition_point(|l| l.0 <= offset).saturating_sub(1);
            lines[i]
        }
        _ => range_at(s, offset, unit),
    }
}

/// The range `[start, end)` in characters of the unit at `offset`.
pub fn range_at(s: &str, offset: usize, unit: Unit) -> (usize, usize) {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let o = offset.min(n);
    match unit {
        Unit::Char => (o, (o + 1).min(n)),
        Unit::Line => {
            let start = chars[..o].iter().rposition(|&c| c == '\n').map_or(0, |i| i + 1);
            let end = chars[o..].iter().position(|&c| c == '\n').map_or(n, |i| o + i + 1);
            (start, end)
        }
        Unit::Word => {
            // a word starts where a word character follows a non-word one
            let starts = |i: usize| i < n && is_word(chars[i]) && (i == 0 || !is_word(chars[i - 1]));
            let start = (0..=o).rev().find(|&i| starts(i)).unwrap_or(0);
            let end = (o + 1..n).find(|&i| starts(i)).unwrap_or(n);
            (start, end)
        }
        Unit::Sentence => {
            // a sentence ends after . ! ? or a line break, and the spaces after it
            let ends_at = |i: usize| i > 0 && matches!(chars[i - 1], '.' | '!' | '?' | '\n') && (i == n || chars[i].is_whitespace() || chars[i - 1] == '\n');
            let skip_space = |mut i: usize| {
                while i < n && chars[i].is_whitespace() {
                    i += 1;
                }
                i
            };
            let mut start = 0;
            let mut i = 0;
            loop {
                let mut end = i + 1;
                while end < n && !ends_at(end) {
                    end += 1;
                }
                let end = skip_space(end.min(n));
                if o < end || end >= n {
                    return (start, end.max(start));
                }
                start = end;
                i = end;
            }
        }
    }
}

/// Where `new` differs from `old`: (start, removed text, inserted text),
/// in characters. None when they are equal.
pub fn edit_between<'a>(old: &'a str, new: &'a str) -> Option<(usize, &'a str, &'a str)> {
    if old == new {
        return None;
    }
    let prefix: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let (o, n) = (slice(old, prefix, usize::MAX), slice(new, prefix, usize::MAX));
    let suffix = o.chars().rev().zip(n.chars().rev()).take_while(|(a, b)| a == b).count();
    let removed = slice(o, 0, char_count(o) - suffix);
    let inserted = slice(n, 0, char_count(n) - suffix);
    Some((prefix, removed, inserted))
}

/// The byte offset of character `c` (the text's length past the end).
pub fn byte_of(s: &str, c: usize) -> usize {
    s.char_indices().nth(c).map_or(s.len(), |(b, _)| b)
}

/// The character offset of byte `b`.
pub fn char_of(s: &str, b: usize) -> usize {
    s.get(..b.min(s.len())).map_or_else(|| s.char_indices().take_while(|(i, _)| *i < b).count(), |t| t.chars().count())
}

/// Where a node's text is drawn: its laid-out lines and glyphs (shared
/// with the UI, not copied), and the place of the layout's top left corner
/// in window coordinates (logical px). Offsets in and out are characters
/// of the text the layout shows.
#[derive(Clone, Debug)]
pub struct TextGeometry {
    pub x: f32,
    pub y: f32,
    pub block: Arc<TextBlock>,
}

impl PartialEq for TextGeometry {
    fn eq(&self, o: &TextGeometry) -> bool {
        self.x == o.x && self.y == o.y && Arc::ptr_eq(&self.block, &o.block)
    }
}

impl TextGeometry {
    /// The lines as drawn, as character ranges `[start, end)` that cover
    /// the whole text: a line ends where the next one starts, so a line
    /// holds its `\n`, and a wrapped line the space it wraps at.
    pub fn lines(&self, s: &str) -> Vec<(usize, usize)> {
        let mut starts: Vec<usize> = self.block.lines_in(f32::MIN, f32::MAX).map(|(_, l)| char_of(s, l.start)).collect();
        starts.dedup();
        if starts.first() != Some(&0) {
            starts.insert(0, 0);
        }
        let n = char_count(s);
        starts.iter().enumerate().map(|(i, &a)| (a, starts.get(i + 1).copied().unwrap_or(n).max(a))).collect()
    }

    /// The box of character `c`: from its caret place to the next one on
    /// the same line (at the end of a line: to the end of the line).
    pub fn char_rect(&self, s: &str, c: usize) -> Rect {
        let b = &self.block;
        let (at, next) = (byte_of(s, c), byte_of(s, c + 1));
        let (x0, top, h) = b.caret(at);
        let (x1, top1, _) = b.caret(next);
        let w = if top1 == top && next > at {
            (x1 - x0).abs()
        } else {
            b.line_of(at).map_or(0.0, |l| (l.width - x0).max(0.0))
        };
        Rect::new(self.x + x0.min(if top1 == top { x1 } else { x0 }), self.y + top, w, h)
    }

    /// The box around characters `a..b` (one character's box when empty).
    pub fn range_rect(&self, s: &str, a: usize, b: usize) -> Rect {
        let mut r = self.char_rect(s, a);
        for c in a + 1..b {
            let o = self.char_rect(s, c);
            let (x0, y0) = (r.x.min(o.x), r.y.min(o.y));
            let (x1, y1) = ((r.x + r.width).max(o.x + o.width), (r.y + r.height).max(o.y + o.height));
            r = Rect::new(x0, y0, x1 - x0, y1 - y0);
        }
        r
    }

    /// The character drawn at (x, y) in window coordinates, or the nearest
    /// one on the line at that height.
    pub fn offset_at(&self, s: &str, x: f32, y: f32) -> usize {
        let (lx, ly) = (x - self.x, y - self.y);
        let at = self.block.hit_test(lx, ly);
        let c = char_of(s, at);
        // the hit is the nearest caret place: a point left of it is in the character before
        let (cx, top, _) = self.block.caret(at);
        let before = c.checked_sub(1).filter(|&p| cx > lx && self.block.caret(byte_of(s, p)).1 == top);
        before.unwrap_or(c).min(char_count(s).saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str, o: usize, u: Unit) -> &str {
        let (a, b) = range_at(s, o, u);
        slice(s, a, b)
    }

    #[test]
    fn units() {
        let s = "Hello wide world. Again!\nNext line";
        assert_eq!(at(s, 0, Unit::Char), "H");
        assert_eq!(at(s, 2, Unit::Word), "Hello ");
        assert_eq!(at(s, 5, Unit::Word), "Hello ");
        assert_eq!(at(s, 6, Unit::Word), "wide ");
        assert_eq!(at(s, 12, Unit::Word), "world. ");
        assert_eq!(at(s, 3, Unit::Sentence), "Hello wide world. ");
        assert_eq!(at(s, 20, Unit::Sentence), "Again!\n");
        assert_eq!(at(s, 28, Unit::Sentence), "Next line");
        assert_eq!(at(s, 3, Unit::Line), "Hello wide world. Again!\n");
        assert_eq!(at(s, 27, Unit::Line), "Next line");
        assert_eq!(at("", 0, Unit::Word), "");
        assert_eq!(at("", 0, Unit::Sentence), "");
        assert_eq!(at("ab", 9, Unit::Line), "ab");
    }

    #[test]
    fn offsets_are_characters() {
        assert_eq!(slice("héllo", 1, 3), "él");
        assert_eq!(char_count("héllo"), 5);
        assert_eq!(slice("abc", 5, 9), "");
    }

    #[test]
    fn edits() {
        assert_eq!(edit_between("hello", "help"), Some((3, "lo", "p")));
        assert_eq!(edit_between("ab", "aXb"), Some((1, "", "X")));
        assert_eq!(edit_between("aaa", "aa"), Some((2, "a", "")));
        assert_eq!(edit_between("x", "x"), None);
    }
}
