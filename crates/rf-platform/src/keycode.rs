//! Keys from characters, from Apple virtual key codes and from the names of
//! DOM keyboard events. Shared by the backends; it has no OS code, so its
//! tests run everywhere.

// The macOS table is only used by the macOS backend and the tests, the HID
// table by the iOS backend and the tests, the DOM table by the web backend
// and the tests.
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

/// The [`Key`] of a key by its USB HID usage (keyboard page 0x07), as iOS
/// reports it (`UIKey.keyCode`, `UIKeyboardHIDUsage`). Like the Apple key
/// codes, these name the physical key and are the same on every layout.
/// `typed` is the character the key types on the current layout: it
/// decides between `.` and `,` for the decimal key of the number pad.
/// `None` for keys that type a character (read the character instead).
#[cfg_attr(not(any(target_os = "ios", test)), allow(dead_code))]
pub fn hid_key(usage: u16, typed: Option<char>) -> Option<Key> {
    Some(match usage {
        0x28 | 0x58 => Key::Enter, // Return, keypad Enter
        0x29 => Key::Escape,
        0x2a => Key::Backspace, // "delete" on Apple keyboards
        0x2b => Key::Tab,
        0x2c => Key::Space,
        0x3a..=0x45 => Key::F((usage - 0x3a + 1) as u8),   // F1..F12
        0x68..=0x73 => Key::F((usage - 0x68 + 13) as u8),  // F13..F24
        0x49 => Key::Insert,
        0x4a => Key::Home,
        0x4b => Key::PageUp,
        0x4c => Key::Delete, // forward delete
        0x4d => Key::End,
        0x4e => Key::PageDown,
        0x4f => Key::Right,
        0x50 => Key::Left,
        0x51 => Key::Down,
        0x52 => Key::Up,
        0x59..=0x61 => Key::Numpad(char::from(b'1' + (usage - 0x59) as u8)), // 1..9
        0x62 => Key::Numpad('0'),
        0x63 if typed == Some(',') => Key::Numpad(','),
        0x63 => Key::Numpad('.'),
        0xe0 | 0xe4 => Key::Control,
        0xe1 | 0xe5 => Key::Shift,
        0xe2 | 0xe6 => Key::Alt, // Option
        0xe3 | 0xe7 => Key::Logo, // Command
        _ => return None,
    })
}

/// The [`Key`] of a DOM keyboard event, from its `key` and `code` (the
/// web backend). `key` is what the key types or its name (`"a"`, `"A"`,
/// `"Enter"`, `"ArrowLeft"`); `code` names the physical key (`"KeyA"`,
/// `"Numpad1"`) and is used for the number pad and for keys whose `key`
/// says nothing (`"Dead"`, `"Unidentified"`).
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn web_key(key: &str, code: &str) -> Key {
    let named = match key {
        "Enter" => Key::Enter,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Escape" | "Esc" => Key::Escape,
        "ArrowLeft" => Key::Left,
        "ArrowRight" => Key::Right,
        "ArrowUp" => Key::Up,
        "ArrowDown" => Key::Down,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Insert" => Key::Insert,
        "Shift" => Key::Shift,
        "Control" => Key::Control,
        "Alt" | "AltGraph" => Key::Alt,
        "Meta" | "OS" => Key::Logo,
        _ => Key::Unknown(0),
    };
    if named != Key::Unknown(0) {
        return named;
    }
    if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=24).contains(n)) {
        return Key::F(n);
    }
    let mut chars = key.chars();
    let typed = match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    };
    // the number pad with NumLock on: digits and the decimal key
    if code.starts_with("Numpad")
        && let Some(c) = typed.filter(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
    {
        return Key::Numpad(c);
    }
    if let Some(key) = typed.and_then(char_key) {
        return key;
    }
    // no character: the physical key on a US keyboard
    let from_code = code.strip_prefix("Key").or_else(|| code.strip_prefix("Digit")).and_then(|c| c.chars().next());
    match (from_code, code) {
        (Some(c), _) => Key::Char(c.to_ascii_lowercase()),
        (None, "Space") => Key::Space,
        _ => Key::Unknown(0),
    }
}

