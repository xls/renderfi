//! Windows virtual-key codes (`VK_*`) to [`Key`]. The table has no OS code,
//! so its tests run on every OS.

// Only the Windows backend and the tests use this table.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use crate::Key;

pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
/// Alt.
pub const VK_MENU: u32 = 0x12;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_RCONTROL: u32 = 0xA3;
/// The right Alt key. On many layouts it is AltGr.
pub const VK_RMENU: u32 = 0xA5;
/// The input method took the key; the real key is not known.
pub const VK_PROCESSKEY: u32 = 0xE5;
/// A character injected by another program (`SendInput` with
/// `KEYEVENTF_UNICODE`); the character arrives as `WM_CHAR`.
pub const VK_PACKET: u32 = 0xE7;

/// Named keys. Returns `None` for keys that should become `Key::Char`.
pub fn named_key(vk: u32) -> Option<Key> {
    Some(match vk {
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0D => Key::Enter, // also the keypad's Enter
        0x10 | 0xA0 | 0xA1 => Key::Shift,
        0x11 | 0xA2 | 0xA3 => Key::Control,
        0x12 | 0xA4 | 0xA5 => Key::Alt,
        0x1B => Key::Escape,
        0x20 => Key::Space,
        0x21 => Key::PageUp,   // VK_PRIOR
        0x22 => Key::PageDown, // VK_NEXT
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2D => Key::Insert,
        0x2E => Key::Delete,
        0x5B | 0x5C => Key::Logo,
        0x70..=0x87 => Key::F((vk - 0x70 + 1) as u8), // F1..F24
        _ => return None,
    })
}

/// The number pad keys that are [`Key::Numpad`] (NumLock on): the digits
/// and the decimal key. `base` is the key's character on the layout: it
/// decides between `.` and `,` for the decimal key.
fn numpad_key(vk: u32, base: Option<char>) -> Option<Key> {
    match vk {
        0x60..=0x69 => char::from_u32(vk - 0x60 + '0' as u32).map(Key::Numpad), // VK_NUMPAD0..9
        0x6E => Some(Key::Numpad(if base == Some(',') { ',' } else { '.' })),   // VK_DECIMAL
        _ => None,
    }
}

/// The character of the other keypad keys. With NumLock off Windows sends
/// the navigation keys (`VK_HOME`, ...) for the digits, so the keypad
/// follows NumLock like on Linux.
fn keypad_char(vk: u32) -> Option<char> {
    match vk {
        0x6A => Some('*'),
        0x6B => Some('+'),
        0x6D => Some('-'),
        0x6F => Some('/'),
        _ => None,
    }
}

/// Builds a [`Key`] from a virtual-key code.
///
/// `base` is the key's character on the current layout without modifiers
/// (`MapVirtualKeyW` with `MAPVK_VK_TO_CHAR`), so shortcuts see `Char('1')`
/// plus the shift modifier, like on the other backends. Letters become
/// lowercase. The digits and the decimal key of the number pad become
/// [`Key::Numpad`].
pub fn key_from_vk(vk: u32, base: Option<char>) -> Key {
    if let Some(k) = named_key(vk).or_else(|| numpad_key(vk, base)) {
        return k;
    }
    match keypad_char(vk).or(base).filter(|c| !c.is_control()) {
        Some(' ') => Key::Space,
        Some(c) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
        None => Key::Unknown(vk),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_keys() {
        assert_eq!(named_key(0x0D), Some(Key::Enter));
        assert_eq!(named_key(0x1B), Some(Key::Escape));
        assert_eq!(named_key(0x08), Some(Key::Backspace));
        assert_eq!(named_key(0x2E), Some(Key::Delete));
        assert_eq!(named_key(0x09), Some(Key::Tab));
        assert_eq!(named_key(0x20), Some(Key::Space));
        assert_eq!(named_key(0x25), Some(Key::Left));
        assert_eq!(named_key(0x26), Some(Key::Up));
        assert_eq!(named_key(0x27), Some(Key::Right));
        assert_eq!(named_key(0x28), Some(Key::Down));
        assert_eq!(named_key(0x24), Some(Key::Home));
        assert_eq!(named_key(0x23), Some(Key::End));
        assert_eq!(named_key(0x21), Some(Key::PageUp));
        assert_eq!(named_key(0x22), Some(Key::PageDown));
        assert_eq!(named_key(0x2D), Some(Key::Insert));
        assert_eq!(named_key(0x70), Some(Key::F(1)));
        assert_eq!(named_key(0x7B), Some(Key::F(12)));
        assert_eq!(named_key(0x87), Some(Key::F(24)));
        assert_eq!(named_key(0x88), None);
        assert_eq!(named_key(VK_SHIFT), Some(Key::Shift));
        assert_eq!(named_key(VK_RCONTROL), Some(Key::Control));
        assert_eq!(named_key(VK_RMENU), Some(Key::Alt));
        assert_eq!(named_key(VK_LWIN), Some(Key::Logo));
        assert_eq!(named_key('A' as u32), None);
    }

    #[test]
    fn chars_are_lowercase_and_unshifted() {
        // MapVirtualKeyW gives letters in upper case
        assert_eq!(key_from_vk('A' as u32, Some('A')), Key::Char('a'));
        assert_eq!(key_from_vk('1' as u32, Some('1')), Key::Char('1'));
        // VK_OEM_1 is 'ö' on a German layout
        assert_eq!(key_from_vk(0xBA, Some('Ö')), Key::Char('ö'));
        assert_eq!(key_from_vk(0xBA, Some(';')), Key::Char(';'));
    }

    #[test]
    fn keypad() {
        assert_eq!(key_from_vk(0x67, None), Key::Numpad('7'));
        assert_eq!(key_from_vk(0x6B, Some('+')), Key::Char('+'));
        assert_eq!(key_from_vk(0x6F, None), Key::Char('/'));
    }

    #[test]
    fn numpad_digits_and_decimal() {
        for d in 0..10u32 {
            // MapVirtualKeyW gives the digit as the base character
            let c = char::from_digit(d, 10).unwrap();
            assert_eq!(key_from_vk(0x60 + d, Some(c)), Key::Numpad(c));
        }
        // VK_DECIMAL: the layout decides between '.' and ','
        assert_eq!(key_from_vk(0x6E, Some('.')), Key::Numpad('.'));
        assert_eq!(key_from_vk(0x6E, Some(',')), Key::Numpad(','));
        assert_eq!(key_from_vk(0x6E, None), Key::Numpad('.'));
        // The digit row stays a plain character.
        assert_eq!(key_from_vk('7' as u32, Some('7')), Key::Char('7'));
        // NumLock off: Windows sends the navigation keys.
        assert_eq!(key_from_vk(0x24, None), Key::Home);
    }

    #[test]
    fn unknown_keys_keep_their_code() {
        assert_eq!(key_from_vk(0x91, None), Key::Unknown(0x91)); // Scroll Lock
        assert_eq!(key_from_vk(0xAF, None), Key::Unknown(0xAF)); // volume up
        assert_eq!(key_from_vk(0x14, Some('\u{0}')), Key::Unknown(0x14)); // Caps Lock
    }
}
