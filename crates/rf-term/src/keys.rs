//! Keys and mouse events to the bytes a terminal program expects (xterm
//! conventions), and the kitty keyboard protocol when the program asks
//! for it (see [`encode_key_event`]).

use crate::screen::{Modes, MouseMode};

/// A key, independent of any window system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A character key (lowercase for letters; Shift is in the modifiers).
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// F1 is `F(1)`; up to F35.
    F(u8),
    /// The modifier keys themselves (reported only by the kitty protocol
    /// with "report all keys").
    Shift,
    Ctrl,
    Alt,
    Super,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Super (the Windows or Command key). Only the kitty protocol sends it.
    pub logo: bool,
}

impl Mods {
    /// The xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl (1 = none).
    fn param(self) -> u8 {
        1 + self.shift as u8 + 2 * self.alt as u8 + 4 * self.ctrl as u8
    }
}

/// Press, repeat (the key is held) or release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyAction {
    #[default]
    Press,
    Repeat,
    Release,
}

/// Kitty keyboard protocol flags (`CSI > flags u`).
pub mod kitty {
    /// Escape and keys with Ctrl or Alt send `CSI code ; mods u`, so
    /// Ctrl+I and Tab, or Escape and Alt+[, can be told apart.
    pub const DISAMBIGUATE: u8 = 1;
    /// Repeat and release events too.
    pub const EVENT_TYPES: u8 = 2;
    /// The shifted key as well (`CSI 97:65 ; 2 u` for Shift+a).
    pub const ALTERNATE_KEYS: u8 = 4;
    /// Every key as an escape code, even plain text and lone modifiers.
    pub const ALL_KEYS: u8 = 8;
    /// The text of the key in the escape code (with [`ALL_KEYS`]).
    pub const TEXT: u8 = 16;
}

/// A key event as bytes: the legacy (xterm) encoding of [`encode_key`],
/// or the kitty keyboard protocol when the program turned it on
/// (`modes.keyboard`). Releases are sent only when asked for.
///
/// Plain text keys give nothing (the text comes as text: see
/// [`encode_text`]) unless the program asked for all keys as escape codes.
pub fn encode_key_event(key: Key, mods: Mods, action: KeyAction, modes: &Modes) -> Vec<u8> {
    let flags = modes.keyboard;
    if flags == 0 {
        return if action == KeyAction::Release { Vec::new() } else { encode_key(key, mods, modes) };
    }
    let all = flags & kitty::ALL_KEYS != 0;
    let disambiguate = flags & kitty::DISAMBIGUATE != 0 || all;
    let events = flags & kitty::EVENT_TYPES != 0;
    if action == KeyAction::Release && !events {
        return Vec::new();
    }
    let m = 1 + mods.shift as u32 + 2 * mods.alt as u32 + 4 * mods.ctrl as u32 + 8 * mods.logo as u32;
    let event = match action {
        KeyAction::Press => "",
        KeyAction::Repeat if events => ":2",
        KeyAction::Repeat => "",
        KeyAction::Release => ":3",
    };
    // keys that keep their legacy bytes unless all keys are asked for: no release then
    let legacy = |bytes: Vec<u8>| if action == KeyAction::Release { Vec::new() } else { bytes };
    // CSI code ; mods u (the mods part only when needed)
    let csi_u = |code: String, text: &str| {
        let mut s = format!("\x1b[{code}");
        if m > 1 || !event.is_empty() || !text.is_empty() {
            s += &format!(";{m}{event}");
        }
        if !text.is_empty() {
            s.push(';');
            s += &text.chars().map(|c| (c as u32).to_string()).collect::<Vec<_>>().join(":");
        }
        s.push('u');
        s.into_bytes()
    };
    // CSI 1 ; mods X for letter keys, CSI n ; mods ~ for tilde keys
    let letter = |c: char| if m > 1 || !event.is_empty() { format!("\x1b[1;{m}{event}{c}") } else { format!("\x1b[{c}") }.into_bytes();
    let tilde = |n: u32| if m > 1 || !event.is_empty() { format!("\x1b[{n};{m}{event}~") } else { format!("\x1b[{n}~") }.into_bytes();
    let plain = !mods.ctrl && !mods.alt && !mods.logo;
    match key {
        Key::Char(c) => {
            if !all && plain {
                return Vec::new();
            }
            if !disambiguate {
                return legacy(encode_key(key, mods, modes));
            }
            let mut code = (c as u32).to_string();
            let shifted = if mods.shift { c.to_uppercase().next().filter(|u| *u != c) } else { None };
            if flags & kitty::ALTERNATE_KEYS != 0
                && let Some(u) = shifted
            {
                code += &format!(":{}", u as u32);
            }
            let text = if flags & kitty::TEXT != 0 && all && plain && action != KeyAction::Release {
                match shifted {
                    Some(u) => u.to_string(),
                    None if !mods.shift || !c.is_alphabetic() => c.to_string(),
                    None => String::new(),
                }
            } else {
                String::new()
            };
            csi_u(code, &text)
        }
        Key::Enter | Key::Tab | Key::Backspace => {
            let code = match key {
                Key::Enter => 13,
                Key::Tab => 9,
                _ => 127,
            };
            if !all && (m == 1 || (key == Key::Tab && m == 2 && !disambiguate)) {
                return legacy(encode_key(key, mods, modes));
            }
            csi_u(code.to_string(), "")
        }
        Key::Escape => {
            if !disambiguate && m == 1 {
                return legacy(encode_key(key, mods, modes));
            }
            csi_u("27".into(), "")
        }
        Key::Up => letter('A'),
        Key::Down => letter('B'),
        Key::Right => letter('C'),
        Key::Left => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::F(1) => letter('P'),
        Key::F(2) => letter('Q'),
        Key::F(3) => tilde(13),
        Key::F(4) => letter('S'),
        Key::F(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5]),
        Key::F(n @ 13..=35) => csi_u((57376 + n as u32 - 13).to_string(), ""),
        Key::F(_) => Vec::new(),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::Shift | Key::Ctrl | Key::Alt | Key::Super => {
            if !all {
                return Vec::new();
            }
            let code = match key {
                Key::Shift => 57441,
                Key::Ctrl => 57442,
                Key::Alt => 57443,
                _ => 57444,
            };
            csi_u(code.to_string(), "")
        }
    }
}

