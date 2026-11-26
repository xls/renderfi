//! What the program asks of the terminal beyond the screen: the clipboard
//! (OSC 52), the kitty keyboard protocol flags, and queries the terminal
//! answers (XTVERSION, DECRQM, default colors, XTSMGRAPHICS).

use super::Screen;
use crate::graphics::base64;
use crate::parser::Params;

/// Name and version in the XTVERSION answer. timg picks the kitty
/// graphics protocol when the name holds "kitty", so the answer says so.
pub const NAME: &str = "vterm";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Most kitty keyboard flag sets kept on each screen's stack.
const KEYBOARD_STACK: usize = 16;

/// What the program may do with the clipboard (OSC 52).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardPolicy {
    /// Programs may set the clipboard.
    pub write: bool,
    /// Programs may read the clipboard. Off by default: a program (or a
    /// file shown with `cat`) could read secrets from it.
    pub read: bool,
    /// The most bytes of text a program may set.
    pub max_bytes: usize,
}

impl Default for ClipboardPolicy {
    fn default() -> Self {
        ClipboardPolicy { write: true, read: false, max_bytes: 1 << 20 }
    }
}

/// A clipboard request of the program, for the app to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardRequest {
    /// Put `text` on the clipboard. `target` is OSC 52's selection
    /// letter: `c` clipboard, `p` primary, `s` selection (as xterm).
    Set { target: u8, text: String },
    /// Send the clipboard's text back with [`Screen::clipboard_reply`].
    Get { target: u8 },
}

/// An OSC 52 string being received.
pub(super) struct Osc52 {
    target: u8,
    data: Vec<u8>,
    b64: base64::Decoder,
    /// Raw payload bytes seen (to spot "?").
    raw: usize,
    query: bool,
    too_big: bool,
}

impl Screen {
    // ---- clipboard -------------------------------------------------------------

    pub fn set_clipboard_policy(&mut self, policy: ClipboardPolicy) {
        self.clipboard_policy = policy;
    }

    pub fn clipboard_policy(&self) -> ClipboardPolicy {
        self.clipboard_policy
    }

    /// Clipboard requests since the last call.
    pub fn take_clipboard_requests(&mut self) -> Vec<ClipboardRequest> {
        std::mem::take(&mut self.clipboard)
    }

    /// The answer to [`ClipboardRequest::Get`]: the clipboard's text goes
    /// back to the program (`OSC 52 ; target ; base64 ST`).
    pub fn clipboard_reply(&mut self, target: u8, text: &str) {
        let target = if target.is_ascii_alphanumeric() { target as char } else { 'c' };
        let s = format!("\x1b]52;{target};{}\x1b\\", base64::encode(text.as_bytes()));
        self.report(&s);
    }

    pub(super) fn osc52_start(&mut self, target: &[u8]) -> bool {
        // the first of the selection letters, as xterm uses
        let target = target.iter().copied().find(|b| b"cpqs01234567".contains(b)).unwrap_or(b'c');
        self.osc52 = Some(Osc52 { target, data: Vec::new(), b64: base64::Decoder::new(), raw: 0, query: false, too_big: false });
        true
    }

    pub(super) fn osc52_payload(&mut self, bytes: &[u8]) {
        // one byte over the limit shows that the text is too long
        let limit = self.clipboard_policy.max_bytes.saturating_add(1);
        let Some(o) = &mut self.osc52 else { return };
        if o.raw == 0 && bytes.first() == Some(&b'?') {
            o.query = true;
        }
        o.raw += bytes.len();
        if !o.too_big && !o.b64.feed(bytes, &mut o.data, limit) {
            o.too_big = true;
        }
    }

