//! The VT parser: Paul Williams' state machine for DEC/ANSI terminals
//! (<https://vt100.net/emu/dec_ansi_parser>), with UTF-8 text.
//!
//! The parser only splits the byte stream into actions (print a character,
//! run a control, dispatch an escape, CSI, OSC or DCS sequence). It knows
//! nothing about what they mean: a [`Perform`] does that.
//!
//! Differences from the original 8-bit machine:
//! - Text is UTF-8. Bytes 0x80..0xFF in the ground state are decoded as
//!   UTF-8 (bad sequences print U+FFFD). 8-bit C1 controls are not used.
//! - In OSC and DCS strings, bytes 0x80..0xFF are kept (UTF-8 titles).
//! - OSC also ends at BEL (0x07), like xterm.
//! - CSI parameters may have sub-parameters split by ':' (`38:2::r:g:b`).

/// Most parameters kept per sequence. Later ones are dropped.
pub const MAX_PARAMS: usize = 32;
/// Most intermediate bytes kept. More make the sequence ignored.
const MAX_INTERMEDIATES: usize = 4;
/// Most bytes kept of one OSC string.
const MAX_OSC: usize = 4096;
/// Most parts (split by ';') of one OSC string.
const MAX_OSC_PARTS: usize = 16;

/// What the parser found. Implemented by the screen (and by tests).
pub trait Perform {
    /// A printable character.
    fn print(&mut self, c: char);
    /// A C0 control (0x00..0x1F) such as `\n`, `\r`, BEL, BS, TAB.
    fn execute(&mut self, byte: u8);
    /// `CSI params intermediates final`. Private markers (`?`, `>`, `<`,
    /// `=`) are in `intermediates`. `ignore`: too many parameters or
    /// intermediates were given.
    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: u8);
    /// `ESC intermediates final`.
    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8);
    /// `OSC string ST` split at ';'. `bell`: it ended with BEL.
    fn osc_dispatch(&mut self, params: &[&[u8]], bell: bool);
    /// Start of a DCS string.
    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: u8) {}
    /// One byte of a DCS string.
    fn put(&mut self, _byte: u8) {}
    /// End of a DCS string.
    fn unhook(&mut self) {}
}

/// CSI/DCS parameters. Each parameter may have sub-parameters (after ':').
#[derive(Clone, Debug, Default)]
pub struct Params {
    values: [u16; MAX_PARAMS],
    /// Bit i: value i is a sub-parameter of the value before it.
    sub: u32,
    len: usize,
}

impl Params {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// All values (parameters and sub-parameters) in order.
    pub fn values(&self) -> &[u16] {
        &self.values[..self.len]
    }
    /// Parameter `i` (0 when missing), counting only main parameters.
    pub fn get(&self, i: usize) -> u16 {
        self.groups().nth(i).map_or(0, |g| g[0])
    }
    /// Parameter `i`, with 0 or missing meaning `default` (as most CSI codes want).
    pub fn get_or(&self, i: usize, default: u16) -> u16 {
        match self.get(i) {
            0 => default,
            v => v,
        }
    }
    /// Each parameter with its sub-parameters: `38:2:1:2:3;1` gives
    /// `[38, 2, 1, 2, 3]` then `[1]`.
    pub fn groups(&self) -> Groups<'_> {
        Groups { p: self, at: 0 }
    }
    fn clear(&mut self) {
        self.len = 0;
        self.sub = 0;
    }
    fn push(&mut self, v: u16, is_sub: bool) -> bool {
        if self.len == MAX_PARAMS {
            return false;
        }
        self.values[self.len] = v;
        if is_sub {
            self.sub |= 1 << self.len;
        }
        self.len += 1;
        true
    }
}

/// Iterator over parameter groups; see [`Params::groups`].
pub struct Groups<'a> {
    p: &'a Params,
    at: usize,
}