/// The bytes for a key press, or an empty list when the key sends nothing
/// (plain printable characters come as text instead: see [`encode_text`]).
///
/// - Arrows, Home and End send `ESC [ x`, or `ESC O x` in application
///   cursor mode; with modifiers `ESC [ 1 ; m x`.
/// - F1-F4 send `ESC O P..S`, F5-F12 `ESC [ n ~`.
/// - Ctrl+letter sends the control byte (Ctrl+A = 0x01), Ctrl+Space NUL.
/// - Alt sends ESC before the key's bytes.
pub fn encode_key(key: Key, mods: Mods, modes: &Modes) -> Vec<u8> {
    let mut out = Vec::new();
    let m = mods.param();
    // letter-style keys: ESC [ x or ESC O x, and ESC [ 1 ; m x with modifiers
    let letter = |out: &mut Vec<u8>, c: u8, app: bool| {
        if m > 1 {
            out.extend_from_slice(format!("\x1b[1;{m}").as_bytes());
        } else {
            out.extend_from_slice(if app { b"\x1bO" } else { b"\x1b[" });
        }
        out.push(c);
    };
    // tilde keys: ESC [ n ~ and ESC [ n ; m ~
    let tilde = |out: &mut Vec<u8>, n: u8| {
        if m > 1 {
            out.extend_from_slice(format!("\x1b[{n};{m}~").as_bytes());
        } else {
            out.extend_from_slice(format!("\x1b[{n}~").as_bytes());
        }
    };
    let app = modes.app_cursor;
    match key {
        Key::Up => letter(&mut out, b'A', app),
        Key::Down => letter(&mut out, b'B', app),
        Key::Right => letter(&mut out, b'C', app),
        Key::Left => letter(&mut out, b'D', app),
        Key::Home => letter(&mut out, b'H', app),
        Key::End => letter(&mut out, b'F', app),
        Key::F(n @ 1..=4) => letter(&mut out, b'P' + (n - 1), true),
        Key::F(n @ 5..=12) => tilde(&mut out, [15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5]),
        Key::F(_) | Key::Shift | Key::Ctrl | Key::Alt | Key::Super => {}
        Key::Insert => tilde(&mut out, 2),
        Key::Delete => tilde(&mut out, 3),
        Key::PageUp => tilde(&mut out, 5),
        Key::PageDown => tilde(&mut out, 6),
        Key::Enter | Key::Tab | Key::Backspace | Key::Escape | Key::Char(_) => {
            let byte = match key {
                Key::Enter => Some(b'\r'),
                Key::Tab if mods.shift => {
                    out.extend_from_slice(b"\x1b[Z");
                    return out;
                }
                Key::Tab => Some(b'\t'),
                Key::Backspace if mods.ctrl => Some(0x08),
                Key::Backspace => Some(0x7F),
                Key::Escape => Some(0x1B),
                Key::Char(c) if mods.ctrl => ctrl_byte(c),
                // plain characters arrive as text, except with Alt
                Key::Char(c) if mods.alt => {
                    let c = if mods.shift { c.to_uppercase().next().unwrap_or(c) } else { c };
                    out.push(0x1B);
                    let mut buf = [0; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                    return out;
                }
                _ => None,
            };
            if let Some(b) = byte {
                if mods.alt {
                    out.push(0x1B);
                }
                out.push(b);
            }
        }
    }
    out
}

/// The control byte for Ctrl+`c`, if there is one.
fn ctrl_byte(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        'A'..='Z' => c as u8 - b'A' + 1,
        ' ' | '@' | '2' => 0,
        '[' | '3' => 0x1B,
        '\\' | '4' => 0x1C,
        ']' | '5' => 0x1D,
        '^' | '6' => 0x1E,
        '_' | '-' | '7' => 0x1F,
        '8' | '?' => 0x7F,
        _ => return None,
    })
}