    pub(super) fn osc52_end(&mut self, aborted: bool) {
        let Some(mut o) = self.osc52.take() else { return };
        if aborted {
            return;
        }
        let policy = self.clipboard_policy;
        if o.query && o.raw == 1 {
            if policy.read {
                self.clipboard.push(ClipboardRequest::Get { target: o.target });
            }
            return;
        }
        o.b64.finish(&mut o.data, policy.max_bytes.saturating_add(1));
        if !policy.write || o.too_big || o.data.len() > policy.max_bytes || o.b64.is_bad() {
            return;
        }
        let text = String::from_utf8_lossy(&o.data).into_owned();
        self.clipboard.push(ClipboardRequest::Set { target: o.target, text });
    }

    // ---- kitty keyboard protocol -------------------------------------------

    /// `CSI > flags u`, `CSI < n u`, `CSI = flags ; mode u`, `CSI ? u`.
    pub(super) fn keyboard_csi(&mut self, marker: u8, p: &Params) {
        let stack = &mut self.keyboard[self.alt_active as usize];
        match marker {
            b'>' => {
                if stack.len() >= KEYBOARD_STACK {
                    stack.remove(0);
                }
                stack.push(self.modes.keyboard);
                self.modes.keyboard = (p.get(0) & 31) as u8;
            }
            b'<' => {
                for _ in 0..p.get_or(0, 1) {
                    match stack.pop() {
                        Some(f) => self.modes.keyboard = f,
                        None => {
                            self.modes.keyboard = 0;
                            break;
                        }
                    }
                }
            }
            b'=' => {
                let f = (p.get(0) & 31) as u8;
                self.modes.keyboard = match p.get_or(1, 1) {
                    2 => self.modes.keyboard | f,
                    3 => self.modes.keyboard & !f,
                    _ => f,
                };
            }
            b'?' => {
                let s = format!("\x1b[?{}u", self.modes.keyboard);
                self.report(&s);
            }
            _ => {}
        }
    }

    // ---- queries -----------------------------------------------------------

    /// The theme's colors, for programs that ask (OSC 10, 11, 12): text,
    /// background and cursor as 0xRRGGBB.
    pub fn set_theme_colors(&mut self, fg: u32, bg: u32, cursor: u32) {
        self.theme_colors = [fg, bg, cursor];
    }

    /// `OSC 10/11/12 ; ?`: answer with the color as `rgb:rrrr/gggg/bbbb`.
    pub(super) fn color_query(&mut self, which: u8, bell: bool) {
        let c = self.theme_colors[(which - 10) as usize];
        let ch = |s: u32| (c >> s) & 0xFF;
        let end = if bell { "\x07" } else { "\x1b\\" };
        let s = format!("\x1b]{which};rgb:{:02x}{0:02x}/{:02x}{1:02x}/{:02x}{2:02x}{end}", ch(16), ch(8), ch(0));
        self.report(&s);
    }

    /// XTVERSION (`CSI > q`): `DCS > | name version ST`.
    pub(super) fn version_report(&mut self) {
        let s = format!("\x1bP>|{NAME} {VERSION} (kitty graphics)\x1b\\");
        self.report(&s);
    }

    /// DECRQM (`CSI ? n $ p` and `CSI n $ p`): 1 set, 2 reset, 0 unknown.
    pub(super) fn mode_report(&mut self, private: bool, mode: u16) {
        let m = &self.modes;
        let state = |on: bool| if on { 1 } else { 2 };
        let v = if private {
            match mode {
                1 => state(m.app_cursor),
                6 => state(m.origin),
                7 => state(m.autowrap),
                9 => state(m.mouse == super::MouseMode::Press),
                12 => state(m.cursor_blink),
                25 => state(m.cursor_visible),
                47 | 1047 | 1049 => state(self.alt_active),
                66 => state(m.app_keypad),
                80 => state(!self.sixel_scrolling),
                1000 => state(m.mouse == super::MouseMode::Click),
                1002 => state(m.mouse == super::MouseMode::Drag),
                1003 => state(m.mouse == super::MouseMode::Motion),
                1004 => state(m.focus_events),
                1006 => state(m.mouse_sgr),
                2004 => state(m.bracketed_paste),
                2026 => state(m.synchronized),
                _ => 0,
            }
        } else {
            match mode {
                4 => state(m.insert),
                20 => state(m.newline),
                _ => 0,
            }
        };
        let s = format!("\x1b[{}{mode};{v}$y", if private { "?" } else { "" });
        self.report(&s);
    }