impl<'a> Iterator for Groups<'a> {
    type Item = &'a [u16];
    fn next(&mut self) -> Option<&'a [u16]> {
        if self.at >= self.p.len {
            return None;
        }
        let start = self.at;
        self.at += 1;
        while self.at < self.p.len && self.p.sub & (1 << self.at) != 0 {
            self.at += 1;
        }
        Some(&self.p.values[start..self.at])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    DcsEntry,
    DcsParam,
    DcsIntermediate,
    DcsPassthrough,
    DcsIgnore,
    OscString,
    SosPmApcString,
}

/// The parser. Feed it bytes with [`Parser::advance`]; it keeps its state
/// between calls, so sequences may be split anywhere.
pub struct Parser {
    state: State,
    params: Params,
    /// The parameter being read (digits so far), if any digit was seen.
    current: Option<u32>,
    /// The next parameter is a sub-parameter (the last separator was ':').
    current_sub: bool,
    intermediates: [u8; MAX_INTERMEDIATES],
    n_intermediates: usize,
    ignoring: bool,
    osc: Vec<u8>,
    /// Byte offsets in `osc` where each ';' part ends.
    osc_ends: [usize; MAX_OSC_PARTS],
    osc_parts: usize,
    /// UTF-8 decoding: the code point so far and the continuation bytes still needed.
    utf8_cp: u32,
    utf8_need: u8,
    /// The smallest code point allowed for the current sequence (no overlong forms).
    utf8_min: u32,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Parser {
        Parser {
            state: State::Ground,
            params: Params::default(),
            current: None,
            current_sub: false,
            intermediates: [0; MAX_INTERMEDIATES],
            n_intermediates: 0,
            ignoring: false,
            osc: Vec::new(),
            osc_ends: [0; MAX_OSC_PARTS],
            osc_parts: 0,
            utf8_cp: 0,
            utf8_need: 0,
            utf8_min: 0,
        }
    }

