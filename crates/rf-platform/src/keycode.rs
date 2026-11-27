//! Keys from characters and from Apple virtual key codes. Shared by the
//! backends; it has no OS code, so its tests run everywhere.

// The macOS table is only used by the macOS backend and the tests.
#![cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]

use crate::Key;

/// The [`Key`] of a key that types `c` with no modifiers: letters are
/// lowercase, the space bar is [`Key::Space`]. `None` for control codes and
/// for Apple's function key characters (U+F700..U+F8FF), which name keys
/// and are not text.
pub fn char_key(c: char) -> Option<Key> {
    match c {
        ' ' => Some(Key::Space),
        c if c.is_control() || is_apple_function_char(c) => None,
        c => Some(Key::Char(c.to_lowercase().next().unwrap_or(c))),
    }
}

/// AppKit reports arrows, F-keys and friends as characters in this
/// private range (`NSUpArrowFunctionKey` = U+F700, ...).
pub fn is_apple_function_char(c: char) -> bool {
    ('\u{f700}'..='\u{f8ff}').contains(&c)
}

/// Named keys by Apple virtual key code (`kVK_*` in Carbon's `Events.h`;
/// `NSEvent.keyCode`). These codes name the physical key and are the same
/// on every keyboard layout. `None` for keys that type a character.
pub fn mac_named_key(code: u16) -> Option<Key> {
    Some(match code {
        0x24 | 0x4c => Key::Enter, // Return, keypad Enter
        0x30 => Key::Tab,
        0x31 => Key::Space,
        0x33 => Key::Backspace, // "delete" on Apple keyboards
        0x75 => Key::Delete,    // forward delete
        0x35 => Key::Escape,
        0x7b => Key::Left,
        0x7c => Key::Right,
        0x7d => Key::Down,
        0x7e => Key::Up,
        0x73 => Key::Home,
        0x77 => Key::End,
        0x74 => Key::PageUp,
        0x79 => Key::PageDown,
        0x72 => Key::Insert, // Help, where PC keyboards have Insert
        0x7a => Key::F(1),
        0x78 => Key::F(2),
        0x63 => Key::F(3),
        0x76 => Key::F(4),
        0x60 => Key::F(5),
        0x61 => Key::F(6),
        0x62 => Key::F(7),
        0x64 => Key::F(8),
        0x65 => Key::F(9),
        0x6d => Key::F(10),
        0x67 => Key::F(11),
        0x6f => Key::F(12),
        0x69 => Key::F(13),
        0x6b => Key::F(14),
        0x71 => Key::F(15),
        0x6a => Key::F(16),
        0x40 => Key::F(17),
        0x4f => Key::F(18),
        0x50 => Key::F(19),
        0x5a => Key::F(20),
        0x38 | 0x3c => Key::Shift,
        0x3b | 0x3e => Key::Control,
        0x3a | 0x3d => Key::Alt,  // Option
        0x37 | 0x36 => Key::Logo, // Command
        _ => return None,
    })
}

/// The number pad keys that are [`Key::Numpad`], by Apple virtual key code
/// (`kVK_ANSI_Keypad0`..`9` and `kVK_ANSI_KeypadDecimal`). `typed` is the
/// character the key types on the current layout: it decides between `.`
/// and `,` for the decimal key. Apple keyboards have no NumLock: these
/// keys always type their character.
pub fn mac_numpad_key(code: u16, typed: Option<char>) -> Option<Key> {
    Some(Key::Numpad(match code {
        0x52..=0x59 => char::from(b'0' + (code - 0x52) as u8), // 0..7
        0x5b => '8',
        0x5c => '9', // 0x5a between them is F20
        0x41 if typed == Some(',') => ',',
        0x41 => '.',
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters() {
        assert_eq!(char_key('a'), Some(Key::Char('a')));
        assert_eq!(char_key('A'), Some(Key::Char('a')));
        assert_eq!(char_key('É'), Some(Key::Char('é')));
        assert_eq!(char_key('1'), Some(Key::Char('1')));
        assert_eq!(char_key(' '), Some(Key::Space));
        assert_eq!(char_key('\r'), None);
        assert_eq!(char_key('\u{f700}'), None);
    }

    #[test]
    fn mac_keys() {
        assert_eq!(mac_named_key(0x24), Some(Key::Enter));
        assert_eq!(mac_named_key(0x33), Some(Key::Backspace));
        assert_eq!(mac_named_key(0x75), Some(Key::Delete));
        assert_eq!(mac_named_key(0x7a), Some(Key::F(1)));
        assert_eq!(mac_named_key(0x6f), Some(Key::F(12)));
        assert_eq!(mac_named_key(0x37), Some(Key::Logo));
        assert_eq!(mac_named_key(0x36), Some(Key::Logo));
        // the A key types a character
        assert_eq!(mac_named_key(0x00), None);
        // every F-key number appears once
        let mut f: Vec<u8> = (0..0x80).filter_map(|c| if let Some(Key::F(n)) = mac_named_key(c) { Some(n) } else { None }).collect();
        f.sort();
        assert_eq!(f, (1..=20).collect::<Vec<u8>>());
    }

    #[test]
    fn mac_numpad() {
        let codes = [0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5b, 0x5c];
        for (d, code) in codes.into_iter().enumerate() {
            let c = char::from_digit(d as u32, 10).unwrap();
            assert_eq!(mac_numpad_key(code, Some(c)), Some(Key::Numpad(c)));
            assert_eq!(mac_named_key(code), None);
        }
        assert_eq!(mac_numpad_key(0x41, Some('.')), Some(Key::Numpad('.')));
        assert_eq!(mac_numpad_key(0x41, Some(',')), Some(Key::Numpad(',')));
        assert_eq!(mac_numpad_key(0x41, None), Some(Key::Numpad('.')));
        // F20 sits between keypad 7 and 8; the 1 key of the digit row and
        // the other keypad keys are not number pad digits
        assert_eq!(mac_numpad_key(0x5a, None), None);
        assert_eq!(mac_numpad_key(0x12, Some('1')), None);
        assert_eq!(mac_numpad_key(0x45, Some('+')), None); // keypad plus
        assert_eq!(mac_numpad_key(0x4c, None), None); // keypad Enter
    }
}