    /// DECRQSS (`DCS $ q name ST`): the current SGR (`m`), cursor style
    /// (` q`) or scroll margins (`r`), as `DCS 1 $ r value name ST`; `DCS 0
    /// $ r ST` for others. Neovim asks for `m` after `CSI 4:3 m` to see if
    /// curly underlines work.
    pub(super) fn setting_report(&mut self, name: &[u8]) {
        let value = match name {
            b"m" => Some(self.sgr_string()),
            b" q" => {
                let shape = match self.modes.cursor_shape {
                    super::CursorShape::Block => 1,
                    super::CursorShape::Underline => 3,
                    super::CursorShape::Bar => 5,
                };
                Some(format!("{}", shape + !self.modes.cursor_blink as u8))
            }
            b"r" => Some(format!("{};{}", self.top + 1, self.bottom + 1)),
            _ => None,
        };
        let s = match value {
            Some(v) => format!("\x1bP1$r{v}{}\x1b\\", String::from_utf8_lossy(name)),
            None => "\x1bP0$r\x1b\\".to_string(),
        };
        self.report(&s);
    }

    /// The current attributes as SGR parameters (`0;1;4:3;38:2::1:2:3`).
    fn sgr_string(&self) -> String {
        use crate::cell::{Color, UnderlineStyle, flags};
        let a = self.cursor.attr;
        let mut parts = vec!["0".to_string()];
        for (f, n) in [(flags::BOLD, "1"), (flags::FAINT, "2"), (flags::ITALIC, "3"), (flags::BLINK, "5"), (flags::INVERSE, "7"), (flags::HIDDEN, "8"), (flags::STRIKE, "9")] {
            if a.has(f) {
                parts.push(n.into());
            }
        }
        if let Some(s) = a.underline() {
            let n = match s {
                UnderlineStyle::Single => 1,
                UnderlineStyle::Double => 2,
                UnderlineStyle::Curly => 3,
                UnderlineStyle::Dotted => 4,
                UnderlineStyle::Dashed => 5,
            };
            parts.push(if n == 1 { "4".into() } else { format!("4:{n}") });
        }
        let color = |c: Color, base: u8, bright: u8, ext: u8| match c {
            Color::Default => None,
            Color::Indexed(i @ 0..=7) if base > 0 => Some(format!("{}", base + i)),
            Color::Indexed(i @ 8..=15) if bright > 0 => Some(format!("{}", bright + i - 8)),
            Color::Indexed(i) => Some(format!("{ext}:5:{i}")),
            Color::Rgb(r, g, b) => Some(format!("{ext}:2::{r}:{g}:{b}")),
        };
        parts.extend(color(a.fg, 30, 90, 38));
        parts.extend(color(a.bg, 40, 100, 48));
        parts.extend(color(self.extra(&a).underline, 0, 0, 58));
        parts.join(";")
    }

    /// XTSMGRAPHICS (`CSI ? item ; action ; value S`): sixel color
    /// registers (item 1) and the largest sixel image (item 2).
    pub(super) fn graphics_attributes(&mut self, p: &Params) {
        let (item, action) = (p.get(0), p.get(1));
        let s = match (item, action) {
            (1, 1 | 4) => "\x1b[?1;0;256S".to_string(),
            (2, 1 | 4) => format!("\x1b[?2;0;{};{}S", crate::graphics::MAX_SIDE, crate::graphics::MAX_SIDE),
            (1 | 2, _) => format!("\x1b[?{item};3;0S"),
            _ => format!("\x1b[?{item};1;0S"),
        };
        self.report(&s);
    }
}
