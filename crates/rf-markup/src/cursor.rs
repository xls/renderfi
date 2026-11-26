//! A text cursor that tracks 1-based line and column (columns count chars).

use crate::Pos;

#[derive(Clone)]
pub(crate) struct Cursor<'a> {
    pub src: &'a str,
    pub i: usize,
    pub line: u32,
    pub col: u32,
}

impl<'a> Cursor<'a> {
    pub fn new(src: &'a str, base: Pos) -> Cursor<'a> {
        Cursor { src, i: 0, line: base.line.max(1), col: base.col.max(1) }
    }

    pub fn pos(&self) -> Pos {
        Pos { line: self.line, col: self.col }
    }

    pub fn eof(&self) -> bool {
        self.i >= self.src.len()
    }

    pub fn rest(&self) -> &'a str {
        &self.src[self.i..]
    }

    pub fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    pub fn peek_byte(&self) -> Option<u8> {
        self.src.as_bytes().get(self.i).copied()
    }

    pub fn peek_byte_at(&self, n: usize) -> Option<u8> {
        self.src.as_bytes().get(self.i + n).copied()
    }

    pub fn starts_with(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    /// ASCII case-insensitive `starts_with`.
    pub fn starts_with_ci(&self, s: &str) -> bool {
        let r = self.rest().as_bytes();
        r.len() >= s.len() && r[..s.len()].eq_ignore_ascii_case(s.as_bytes())
    }

    pub fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += c.len_utf8();
        match c {
            '\n' => {
                self.line += 1;
                self.col = 1;
            }
            // "\r\n" counts as one line break (the '\n' does the work).
            '\r' if self.peek_byte() == Some(b'\n') => {}
            '\r' => {
                self.line += 1;
                self.col = 1;
            }
            _ => self.col += 1,
        }
        Some(c)
    }

    /// Consume `s` if the input starts with it (must not contain newlines).
    pub fn eat(&mut self, s: &str) -> bool {
        if self.starts_with(s) {
            self.i += s.len();
            self.col += s.chars().count() as u32;
            true
        } else {
            false
        }
    }

    /// Advance to byte offset `target` (on a char boundary), tracking lines.
    pub fn advance_to(&mut self, target: usize) {
        while self.i < target && self.bump().is_some() {}
    }

    /// Skip one CSS `/* */` comment if the cursor is on one. Returns
    /// `Ok(true)` if skipped, or `Err(start)` (cursor at the end) if unclosed.
    pub fn skip_comment(&mut self) -> Result<bool, Pos> {
        if !self.starts_with("/*") {
            return Ok(false);
        }
        let pos = self.pos();
        match self.rest()[2..].find("*/") {
            Some(n) => {
                self.advance_to(self.i + 2 + n + 2);
                Ok(true)
            }
            None => {
                self.advance_to(self.src.len());
                Err(pos)
            }
        }
    }

    /// Skip ASCII whitespace. Returns true if any was skipped.
    pub fn skip_ws(&mut self) -> bool {
        let start = self.i;
        while matches!(self.peek_byte(), Some(b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')) {
            self.bump();
        }
        self.i != start
    }
}

pub(crate) fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

pub(crate) fn diag(pos: Pos, message: impl Into<String>) -> crate::Diagnostic {
    crate::Diagnostic { pos, message: message.into() }
}

/// Most diagnostics a single parse reports.
pub(crate) const MAX_DIAGNOSTICS: usize = 50;
