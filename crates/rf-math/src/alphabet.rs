//! Letters in a math alphabet: the Mathematical Alphanumeric Symbols block
//! of Unicode (U+1D400 to U+1D7FF) and the few letters that live elsewhere.
//!
//! A math font has one glyph per styled letter (italic 𝑥, bold 𝐱, script
//! 𝓍, double-struck 𝕩 ...), so a style is a change of character, not of
//! font.

use crate::tree::Variant;

/// Where the capital and small Latin letters, the digits and the Greek
/// letters of a variant start (0: the block has none).
fn bases(v: Variant) -> (u32, u32, u32) {
    match v {
        Variant::Normal => (0, 0, 0),
        Variant::Bold => (0x1D400, 0x1D7CE, 0x1D6A8),
        Variant::Italic => (0x1D434, 0, 0x1D6E2),
        Variant::BoldItalic => (0x1D468, 0, 0x1D71C),
        Variant::Script => (0x1D49C, 0, 0),
        Variant::BoldScript => (0x1D4D0, 0, 0),
        Variant::Fraktur => (0x1D504, 0, 0),
        Variant::DoubleStruck => (0x1D538, 0x1D7D8, 0),
        Variant::BoldFraktur => (0x1D56C, 0, 0),
        Variant::SansSerif => (0x1D5A0, 0x1D7E2, 0),
        Variant::SansBold => (0x1D5D4, 0x1D7EC, 0x1D756),
        Variant::SansItalic => (0x1D608, 0, 0),
        Variant::SansBoldItalic => (0x1D63C, 0, 0x1D790),
        Variant::Monospace => (0x1D670, 0x1D7F6, 0),
    }
}

/// Places in the block that are empty: the letter was in Unicode before.
const ELSEWHERE: [(u32, char); 24] = [
    (0x1D455, 'ℎ'),
    (0x1D49D, 'ℬ'),
    (0x1D4A0, 'ℰ'),
    (0x1D4A1, 'ℱ'),
    (0x1D4A3, 'ℋ'),
    (0x1D4A4, 'ℐ'),
    (0x1D4A7, 'ℒ'),
    (0x1D4A8, 'ℳ'),
    (0x1D4AD, 'ℛ'),
    (0x1D4BA, 'ℯ'),
    (0x1D4BC, 'ℊ'),
    (0x1D4C4, 'ℴ'),
    (0x1D506, 'ℭ'),
    (0x1D50B, 'ℌ'),
    (0x1D50C, 'ℑ'),
    (0x1D515, 'ℜ'),
    (0x1D51D, 'ℨ'),
    (0x1D53A, 'ℂ'),
    (0x1D53F, 'ℍ'),
    (0x1D545, 'ℕ'),
    (0x1D547, 'ℙ'),
    (0x1D548, 'ℚ'),
    (0x1D549, 'ℝ'),
    (0x1D551, 'ℤ'),
];

/// The place of a Greek letter in a run of 58: capitals, nabla, small
/// letters, partial, and six letter forms.
fn greek_index(c: char) -> Option<u32> {
    Some(match c {
        'Α'..='Ρ' => c as u32 - 0x391,
        'ϴ' => 17,
        'Σ'..='Ω' => c as u32 - 0x3A3 + 18,
        '∇' => 25,
        'α'..='ω' => c as u32 - 0x3B1 + 26,
        '∂' => 51,
        'ϵ' => 52,
        'ϑ' => 53,
        'ϰ' => 54,
        'ϕ' => 55,
        'ϱ' => 56,
        'ϖ' => 57,
        _ => return None,
    })
}

/// `c` in the alphabet `v`. Characters the alphabet does not have stay as
/// they are.
pub fn styled(c: char, v: Variant) -> char {
    let (latin, digits, greek) = bases(v);
    let code = match c {
        'A'..='Z' if latin != 0 => latin + (c as u32 - 'A' as u32),
        'a'..='z' if latin != 0 => latin + 26 + (c as u32 - 'a' as u32),
        '0'..='9' if digits != 0 => digits + (c as u32 - '0' as u32),
        _ => match greek_index(c) {
            Some(i) if greek != 0 => greek + i,
            _ => return c,
        },
    };
    match ELSEWHERE.iter().find(|e| e.0 == code) {
        Some(e) => e.1,
        None => char::from_u32(code).unwrap_or(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_greek() {
        assert_eq!(styled('x', Variant::Italic), '𝑥');
        assert_eq!(styled('A', Variant::Italic), '𝐴');
        assert_eq!(styled('h', Variant::Italic), 'ℎ', "Planck's constant was there first");
        assert_eq!(styled('x', Variant::Bold), '𝐱');
        assert_eq!(styled('7', Variant::Bold), '𝟕');
        assert_eq!(styled('R', Variant::DoubleStruck), 'ℝ');
        assert_eq!(styled('A', Variant::DoubleStruck), '𝔸');
        assert_eq!(styled('1', Variant::DoubleStruck), '𝟙');
        assert_eq!(styled('L', Variant::Script), 'ℒ');
        assert_eq!(styled('A', Variant::Script), '𝒜');
        assert_eq!(styled('g', Variant::Fraktur), '𝔤');
        assert_eq!(styled('a', Variant::Monospace), '𝚊');
        assert_eq!(styled('α', Variant::Italic), '𝛼');
        assert_eq!(styled('ω', Variant::Italic), '𝜔');
        assert_eq!(styled('Γ', Variant::Italic), '𝛤');
        assert_eq!(styled('Σ', Variant::Bold), '𝚺');
        assert_eq!(styled('∂', Variant::Italic), '𝜕');
        assert_eq!(styled('ϕ', Variant::BoldItalic), '𝝓');
        // what an alphabet lacks stays
        assert_eq!(styled('x', Variant::Normal), 'x');
        assert_eq!(styled('5', Variant::Italic), '5');
        assert_eq!(styled('α', Variant::Script), 'α');
        assert_eq!(styled('+', Variant::Bold), '+');
    }
}
