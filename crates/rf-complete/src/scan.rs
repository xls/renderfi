//! Finds the color values and the numbers of one line of CSS or markup:
//! for color squares before the colors, and for numbers that a drag
//! changes. One line at a time, with no state from other lines, so an
//! editor asks only about the lines it shows.

use crate::{Catalog, Language, Var, color, is_name};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What a [`Span`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpanKind {
    /// A color value: `#rgb`, `rgb()`, `hsl()`, `hwb()`, `oklch()`, a
    /// name, or a `var()` whose value is a color. 0xAARRGGBB.
    Color(u32),
    /// The digits of a number or a length (not its unit).
    Number,
}

/// A range of a line (byte columns).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: SpanKind,
}

/// The functions whose whole call is one color.
const COLOR_FUNCTIONS: [&str; 8] = ["rgb", "rgba", "hsl", "hsla", "hwb", "oklch", "oklab", "color-mix"];

/// Finds the colors and numbers of lines ([`crate::Provider::scanner`]).
#[derive(Clone)]
pub struct Scanner {
    language: Language,
    /// The CSS property names: only the value of a known property is looked at.
    css: Arc<HashSet<String>>,
    /// Attributes of element types that hold a color or a number.
    attrs: Arc<HashSet<String>>,
    /// The custom properties whose values are colors.
    vars: Arc<HashMap<String, u32>>,
}

impl Scanner {
    pub(crate) fn new(language: Language, catalog: &Catalog, vars: &[Var]) -> Scanner {
        let css = catalog.css.iter().map(|p| p.name.clone()).collect();
        let attrs = catalog.types.iter().flat_map(|t| &t.props).filter(|p| matches!(p.kind, "color" | "float" | "int" | "length" | "edges")).map(|p| p.name.clone()).collect();
        let vars = vars.iter().filter_map(|v| v.color.map(|c| (v.name.clone(), c))).collect();
        Scanner { language, css: Arc::new(css), attrs: Arc::new(attrs), vars: Arc::new(vars) }
    }

    pub fn language(&self) -> Language {
        self.language
    }

    /// The color values and numbers of `line`, in order.
    pub fn line(&self, line: &str) -> Vec<Span> {
        let mut out = Vec::new();
        match self.language {
            Language::Css => self.css_line(line, 0, line.len(), &mut out),
            Language::Markup => {
                self.markup_line(line, &mut out);
                // a line of a <style> block
                if !line.contains(['<', '>']) {
                    self.css_line(line, 0, line.len(), &mut out);
                }
            }
        }
        out.sort_by_key(|s| (s.start, s.end));
        let mut end = 0;
        out.retain(|s| {
            let keep = s.start >= end;
            if keep {
                end = s.end;
            }
            keep
        });
        out
    }

    /// The color values of `line` only.
    pub fn colors(&self, line: &str) -> Vec<(usize, usize, u32)> {
        self.line(line).into_iter().filter_map(|s| if let SpanKind::Color(c) = s.kind { Some((s.start, s.end, c)) } else { None }).collect()
    }