    /// Parse `bytes`, calling `p` for each action.
    pub fn advance<P: Perform>(&mut self, p: &mut P, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            if self.state == State::Ground && self.utf8_need == 0 {
                // fast path: a run of printable ASCII
                let start = i;
                while i < bytes.len() && (0x20..0x7F).contains(&bytes[i]) {
                    i += 1;
                }
                for &b in &bytes[start..i] {
                    p.print(b as char);
                }
                if i == bytes.len() {
                    break;
                }
            }
            self.byte(p, bytes[i]);
            i += 1;
        }
    }

    fn byte<P: Perform>(&mut self, p: &mut P, b: u8) {
        if self.utf8_need > 0 {
            if b & 0xC0 == 0x80 {
                self.utf8_cp = (self.utf8_cp << 6) | (b & 0x3F) as u32;
                self.utf8_need -= 1;
                if self.utf8_need == 0 {
                    let ok = self.utf8_cp >= self.utf8_min;
                    p.print(if ok { char::from_u32(self.utf8_cp).unwrap_or('\u{FFFD}') } else { '\u{FFFD}' });
                }
                return;
            }
            // broken sequence: show it, then handle this byte normally
            self.utf8_need = 0;
            p.print('\u{FFFD}');
        }
        // "anywhere" transitions
        match b {
            0x18 | 0x1A => {
                self.leave_string(p, false);
                p.execute(b);
                self.state = State::Ground;
                return;
            }
            0x1B => {
                self.leave_string(p, false);
                self.enter(State::Escape);
                return;
            }
            _ => {}
        }
        match self.state {
            State::Ground => match b {
                0x00..=0x1F => p.execute(b),
                0x20..=0x7E => p.print(b as char),
                0x7F => {}
                _ => self.utf8_start(p, b),
            },
            State::Escape => match b {
                0x00..=0x1F => p.execute(b),
                0x20..=0x2F => {
                    self.collect(b);
                    self.state = State::EscapeIntermediate;
                }
                b'[' => self.enter(State::CsiEntry),
                b']' => self.enter(State::OscString),
                b'P' => self.enter(State::DcsEntry),
                b'X' | b'^' | b'_' => self.state = State::SosPmApcString,
                0x30..=0x7E => {
                    p.esc_dispatch(self.inter(), self.ignoring, b);
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::EscapeIntermediate => match b {
                0x00..=0x1F => p.execute(b),
                0x20..=0x2F => self.collect(b),
                0x30..=0x7E => {
                    p.esc_dispatch(self.inter(), self.ignoring, b);
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::CsiEntry | State::CsiParam => match b {
                0x00..=0x1F => p.execute(b),
                b'0'..=b'9' | b';' | b':' => {
                    self.param(b);
                    self.state = State::CsiParam;
                }
                0x3C..=0x3F if self.state == State::CsiEntry => {
                    self.collect(b);
                    self.state = State::CsiParam;
                }
                0x3C..=0x3F => self.state = State::CsiIgnore,
                0x20..=0x2F => {
                    self.collect(b);
                    self.state = State::CsiIntermediate;
                }
                0x40..=0x7E => self.csi_end(p, b),
                _ => {}
            },
            State::CsiIntermediate => match b {
                0x00..=0x1F => p.execute(b),
                0x20..=0x2F => self.collect(b),
                0x30..=0x3F => self.state = State::CsiIgnore,
                0x40..=0x7E => self.csi_end(p, b),
                _ => {}
            },
            State::CsiIgnore => match b {
                0x00..=0x1F => p.execute(b),
                0x40..=0x7E => self.state = State::Ground,
                _ => {}
            },
            State::DcsEntry | State::DcsParam => match b {
                b'0'..=b'9' | b';' | b':' => {
                    self.param(b);
                    self.state = State::DcsParam;
                }
                0x3C..=0x3F if self.state == State::DcsEntry => {
                    self.collect(b);
                    self.state = State::DcsParam;
                }
                0x3C..=0x3F => self.state = State::DcsIgnore,
                0x20..=0x2F => {
                    self.collect(b);
                    self.state = State::DcsIntermediate;
                }
                0x40..=0x7E => self.dcs_hook(p, b),
                _ => {}
            },
            State::DcsIntermediate => match b {
                0x20..=0x2F => self.collect(b),
                0x30..=0x3F => self.state = State::DcsIgnore,
                0x40..=0x7E => self.dcs_hook(p, b),
                _ => {}
            },
            State::DcsPassthrough => match b {
                0x7F => {}
                _ => p.put(b),
            },
            State::DcsIgnore | State::SosPmApcString => {}
            State::OscString => match b {
                0x07 => {
                    self.osc_end(p, true);
                    self.state = State::Ground;
                }
                0x00..=0x1F => {}
                b';' if self.osc_parts < MAX_OSC_PARTS - 1 => {
                    self.osc_ends[self.osc_parts] = self.osc.len();
                    self.osc_parts += 1;
                }
                _ => {
                    if self.osc.len() < MAX_OSC {
                        self.osc.push(b);
                    }
                }
            },
        }
    }

    /// Leaving an OSC or DCS string because ESC, CAN or SUB came.
    fn leave_string<P: Perform>(&mut self, p: &mut P, bell: bool) {
        match self.state {
            State::OscString => self.osc_end(p, bell),
            State::DcsPassthrough => p.unhook(),
            _ => {}
        }
    }

    fn enter(&mut self, s: State) {
        self.state = s;
        match s {
            State::Escape | State::CsiEntry | State::DcsEntry => {
                self.n_intermediates = 0;
                self.ignoring = false;
                self.params.clear();
                self.current = None;
                self.current_sub = false;
            }
            State::OscString => {
                self.osc.clear();
                self.osc_parts = 0;
            }
            _ => {}
        }
    }

    fn collect(&mut self, b: u8) {
        if self.n_intermediates == MAX_INTERMEDIATES {
            self.ignoring = true;
        } else {
            self.intermediates[self.n_intermediates] = b;
            self.n_intermediates += 1;
        }
    }

    fn inter(&self) -> &[u8] {
        &self.intermediates[..self.n_intermediates]
    }

    fn param(&mut self, b: u8) {
        match b {
            b';' | b':' => {
                self.finish_param();
                self.current_sub = b == b':';
                // a separator means another (maybe empty) parameter follows
                self.current = Some(0);
            }
            _ => {
                let d = (b - b'0') as u32;
                self.current = Some((self.current.unwrap_or(0) * 10 + d).min(u16::MAX as u32));
            }
        }
    }

    fn finish_param(&mut self) {
        let v = self.current.take().unwrap_or(0) as u16;
        if !self.params.push(v, self.current_sub) {
            self.ignoring = true;
        }
    }

    fn finish_params(&mut self) {
        if self.current.is_some() {
            self.finish_param();
        }
    }

    fn csi_end<P: Perform>(&mut self, p: &mut P, b: u8) {
        self.finish_params();
        p.csi_dispatch(&self.params, &self.intermediates[..self.n_intermediates], self.ignoring, b);
        self.state = State::Ground;
    }

    fn dcs_hook<P: Perform>(&mut self, p: &mut P, b: u8) {
        self.finish_params();
        p.hook(&self.params, &self.intermediates[..self.n_intermediates], self.ignoring, b);
        self.state = State::DcsPassthrough;
    }

    fn osc_end<P: Perform>(&mut self, p: &mut P, bell: bool) {
        let mut parts: [&[u8]; MAX_OSC_PARTS] = [&[]; MAX_OSC_PARTS];
        let mut start = 0;
        for (i, part) in parts.iter_mut().enumerate().take(self.osc_parts) {
            let end = self.osc_ends[i].min(self.osc.len());
            *part = &self.osc[start..end];
            start = end;
        }
        parts[self.osc_parts] = &self.osc[start.min(self.osc.len())..];
        p.osc_dispatch(&parts[..=self.osc_parts], bell);
    }

    fn utf8_start<P: Perform>(&mut self, p: &mut P, b: u8) {
        let (need, cp, min) = match b {
            0xC2..=0xDF => (1, (b & 0x1F) as u32, 0x80),
            0xE0..=0xEF => (2, (b & 0x0F) as u32, 0x800),
            0xF0..=0xF4 => (3, (b & 0x07) as u32, 0x10000),
            _ => {
                p.print('\u{FFFD}');
                return;
            }
        };
        self.utf8_need = need;
        self.utf8_cp = cp;
        self.utf8_min = min;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records actions as text, for easy asserts.
    #[derive(Default)]
    struct Log(Vec<String>);

    impl Perform for Log {
        fn print(&mut self, c: char) {
            match self.0.last_mut() {
                Some(s) if s.starts_with('"') => s.insert(s.len() - 1, c),
                _ => self.0.push(format!("\"{c}\"")),
            }
        }
        fn execute(&mut self, b: u8) {
            self.0.push(format!("x{b:02x}"));
        }
        fn csi_dispatch(&mut self, params: &Params, inter: &[u8], ignore: bool, action: u8) {
            let groups: Vec<String> = params.groups().map(|g| g.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(":")).collect();
            self.0.push(format!("CSI {}{}{}{}", String::from_utf8_lossy(inter), groups.join(";"), action as char, if ignore { " ignored" } else { "" }));
        }
        fn esc_dispatch(&mut self, inter: &[u8], _ignore: bool, b: u8) {
            self.0.push(format!("ESC {}{}", String::from_utf8_lossy(inter), b as char));
        }
        fn osc_dispatch(&mut self, params: &[&[u8]], bell: bool) {
            let parts: Vec<String> = params.iter().map(|p| String::from_utf8_lossy(p).into_owned()).collect();
            self.0.push(format!("OSC {}{}", parts.join("|"), if bell { " bel" } else { "" }));
        }
        fn hook(&mut self, params: &Params, inter: &[u8], _ignore: bool, action: u8) {
            self.0.push(format!("DCS {}{:?}{}", String::from_utf8_lossy(inter), params.values(), action as char));
        }
        fn put(&mut self, b: u8) {
            self.0.push(format!("put {}", b as char));
        }
        fn unhook(&mut self) {
            self.0.push("unhook".into());
        }
    }

    fn parse(bytes: &[u8]) -> Vec<String> {
        let mut log = Log::default();
        Parser::new().advance(&mut log, bytes);
        log.0
    }

    #[test]
    fn text_and_controls() {
        assert_eq!(parse(b"ab\r\ncd\x07"), ["\"ab\"", "x0d", "x0a", "\"cd\"", "x07"]);
    }

    #[test]
    fn utf8() {
        assert_eq!(parse("é日😀".as_bytes()), ["\"é日😀\""]);
        // a broken sequence prints U+FFFD and the next byte is kept
        assert_eq!(parse(b"\xE6\x97a"), ["\"\u{FFFD}a\""]);
        // overlong encodings are rejected
        assert_eq!(parse(b"\xE0\x80\xAF"), ["\"\u{FFFD}\""]);
        assert_eq!(parse(b"\xFF"), ["\"\u{FFFD}\""]);
    }

    #[test]
    fn csi() {
        assert_eq!(parse(b"\x1b[1;31m"), ["CSI 1;31m"]);
        assert_eq!(parse(b"\x1b[m"), ["CSI m"]);
        assert_eq!(parse(b"\x1b[;5H"), ["CSI 0;5H"]);
        assert_eq!(parse(b"\x1b[?1049h"), ["CSI ?1049h"]);
        assert_eq!(parse(b"\x1b[38:2::10:20:30m"), ["CSI 38:2:0:10:20:30m"]);
        assert_eq!(parse(b"\x1b[ q"), ["CSI  q"]);
        // a private marker after parameters makes the sequence ignored
        assert_eq!(parse(b"\x1b[1?hX"), ["\"X\""]);
        // C0 controls inside a sequence run at once
        assert_eq!(parse(b"\x1b[1\n2H"), ["x0a", "CSI 12H"]);
    }

    #[test]
    fn csi_split_across_calls() {
        let mut log = Log::default();
        let mut p = Parser::new();
        for b in b"\x1b[12;3" {
            p.advance(&mut log, &[*b]);
        }
        p.advance(&mut log, b"4H");
        assert_eq!(log.0, ["CSI 12;34H"]);
        // and a UTF-8 character split in two
        let mut log = Log::default();
        p.advance(&mut log, b"\xE6\x97");
        p.advance(&mut log, b"\xA5");
        assert_eq!(log.0, ["\"日\""]);
    }

    #[test]
    fn too_many_params() {
        let mut s = b"\x1b[".to_vec();
        for _ in 0..40 {
            s.extend_from_slice(b"1;");
        }
        s.push(b'm');
        assert!(parse(&s)[0].ends_with("m ignored"));
    }

    #[test]
    fn esc() {
        assert_eq!(parse(b"\x1b7\x1b8\x1b(0\x1bM"), ["ESC 7", "ESC 8", "ESC (0", "ESC M"]);
    }

    #[test]
    fn osc() {
        assert_eq!(parse(b"\x1b]0;my title\x07"), ["OSC 0|my title bel"]);
        assert_eq!(parse("\x1b]2;tïtle;x\x1b\\".as_bytes()), ["OSC 2|tïtle|x", "ESC \\"]);
    }

    #[test]
    fn dcs_and_cancel() {
        assert_eq!(parse(b"\x1bP1$qm\x1b\\"), ["DCS $[1]q", "put m", "unhook", "ESC \\"]);
        // CAN aborts a sequence
        assert_eq!(parse(b"\x1b[1\x18A"), ["x18", "\"A\""]);
        // APC strings are skipped
        assert_eq!(parse(b"\x1b_hidden\x1b\\ok"), ["ESC \\", "\"ok\""]);
    }
}
