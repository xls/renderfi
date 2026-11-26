//! Keys and mouse events to the bytes a terminal program expects (xterm
//! conventions).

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
    /// F1 is `F(1)`.
    F(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    /// The xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl (1 = none).
    fn param(self) -> u8 {
        1 + self.shift as u8 + 2 * self.alt as u8 + 4 * self.ctrl as u8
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
        Key::F(_) => {}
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
    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
    const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };
    const ALT: Mods = Mods { shift: false, ctrl: false, alt: true };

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
        assert_eq!(key(Key::Char('c'), Mods { ctrl: true, alt: true, shift: false }), b"\x1b\x03");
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
