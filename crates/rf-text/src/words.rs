//! Word boundaries for caret moves and double clicks, shared by text
//! fields and the code editor. A character is a grapheme cluster: the
//! caret never stops inside one.

use crate::grapheme;

/// Start of the character before `i`. A character here is what a reader
/// sees as one: a grapheme cluster (a letter with its marks, an emoji
/// sequence like a family or a flag).
pub fn prev(text: &str, i: usize) -> usize {
    grapheme::prev_boundary(text, i)
}

/// End of the character at `i`.
pub fn next(text: &str, i: usize) -> usize {
    grapheme::next_boundary(text, i)
}

/// Word moves and double clicks see three kinds of characters: spaces,
/// word characters (letters, digits, `_`) and the rest (punctuation, emoji).
pub fn class(c: char) -> u8 {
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
pub fn prev_word(text: &str, i: usize) -> usize {
    // (an offset from an older text can be past the end or inside a character)
    let mut i = crate::grapheme::floor_boundary(text, i);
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
pub fn next_word(text: &str, i: usize) -> usize {
    let mut i = crate::grapheme::floor_boundary(text, i);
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
pub fn word_at(text: &str, i: usize) -> (usize, usize) {
    let i = crate::grapheme::floor_boundary(text, i);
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
