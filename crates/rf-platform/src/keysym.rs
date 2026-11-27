//! X keysym tables. Wayland (xkbcommon) and X11 use the same keysym numbers,
//! so both backends share this file. It has no OS code.

// Only the Linux backends and the tests use these tables.
#![cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]

use crate::Key;

/// Named keys. Returns `None` for keys that should become `Key::Char`.
pub fn named_key(sym: u32) -> Option<Key> {
    Some(match sym {
        0xff0d | 0xff8d => Key::Enter,           // Return, KP_Enter
        0xff09 | 0xfe20 | 0xff89 => Key::Tab,    // Tab, ISO_Left_Tab, KP_Tab
        0xff08 => Key::Backspace,
        0xffff | 0xff9f => Key::Delete,          // Delete, KP_Delete
        0xff1b => Key::Escape,
        0x0020 | 0xff80 => Key::Space,           // space, KP_Space
        0xff51 | 0xff96 => Key::Left,
        0xff52 | 0xff97 => Key::Up,
        0xff53 | 0xff98 => Key::Right,
        0xff54 | 0xff99 => Key::Down,
        0xff50 | 0xff95 => Key::Home,
        0xff57 | 0xff9c => Key::End,
        0xff55 | 0xff9a => Key::PageUp,          // Prior
        0xff56 | 0xff9b => Key::PageDown,        // Next
        0xff63 | 0xff9e => Key::Insert,
        0xffbe..=0xffe0 => Key::F((sym - 0xffbe + 1) as u8), // F1..F35
        0xffe1 | 0xffe2 => Key::Shift,
        0xffe3 | 0xffe4 => Key::Control,
        0xffe7..=0xffea => Key::Alt,              // Meta_L/R, Alt_L/R
        0xffeb | 0xffec => Key::Logo,            // Super_L/R
        _ => return None,
    })
}

/// The character of a keysym, for the keysyms that have a fixed one.
pub fn keysym_char(sym: u32) -> Option<char> {
    match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym), // Latin-1 maps 1:1
        0x0100_0100..=0x0110_ffff => char::from_u32(sym - 0x0100_0000), // Unicode keysyms
        0xffb0..=0xffb9 => char::from_u32(sym - 0xffb0 + '0' as u32), // KP_0..KP_9
        0xffaa => Some('*'),
        0xffab => Some('+'),
        0xffac => Some(','),
        0xffad => Some('-'),
        0xffae => Some('.'),
        0xffaf => Some('/'),
        0xffbd => Some('='),
        _ => None,
    }
}

/// The number pad keys that are [`Key::Numpad`]: the digits and the decimal
/// key, with NumLock on.
pub fn numpad_key(sym: u32) -> Option<Key> {
    match sym {
        0xffb0..=0xffb9 | 0xffac | 0xffae => keysym_char(sym).map(Key::Numpad), // KP_0..KP_9, KP_Separator, KP_Decimal
        _ => None,
    }
}

/// Builds a [`Key`] from two keysyms of one physical key.
///
/// `effective` is the keysym with the current modifiers (Shift+1 gives `!`).
/// `base` is the keysym with no modifiers (`1`). Named keys use `effective`
/// so the keypad follows NumLock; its digits and decimal key use it too and
/// become [`Key::Numpad`]. Characters use `base`, so shortcuts see
/// `Char('1')` plus the shift modifier. `more` converts keysyms that
/// [`keysym_char`] does not know (xkbcommon knows all of them).
pub fn key_from_keysyms(effective: u32, base: u32, more: impl Fn(u32) -> Option<char>) -> Key {
    if let Some(k) = named_key(effective).or_else(|| numpad_key(effective)) {
        return k;
    }
    let to_char = |sym: u32| keysym_char(sym).or_else(|| more(sym)).filter(|c| !c.is_control());
    to_char(base).or_else(|| to_char(effective)).and_then(crate::keycode::char_key).unwrap_or(Key::Unknown(effective))
}

