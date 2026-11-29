//! Options as Intl takes them: names and values, like
//! `{style: "currency", currency: "EUR"}`.
//!
//! [`Options::parse`] reads a JavaScript object literal or JSON (keys
//! with or without quotes, texts in `"` or `'`, numbers, `true`, `false`).
//! The typed option structs of the formatters are made from it, so a C
//! program, a binding and a markup expression pass options the same way.

use std::fmt;

/// One value of an option.
#[derive(Clone, Debug, PartialEq)]
pub enum OptValue {
    Str(String),
    Num(f64),
    Bool(bool),
}

impl fmt::Display for OptValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OptValue::Str(s) => f.write_str(s),
            OptValue::Num(n) => write!(f, "{n}"),
            OptValue::Bool(b) => write!(f, "{b}"),
        }
    }
}

impl From<&str> for OptValue {
    fn from(v: &str) -> Self {
        OptValue::Str(v.to_string())
    }
}
impl From<String> for OptValue {
    fn from(v: String) -> Self {
        OptValue::Str(v)
    }
}
impl From<f64> for OptValue {
    fn from(v: f64) -> Self {
        OptValue::Num(v)
    }
}
impl From<i32> for OptValue {
    fn from(v: i32) -> Self {
        OptValue::Num(v.into())
    }
}
impl From<bool> for OptValue {
    fn from(v: bool) -> Self {
        OptValue::Bool(v)
    }
}

/// Options by name, in the order they were given. A name that comes twice: the last wins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pairs: Vec<(String, OptValue)>,
}

impl Options {
    pub fn new() -> Options {
        Options::default()
    }

    /// Add an option (builder form): `Options::new().with("style", "percent")`.
    pub fn with(mut self, name: &str, value: impl Into<OptValue>) -> Options {
        self.set(name, value);
        self
    }

    pub fn set(&mut self, name: &str, value: impl Into<OptValue>) {
        let value = value.into();
        match self.pairs.iter_mut().find(|(k, _)| k == name) {
            Some(slot) => slot.1 = value,
            None => self.pairs.push((name.to_string(), value)),
        }
    }

    pub fn get(&self, name: &str) -> Option<&OptValue> {
        self.pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    pub fn pairs(&self) -> &[(String, OptValue)] {
        &self.pairs
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// A text option. A number or a bool is turned into text (as JavaScript does).
    pub fn str(&self, name: &str) -> Option<String> {
        self.get(name).map(|v| v.to_string())
    }

    /// A number option. Err when it is no number.
    pub fn num(&self, name: &str) -> Result<Option<f64>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(OptValue::Num(n)) => Ok(Some(*n)),
            Some(OptValue::Str(s)) => s.trim().parse().map(Some).map_err(|_| format!("{name} must be a number, not \"{s}\"")),
            Some(OptValue::Bool(b)) => Ok(Some(f64::from(u8::from(*b)))),
        }
    }

    /// A whole number in `min..=max`. Err when it is out of range (a RangeError in JavaScript).
    pub fn int(&self, name: &str, min: u32, max: u32) -> Result<Option<u32>, String> {
        match self.num(name)? {
            None => Ok(None),
            Some(n) if n.is_finite() && n >= f64::from(min) && n <= f64::from(max) => Ok(Some(n.floor() as u32)),
            Some(n) => Err(format!("{name} is {n}; it must be from {min} to {max}")),
        }
    }

    /// A bool option (a text "false" is false, as in the C API).
    pub fn bool(&self, name: &str) -> Option<bool> {
        self.get(name).map(|v| match v {
            OptValue::Bool(b) => *b,
            OptValue::Num(n) => *n != 0.0,
            OptValue::Str(s) => !s.is_empty() && s != "false",
        })
    }

    /// One of a fixed set of texts. Err names the allowed ones.
    pub fn choice<T: Copy>(&self, name: &str, allowed: &[(&str, T)]) -> Result<Option<T>, String> {
        let Some(v) = self.str(name) else { return Ok(None) };
        match allowed.iter().find(|(k, _)| *k == v) {
            Some((_, t)) => Ok(Some(*t)),
            None => {
                let names: Vec<&str> = allowed.iter().map(|(k, _)| *k).collect();
                Err(format!("{name} is \"{v}\"; it must be one of: {}", names.join(", ")))
            }
        }
    }