/// True when the browser must keep its own handling of a key press (the web
/// backend does not call `preventDefault`):
/// - keys that type text, so the text reaches the hidden text field (and
///   the IME);
/// - paste (Ctrl or Command + V), so the page gets the `paste` event with
///   the clipboard's text and no permission question;
/// - the browser's own keys: reload, the developer tools, full screen.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn web_key_stays(key: &Key, ctrl: bool, shift: bool, alt: bool, logo: bool) -> bool {
    let command = ctrl || logo;
    match key {
        Key::Char('v') if command && !alt => true,
        Key::Char('r') | Key::Char('l') | Key::Char('t') | Key::Char('w') | Key::Char('n') if command => true,
        Key::Char('i') | Key::Char('j') | Key::Char('c') if command && shift => true,
        Key::Char(_) | Key::Numpad(_) | Key::Space => !command,
        Key::F(5) | Key::F(11) | Key::F(12) => true,
        Key::Unknown(_) => true,
        _ => false,
    }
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

    #[test]
    fn web_keys() {
        assert_eq!(web_key("a", "KeyA"), Key::Char('a'));
        assert_eq!(web_key("A", "KeyA"), Key::Char('a'));
        assert_eq!(web_key(" ", "Space"), Key::Space);
        assert_eq!(web_key("Enter", "Enter"), Key::Enter);
        assert_eq!(web_key("Enter", "NumpadEnter"), Key::Enter);
        assert_eq!(web_key("ArrowLeft", "ArrowLeft"), Key::Left);
        assert_eq!(web_key("F12", "F12"), Key::F(12));
        assert_eq!(web_key("Meta", "MetaLeft"), Key::Logo);
        assert_eq!(web_key("1", "Numpad1"), Key::Numpad('1'));
        assert_eq!(web_key(",", "NumpadDecimal"), Key::Numpad(','));
        // NumLock off: the number pad keys are named keys
        assert_eq!(web_key("End", "Numpad1"), Key::End);
        assert_eq!(web_key("+", "NumpadAdd"), Key::Char('+'));
        // a dead key: the physical key
        assert_eq!(web_key("Dead", "KeyE"), Key::Char('e'));
        assert_eq!(web_key("Unidentified", ""), Key::Unknown(0));
    }

    #[test]
    fn web_keys_the_browser_keeps() {
        let stays = |key: Key, ctrl: bool, shift: bool| web_key_stays(&key, ctrl, shift, false, false);
        assert!(stays(Key::Char('a'), false, false), "text goes to the text field");
        assert!(stays(Key::Space, false, false));
        assert!(!stays(Key::Char('a'), true, false), "Ctrl+A is the app's");
        assert!(stays(Key::Char('v'), true, false), "paste");
        assert!(!stays(Key::Char('c'), true, false), "copy is the app's");
        assert!(!stays(Key::Tab, false, false));
        assert!(!stays(Key::Enter, false, false));
        assert!(stays(Key::F(12), false, false));
        assert!(web_key_stays(&Key::Char('v'), false, false, false, true), "Command+V");
    }

    #[test]
    fn hid_usages_name_the_keys() {
        assert_eq!(hid_key(0x28, None), Some(Key::Enter));
        assert_eq!(hid_key(0x2a, None), Some(Key::Backspace));
        assert_eq!(hid_key(0x3a, None), Some(Key::F(1)));
        assert_eq!(hid_key(0x45, None), Some(Key::F(12)));
        assert_eq!(hid_key(0x68, None), Some(Key::F(13)));
        assert_eq!(hid_key(0x50, None), Some(Key::Left));
        assert_eq!(hid_key(0x59, None), Some(Key::Numpad('1')));
        assert_eq!(hid_key(0x62, None), Some(Key::Numpad('0')));
        assert_eq!(hid_key(0x63, Some(',')), Some(Key::Numpad(',')));
        assert_eq!(hid_key(0xe3, None), Some(Key::Logo));
        // a letter types a character: read the character
        assert_eq!(hid_key(0x04, Some('a')), None);
    }
}
