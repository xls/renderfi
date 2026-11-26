//! Text offsets for screen readers: characters (not bytes), and the
//! character, word, sentence and line around an offset.
//!
//! Lines are the text's own lines (split at `\n`); where the layout wraps
//! a long line is not known here.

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
    let byte = |c: usize| s.char_indices().nth(c).map_or(s.len(), |(b, _)| b);
    let (a, b) = (byte(start), byte(end.max(start)));
    &s[a..b]
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\''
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