    /// Read an object literal: `{style: "currency", currency: 'EUR', maximumFractionDigits: 0}`.
    /// JSON is a part of it. An empty text is no options.
    pub fn parse(text: &str) -> Result<Options, String> {
        let mut p = Parser { s: text.as_bytes(), i: 0, src: text };
        let mut out = Options::new();
        p.ws();
        if p.i == p.s.len() {
            return Ok(out);
        }
        p.expect(b'{')?;
        loop {
            p.ws();
            if p.peek() == Some(b'}') {
                p.i += 1;
                break;
            }
            let key = p.key()?;
            p.ws();
            p.expect(b':')?;
            p.ws();
            let value = p.value()?;
            out.set(&key, value);
            p.ws();
            match p.peek() {
                Some(b',') => p.i += 1,
                Some(b'}') => {
                    p.i += 1;
                    break;
                }
                _ => return Err(p.err("expected ',' or '}'")),
            }
        }
        p.ws();
        if p.i != p.s.len() {
            return Err(p.err("text after the '}'"));
        }
        Ok(out)
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    src: &'a str,
}

impl Parser<'_> {
    fn err(&self, what: &str) -> String {
        format!("options: {what} at character {} of {:?}", self.i + 1, self.src)
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }
    fn expect(&mut self, c: u8) -> Result<(), String> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected '{}'", c as char)))
        }
    }
    fn key(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(b'"' | b'\'') => self.text(),
            Some(c) if c.is_ascii_alphabetic() || c == b'_' || c == b'$' => {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$') {
                    self.i += 1;
                }
                Ok(self.src[start..self.i].to_string())
            }
            _ => Err(self.err("expected a name")),
        }
    }
    fn text(&mut self) -> Result<String, String> {
        let q = self.peek().unwrap_or(b'"');
        self.i += 1;
        let mut out = String::new();
        let rest = &self.src[self.i..];
        let mut chars = rest.char_indices();
        while let Some((k, c)) = chars.next() {
            if c as u32 == u32::from(q) {
                self.i += k + 1;
                return Ok(out);
            }
            if c == '\\' {
                match chars.next() {
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 't')) => out.push('\t'),
                    Some((_, 'u')) => {
                        let hex: String = (0..4).filter_map(|_| chars.next().map(|(_, c)| c)).collect();
                        out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
                    }
                    Some((_, e)) => out.push(e),
                    None => break,
                }
            } else {
                out.push(c);
            }
        }
        Err(self.err("a text that does not end"))
    }
    fn value(&mut self) -> Result<OptValue, String> {
        match self.peek() {
            Some(b'"' | b'\'') => self.text().map(OptValue::Str),
            Some(c) if c.is_ascii_digit() || c == b'-' || c == b'.' || c == b'+' => {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E')) {
                    self.i += 1;
                }
                self.src[start..self.i].parse().map(OptValue::Num).map_err(|_| self.err("not a number"))
            }
            _ => {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                    self.i += 1;
                }
                match &self.src[start..self.i] {
                    "true" => Ok(OptValue::Bool(true)),
                    "false" => Ok(OptValue::Bool(false)),
                    "undefined" | "null" => Ok(OptValue::Str(String::new())),
                    _ => {
                        self.i = start;
                        Err(self.err("expected a text, a number, true or false"))
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_literals_and_json() {
        let o = Options::parse("{style: 'currency', \"currency\": \"EUR\", maximumFractionDigits: 0, useGrouping: false}").unwrap();
        assert_eq!(o.str("style").as_deref(), Some("currency"));
        assert_eq!(o.str("currency").as_deref(), Some("EUR"));
        assert_eq!(o.int("maximumFractionDigits", 0, 100), Ok(Some(0)));
        assert_eq!(o.bool("useGrouping"), Some(false));
        assert!(Options::parse("").unwrap().is_empty());
        assert!(Options::parse("{}").unwrap().is_empty());
        assert!(Options::parse("{style: }").is_err());
        assert!(Options::parse("{style: 'x'").is_err());
        assert!(o.int("maximumFractionDigits", 1, 2).is_err());
        assert!(o.choice("style", &[("decimal", 0), ("percent", 1)]).unwrap_err().contains("decimal, percent"));
    }
}
