//! How many cells a character takes: 0, 1 or 2.
//!
//! The tables come from `scripts/gen_term_width.py` (East Asian Width and
//! general categories of the Unicode database).

use crate::width_table::{WIDE, ZERO};

/// Cells taken by `c`: 2 for wide (CJK, emoji with emoji presentation),
/// 0 for combining marks and format characters, else 1.
#[inline]
pub fn char_width(c: char) -> usize {
    let cp = c as u32;
    if cp < 0x300 {
        // ASCII and Latin-1: never wide; the soft hyphen is shown
        return 1;
    }
    if in_table(&ZERO, cp) {
        0
    } else if in_table(&WIDE, cp) {
        2
    } else {
        1
    }
}

#[inline]
fn in_table(table: &[(u32, u32)], cp: u32) -> bool {
    if cp < table[0].0 {
        return false;
    }
    table.binary_search_by(|&(lo, hi)| if hi < cp { std::cmp::Ordering::Less } else if lo > cp { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }).is_ok()
}

#[cfg(test)]
mod tests {
    use super::char_width;

    #[test]
    fn widths() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('é'), 1);
        assert_eq!(char_width('─'), 1);
        assert_eq!(char_width('日'), 2);
        assert_eq!(char_width('한'), 2);
        assert_eq!(char_width('ｱ'), 1); // halfwidth katakana
        assert_eq!(char_width('Ａ'), 2); // fullwidth A
        assert_eq!(char_width('😀'), 2);
        assert_eq!(char_width('\u{301}'), 0); // combining acute
        assert_eq!(char_width('\u{200D}'), 0); // zero width joiner
        assert_eq!(char_width('\u{1F1E6}'), 1); // regional indicator: narrow alone
    }
}
