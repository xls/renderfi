//! Number / length scanning shared by the path, transform and style parsers.

pub(crate) struct Scanner<'a> {
    pub s: &'a str,
    pub pos: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(s: &'a str) -> Self {
        Scanner { s, pos: 0 }
    }
    pub fn eof(&self) -> bool {
        self.pos >= self.s.len()
    }
    pub fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.pos).copied()
    }
    pub fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0c)) {
            self.pos += 1;
        }
    }
    /// Whitespace with at most one comma.
    pub fn skip_sep(&mut self) {
        self.skip_ws();
        if self.peek() == Some(b',') {
            self.pos += 1;
            self.skip_ws();
        }
    }
    /// Parse a number at the current position (no leading whitespace skipped).
    pub fn number(&mut self) -> Option<f64> {
        let b = self.s.as_bytes();
        let start = self.pos;
        let mut i = start;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let ds = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let mut nd = i - ds;
        if i < b.len() && b[i] == b'.' {
            i += 1;
            let fs = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            nd += i - fs;
        }
        if nd == 0 {
            return None;
        }
        if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
            let mut j = i + 1;
            if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                j += 1;
            }
            let es = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > es {
                i = j;
            }
        }
        let v: f64 = self.s[start..i].parse().ok()?;
        if !v.is_finite() || v.abs() > 1e30 {
            return None;
        }
        self.pos = i;
        Some(v)
    }
    /// Arc flag: a single `0` or `1`.
    pub fn flag(&mut self) -> Option<bool> {
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                Some(false)
            }
            Some(b'1') => {
                self.pos += 1;
                Some(true)
            }
            _ => None,
        }
    }
}

/// Whole-string number.
pub(crate) fn parse_number(s: &str) -> Option<f64> {
    let s = s.trim();
    let mut sc = Scanner::new(s);
    let v = sc.number()?;
    sc.eof().then_some(v)
}

/// A CSS length converted to px (96 dpi). `%` resolves against `pct_base`.
pub(crate) fn length(s: &str, pct_base: f64) -> Option<f64> {
    let s = s.trim();
    let mut sc = Scanner::new(s);
    let v = sc.number()?;
    let unit = s[sc.pos..].to_ascii_lowercase();
    let k = match unit.as_str() {
        "" | "px" => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        "em" => 16.0,
        "ex" => 8.0,
        "%" => return Some(v / 100.0 * pct_base),
        _ => return None,
    };
    Some(v * k)
}