/// True for text that `Event::Text` should carry: not empty, no control codes.
pub fn is_text(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(effective: u32, base: u32) -> Key {
        key_from_keysyms(effective, base, |_| None)
    }

    #[test]
    fn named_keys() {
        assert_eq!(named_key(0xff0d), Some(Key::Enter));
        assert_eq!(named_key(0xff8d), Some(Key::Enter));
        assert_eq!(named_key(0xff1b), Some(Key::Escape));
        assert_eq!(named_key(0xff08), Some(Key::Backspace));
        assert_eq!(named_key(0xffff), Some(Key::Delete));
        assert_eq!(named_key(0xff09), Some(Key::Tab));
        assert_eq!(named_key(0xfe20), Some(Key::Tab));
        assert_eq!(named_key(0x20), Some(Key::Space));
        assert_eq!(named_key(0xff51), Some(Key::Left));
        assert_eq!(named_key(0xff52), Some(Key::Up));
        assert_eq!(named_key(0xff53), Some(Key::Right));
        assert_eq!(named_key(0xff54), Some(Key::Down));
        assert_eq!(named_key(0xff50), Some(Key::Home));
        assert_eq!(named_key(0xff57), Some(Key::End));
        assert_eq!(named_key(0xff55), Some(Key::PageUp));
        assert_eq!(named_key(0xff56), Some(Key::PageDown));
        assert_eq!(named_key(0xff63), Some(Key::Insert));
        assert_eq!(named_key(0xffbe), Some(Key::F(1)));
        assert_eq!(named_key(0xffc9), Some(Key::F(12)));
        assert_eq!(named_key(0xffe0), Some(Key::F(35)));
        assert_eq!(named_key(0xffe1), Some(Key::Shift));
        assert_eq!(named_key(0xffe4), Some(Key::Control));
        assert_eq!(named_key(0xffe9), Some(Key::Alt));
        assert_eq!(named_key(0xffeb), Some(Key::Logo));
        assert_eq!(named_key('a' as u32), None);
    }

    #[test]
    fn chars_are_lowercase_and_unshifted() {
        assert_eq!(key('a' as u32, 'a' as u32), Key::Char('a'));
        assert_eq!(key('A' as u32, 'a' as u32), Key::Char('a'));
        assert_eq!(key('!' as u32, '1' as u32), Key::Char('1'));
        // No base keysym known: fall back to the effective one, lowercased.
        assert_eq!(key('Q' as u32, 0), Key::Char('q'));
        assert_eq!(key(0xe9, 0xe9), Key::Char('é'));
        assert_eq!(key(0x0100_20ac, 0x0100_20ac), Key::Char('€'));
    }

    #[test]
    fn keypad_follows_numlock() {
        // NumLock on: KP_7. NumLock off: KP_Home.
        assert_eq!(key(0xffb7, 0xff95), Key::Numpad('7'));
        assert_eq!(key(0xff95, 0xff95), Key::Home);
        assert_eq!(key(0xffab, 0xffab), Key::Char('+'));
    }

    #[test]
    fn numpad_digits_and_decimal() {
        for d in 0..10u32 {
            // NumLock on: KP_0..KP_9; the base keysym is a navigation key.
            assert_eq!(key(0xffb0 + d, 0xff9e), Key::Numpad(char::from_digit(d, 10).unwrap()));
        }
        assert_eq!(key(0xffae, 0xff9f), Key::Numpad('.')); // KP_Decimal over KP_Delete
        assert_eq!(key(0xffac, 0xff9f), Key::Numpad(',')); // KP_Separator
        assert_eq!(key(0xff9f, 0xff9f), Key::Delete); // NumLock off
        // The digit row stays a plain character.
        assert_eq!(key('7' as u32, '7' as u32), Key::Char('7'));
        // The other keypad keys are plain characters.
        assert_eq!(numpad_key(0xffaa), None); // KP_Multiply
        assert_eq!(numpad_key(0xffaf), None); // KP_Divide
        assert_eq!(numpad_key(0xff8d), None); // KP_Enter
    }

    #[test]
    fn unknown_keys_keep_their_keysym() {
        assert_eq!(key(0xff14, 0xff14), Key::Unknown(0xff14)); // Scroll_Lock
        assert_eq!(key(0x1008ff13, 0x1008ff13), Key::Unknown(0x1008ff13)); // XF86AudioRaiseVolume
        // `more` can supply characters for keysyms outside our table.
        assert_eq!(key_from_keysyms(0x6e1, 0x6c1, |s| (s == 0x6c1).then_some('а')), Key::Char('а'));
    }

    #[test]
    fn text_filter() {
        assert!(is_text("a"));
        assert!(is_text("é€"));
        assert!(!is_text(""));
        assert!(!is_text("\r"));
        assert!(!is_text("\u{7f}"));
        assert!(!is_text("\u{1b}"));
    }
}