/// Typed text as bytes (UTF-8).
pub fn encode_text(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

/// Pasted text: newlines become CR (as typed), and in bracketed paste
/// mode the text is wrapped in `ESC [200~` .. `ESC [201~` (with any end
/// marker inside removed, so pasted text cannot end the paste early).
pub fn encode_paste(text: &str, modes: &Modes) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    let mut out = Vec::with_capacity(text.len() + 12);
    if modes.bracketed_paste {
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(text.replace("\x1b[201~", "").as_bytes());
        out.extend_from_slice(b"\x1b[201~");
    } else {
        out.extend_from_slice(text.as_bytes());
    }
    out
}

/// A mouse button for [`encode_mouse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    /// Motion with no button held.
    None,
}

/// What happened to the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseEvent {
    Press,
    Release,
    Motion,
}

/// Report a mouse event at cell (`col`, `row`) (0-based) if the program
/// asked for it: the bytes to send, or nothing. SGR (1006) encoding when
/// enabled, else the old X10 form (limited to 223 columns and rows).
pub fn encode_mouse(button: MouseButton, event: MouseEvent, col: usize, row: usize, mods: Mods, modes: &Modes) -> Vec<u8> {
    let wanted = match (modes.mouse, event) {
        (MouseMode::Off, _) => false,
        (MouseMode::Press, MouseEvent::Press) => true,
        (MouseMode::Press, _) => false,
        (MouseMode::Click, MouseEvent::Motion) => false,
        (MouseMode::Drag, MouseEvent::Motion) => button != MouseButton::None,
        _ => true,
    };
    if !wanted {
        return Vec::new();
    }
    let mut code: u32 = match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::None => 3,
        MouseButton::WheelUp => 64,
        MouseButton::WheelDown => 65,
    };
    if modes.mouse != MouseMode::Press {
        code += 4 * mods.shift as u32 + 8 * mods.alt as u32 + 16 * mods.ctrl as u32;
    }
    if event == MouseEvent::Motion {
        code += 32;
    }
    if modes.mouse_sgr {
        let end = if event == MouseEvent::Release { 'm' } else { 'M' };
        return format!("\x1b[<{code};{};{}{end}", col + 1, row + 1).into_bytes();
    }
    if event == MouseEvent::Release {
        // the old encoding has no button for releases
        code = (code & !3) | 3;
    }
    let pos = |v: usize| (v.min(222) + 33) as u8;
    vec![0x1B, b'[', b'M', (code + 32).min(255) as u8, pos(col), pos(row)]
}