    /// CSS in `line[from..to]`: declarations, with rules around them or not.
    fn css_line(&self, line: &str, from: usize, to: usize, out: &mut Vec<Span>) {
        let b = line.as_bytes();
        let (mut start, mut depth, mut i) = (from, 0i32, from);
        while i <= to {
            let c = if i < to { b[i] } else { b';' };
            match c {
                b'"' | b'\'' if i < to => i = skip_string(b, i, to),
                b'(' => depth += 1,
                b')' => depth -= 1,
                b'{' | b'}' | b';' if depth <= 0 || i == to => {
                    // the text before a `{` is a selector
                    if c != b'{' {
                        self.declaration(line, start, i, out);
                    }
                    start = i + 1;
                    depth = 0;
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// One `name: value` in `line[from..to]`, or the rest of a value that
    /// began on a line before (`#fff 0%, #000 100%);`).
    fn declaration(&self, line: &str, from: usize, to: usize, out: &mut Vec<Span>) {
        let text = &line[from..to];
        match text.find(':') {
            Some(colon) => {
                let name = text[..colon].trim();
                if name.starts_with("--") || self.css.contains(name) || self.css.contains(&name.to_ascii_lowercase()) {
                    self.value(line, from + colon + 1, to, out);
                }
            }
            None if text.contains(')') => self.value(line, from, to, out),
            None => {}
        }
    }

    /// The colors and numbers of the CSS value `line[from..to]`.
    fn value(&self, line: &str, from: usize, to: usize, out: &mut Vec<Span>) {
        let b = line.as_bytes();
        let mut i = from;
        while i < to {
            let c = b[i];
            if c == b'"' || c == b'\'' {
                i = skip_string(b, i, to) + 1;
            } else if c == b'#' {
                let mut j = i + 1;
                while j < to && b[j].is_ascii_hexdigit() {
                    j += 1;
                }
                if matches!(j - i - 1, 3 | 4 | 6 | 8)
                    && (j == to || !is_name(b[j]))
                    && let Some(argb) = color::parse(&line[i..j])
                {
                    out.push(Span { start: i, end: j, kind: SpanKind::Color(argb) });
                }
                i = j.max(i + 1);
                while i < to && is_name(b[i]) {
                    i += 1;
                }
            } else if c.is_ascii_alphabetic() || c == b'_' || (c == b'-' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == b'-')) {
                let mut j = i;
                while j < to && is_name(b[j]) {
                    j += 1;
                }
                let word = &line[i..j];
                if j < to && b[j] == b'(' {
                    let close = closing_paren(b, j, to);
                    let call = &line[i..(close + 1).min(to)];
                    let lower = word.to_ascii_lowercase();
                    if COLOR_FUNCTIONS.contains(&lower.as_str()) {
                        if let Some(argb) = color::parse(call) {
                            out.push(Span { start: i, end: i + call.len(), kind: SpanKind::Color(argb) });
                            i += call.len();
                            continue;
                        }
                    } else if lower == "var" {
                        let name = line[j + 1..close.min(to)].split(',').next().unwrap_or("").trim();
                        if let Some(&argb) = self.vars.get(name) {
                            out.push(Span { start: i, end: i + call.len(), kind: SpanKind::Color(argb) });
                        }
                        i += call.len();
                        continue;
                    } else if lower == "url" {
                        i += call.len();
                        continue;
                    }
                    // any other function: look at its arguments
                    i = j + 1;
                } else {
                    if let Some(argb) = named(word) {
                        out.push(Span { start: i, end: j, kind: SpanKind::Color(argb) });
                    }
                    i = j;
                }
            } else if c.is_ascii_digit() || ((c == b'.' || c == b'-' || c == b'+') && number_starts(b, i, from, to)) {
                let mut j = i + usize::from(c == b'-' || c == b'+');
                while j < to && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j + 1 < to && b[j] == b'.' && b[j + 1].is_ascii_digit() {
                    j += 1;
                    while j < to && b[j].is_ascii_digit() {
                        j += 1;
                    }
                }
                // (`1e3` and other odd forms are left alone)
                let unit_end = (j..to).find(|&k| !(is_name(b[k]) || b[k] == b'%')).unwrap_or(to);
                let unit = &line[j..unit_end];
                if line[i..j].parse::<f64>().is_ok() && !unit.contains(|ch: char| ch.is_ascii_digit()) {
                    out.push(Span { start: i, end: j, kind: SpanKind::Number });
                }
                i = unit_end.max(j).max(i + 1);
            } else {
                i += 1;
            }
        }
    }

    /// The attribute values of a markup line.
    fn markup_line(&self, line: &str, out: &mut Vec<Span>) {
        let base = line.as_ptr() as usize;
        for (name, value) in crate::live::attributes(line) {
            let from = value.as_ptr() as usize - base;
            let to = from + value.len();
            if value.starts_with('{') {
                continue; // a binding
            }
            if name == "style" {
                self.css_line(line, from, to, out);
            } else if self.css.contains(name) {
                self.value(line, from, to, out);
            } else if self.attrs.contains(name) {
                // an attribute of some type: only a value that is a color
                // or a number as a whole (the same name can be text elsewhere)
                let t = value.trim();
                let lead = from + (value.len() - value.trim_start().len());
                if let Some(argb) = color::parse(t).filter(|_| !t.is_empty()) {
                    out.push(Span { start: lead, end: lead + t.len(), kind: SpanKind::Color(argb) });
                } else if t.parse::<f64>().is_ok() && !t.contains(['e', 'E', 'n', 'N', 'i', 'I']) {
                    out.push(Span { start: lead, end: lead + t.len(), kind: SpanKind::Number });
                }
            }
        }
    }
}

/// A named color: a whole word, as the engine reads it.
fn named(word: &str) -> Option<u32> {
    if word.len() < 3 || word.len() > 20 || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    color::parse(word)
}

/// Does a number start at the sign or point `b[i]`? Not after a name or a
/// number (`a-1`, `1-2`).
fn number_starts(b: &[u8], i: usize, from: usize, to: usize) -> bool {
    let digit_next = match b[i] {
        b'.' => i + 1 < to && b[i + 1].is_ascii_digit(),
        _ => i + 1 < to && (b[i + 1].is_ascii_digit() || (b[i + 1] == b'.' && i + 2 < to && b[i + 2].is_ascii_digit())),
    };
    digit_next && (i == from || !(is_name(b[i - 1]) || matches!(b[i - 1], b')' | b'%' | b'.')))
}

/// The index of the quote that closes the string starting at `b[i]`
/// (`to - 1` when it does not close).
fn skip_string(b: &[u8], i: usize, to: usize) -> usize {
    let q = b[i];
    let mut j = i + 1;
    while j < to {
        if b[j] == b'\\' {
            j += 1;
        } else if b[j] == q {
            return j;
        }
        j += 1;
    }
    to.saturating_sub(1).max(i)
}

/// The index of the `)` that closes the `(` at `b[open]` (`to` when it
/// does not close on this line).
fn closing_paren(b: &[u8], open: usize, to: usize) -> usize {
    let mut depth = 0;
    for (k, &c) in b.iter().enumerate().take(to).skip(open) {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
            _ => {}
        }
    }
    to
}