/// Focus change report (mode 1004), or nothing.
pub fn encode_focus(focused: bool, modes: &Modes) -> &'static [u8] {
    match (modes.focus_events, focused) {
        (false, _) => b"",
        (true, true) => b"\x1b[I",
        (true, false) => b"\x1b[O",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: Key, mods: Mods) -> Vec<u8> {
        encode_key(k, mods, &Modes::default())
    }
    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, logo: false };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };
    const ALT: Mods = Mods { alt: true, ..NONE };
    const SHIFT: Mods = Mods { shift: true, ..NONE };

    fn kitty(flags: u8, k: Key, mods: Mods, action: KeyAction) -> String {
        let modes = Modes { keyboard: flags, ..Modes::default() };
        String::from_utf8(encode_key_event(k, mods, action, &modes)).unwrap()
    }

    #[test]
    fn kitty_disambiguate() {
        use KeyAction::*;
        let d = kitty::DISAMBIGUATE;
        // Ctrl+I and Tab differ; Escape is CSI 27 u
        assert_eq!(kitty(d, Key::Char('i'), CTRL, Press), "\x1b[105;5u");
        assert_eq!(kitty(d, Key::Tab, NONE, Press), "\t");
        assert_eq!(kitty(d, Key::Escape, NONE, Press), "\x1b[27u");
        assert_eq!(kitty(d, Key::Char('['), CTRL, Press), "\x1b[91;5u");
        assert_eq!(kitty(d, Key::Char('x'), ALT, Press), "\x1b[120;3u");
        assert_eq!(kitty(d, Key::Enter, SHIFT, Press), "\x1b[13;2u");
        assert_eq!(kitty(d, Key::Tab, SHIFT, Press), "\x1b[9;2u");
        // text keys stay text; no releases without EVENT_TYPES
        assert_eq!(kitty(d, Key::Char('a'), NONE, Press), "");
        assert_eq!(kitty(d, Key::Char('a'), SHIFT, Press), "");
        assert_eq!(kitty(d, Key::Char('i'), CTRL, Release), "");
        // functional keys; modifiers on all of them, Super too
        assert_eq!(kitty(d, Key::Up, NONE, Press), "\x1b[A");
        assert_eq!(kitty(d, Key::Up, Mods { logo: true, ..NONE }, Press), "\x1b[1;9A");
        assert_eq!(kitty(d, Key::F(3), NONE, Press), "\x1b[13~");
        assert_eq!(kitty(d, Key::F(13), NONE, Press), "\x1b[57376u");
        assert_eq!(kitty(d, Key::Delete, CTRL, Press), "\x1b[3;5~");
        assert_eq!(kitty(d, Key::Shift, NONE, Press), "");
    }

    #[test]
    fn kitty_events_all_keys_and_text() {
        use KeyAction::*;
        let f = kitty::DISAMBIGUATE | kitty::EVENT_TYPES;
        assert_eq!(kitty(f, Key::Char('i'), CTRL, Repeat), "\x1b[105;5:2u");
        assert_eq!(kitty(f, Key::Char('i'), CTRL, Release), "\x1b[105;5:3u");
        assert_eq!(kitty(f, Key::Up, NONE, Release), "\x1b[1;1:3A");
        // Enter stays legacy, so its release is not sent
        assert_eq!(kitty(f, Key::Enter, NONE, Release), "");
        let all = kitty::ALL_KEYS | kitty::EVENT_TYPES | kitty::ALTERNATE_KEYS | kitty::TEXT;
        assert_eq!(kitty(all, Key::Char('a'), NONE, Press), "\x1b[97;1;97u");
        assert_eq!(kitty(all, Key::Char('a'), SHIFT, Press), "\x1b[97:65;2;65u");
        assert_eq!(kitty(all, Key::Char('a'), NONE, Release), "\x1b[97;1:3u");
        assert_eq!(kitty(all, Key::Enter, NONE, Press), "\x1b[13u");
        assert_eq!(kitty(all, Key::Shift, SHIFT, Press), "\x1b[57441;2u");
        // legacy stays the default
        assert_eq!(kitty(0, Key::Char('i'), CTRL, Press), "\x09");
        assert_eq!(kitty(0, Key::Char('i'), CTRL, Release), "");
    }

    #[test]
    fn arrows_normal_and_application() {
        assert_eq!(key(Key::Up, NONE), b"\x1b[A");
        assert_eq!(key(Key::Left, NONE), b"\x1b[D");
        let app = Modes { app_cursor: true, ..Modes::default() };
        assert_eq!(encode_key(Key::Up, NONE, &app), b"\x1bOA");
        assert_eq!(encode_key(Key::Home, NONE, &app), b"\x1bOH");
        // with modifiers the CSI form is used in both modes
        assert_eq!(encode_key(Key::Right, CTRL, &app), b"\x1b[1;5C");
        assert_eq!(key(Key::Up, Mods { shift: true, ..NONE }), b"\x1b[1;2A");
    }

    #[test]
    fn function_and_editing_keys() {
        assert_eq!(key(Key::F(1), NONE), b"\x1bOP");
        assert_eq!(key(Key::F(4), NONE), b"\x1bOS");
        assert_eq!(key(Key::F(5), NONE), b"\x1b[15~");
        assert_eq!(key(Key::F(12), NONE), b"\x1b[24~");
        assert_eq!(key(Key::F(5), CTRL), b"\x1b[15;5~");
        assert_eq!(key(Key::Delete, NONE), b"\x1b[3~");
        assert_eq!(key(Key::Insert, NONE), b"\x1b[2~");
        assert_eq!(key(Key::PageUp, NONE), b"\x1b[5~");
        assert_eq!(key(Key::PageDown, NONE), b"\x1b[6~");
        assert_eq!(key(Key::End, NONE), b"\x1b[F");
    }

    #[test]
    fn control_and_alt() {
        assert_eq!(key(Key::Char('c'), CTRL), [3]);
        assert_eq!(key(Key::Char('a'), CTRL), [1]);
        assert_eq!(key(Key::Char(' '), CTRL), [0]);
        assert_eq!(key(Key::Char('['), CTRL), [0x1B]);
        assert_eq!(key(Key::Char('x'), ALT), b"\x1bx");
        assert_eq!(key(Key::Char('x'), Mods { shift: true, ..ALT }), b"\x1bX");
        assert_eq!(key(Key::Char('c'), Mods { ctrl: true, alt: true, ..NONE }), b"\x1b\x03");
        assert_eq!(key(Key::Backspace, NONE), [0x7F]);
        assert_eq!(key(Key::Backspace, ALT), b"\x1b\x7f");
        assert_eq!(key(Key::Enter, NONE), b"\r");
        assert_eq!(key(Key::Tab, Mods { shift: true, ..NONE }), b"\x1b[Z");
        // plain characters come as text
        assert!(key(Key::Char('a'), NONE).is_empty());
    }

    #[test]
    fn paste() {
        let m = Modes::default();
        assert_eq!(encode_paste("a\nb", &m), b"a\rb");
        let bp = Modes { bracketed_paste: true, ..m };
        assert_eq!(encode_paste("x\x1b[201~y", &bp), b"\x1b[200~xy\x1b[201~");
    }

    #[test]
    fn mouse() {
        let off = Modes::default();
        assert!(encode_mouse(MouseButton::Left, MouseEvent::Press, 0, 0, NONE, &off).is_empty());
        let sgr = Modes { mouse: MouseMode::Click, mouse_sgr: true, ..off };
        assert_eq!(encode_mouse(MouseButton::Left, MouseEvent::Press, 4, 9, NONE, &sgr), b"\x1b[<0;5;10M");
        assert_eq!(encode_mouse(MouseButton::Left, MouseEvent::Release, 4, 9, NONE, &sgr), b"\x1b[<0;5;10m");
        assert_eq!(encode_mouse(MouseButton::WheelUp, MouseEvent::Press, 0, 0, CTRL, &sgr), b"\x1b[<80;1;1M");
        // click mode does not report motion; drag mode does while a button is held
        assert!(encode_mouse(MouseButton::Left, MouseEvent::Motion, 1, 1, NONE, &sgr).is_empty());
        let drag = Modes { mouse: MouseMode::Drag, ..sgr };
        assert_eq!(encode_mouse(MouseButton::Left, MouseEvent::Motion, 1, 1, NONE, &drag), b"\x1b[<32;2;2M");
        assert!(encode_mouse(MouseButton::None, MouseEvent::Motion, 1, 1, NONE, &drag).is_empty());
        // X10 encoding
        let x10 = Modes { mouse: MouseMode::Click, ..off };
        assert_eq!(encode_mouse(MouseButton::Left, MouseEvent::Press, 0, 0, NONE, &x10), b"\x1b[M !!");
        assert_eq!(encode_mouse(MouseButton::Left, MouseEvent::Release, 0, 0, NONE, &x10), b"\x1b[M#!!");
    }
}
