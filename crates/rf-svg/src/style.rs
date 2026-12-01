//! Presentation properties, the `style` attribute, `<style>` rules,
//! custom properties (`var()`) and inheritance.

use crate::color::{Col, parse_color};
use crate::num::{length, parse_number};
use crate::xml::Element;
use crate::{Anchor, FillRule, LineCap, LineJoin};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PaintSpec {
    None,
    Color(u32),
    Current,
    /// `url(#id)` with an optional fallback.
    Url(String, Option<Box<PaintSpec>>),
    /// `var(--name)` that the SVG does not set, with an optional fallback.
    Var(String, Option<Box<PaintSpec>>),
}

/// The inherited properties of one element.
#[derive(Clone)]
pub(crate) struct Style {
    pub fill: PaintSpec,
    pub fill_opacity: f64,
    pub fill_rule: FillRule,
    pub clip_rule: FillRule,
    pub stroke: PaintSpec,
    pub stroke_width: f64,
    pub stroke_opacity: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter: f64,
    pub dash: Vec<f32>,
    pub dash_offset: f64,
    pub color: u32,
    pub visible: bool,
    pub stroke_first: bool,
    /// `marker-start`, `marker-mid`, `marker-end`: ids.
    pub markers: [Option<String>; 3],
    pub font_size: f64,
    pub font_family: String,
    pub font_weight: u16,
    /// `letter-spacing` in user units (0: normal).
    pub letter_spacing: f64,
    pub italic: bool,
    pub anchor: Anchor,
    /// Custom properties (`--name: value`) set inside the SVG.
    pub vars: Vec<(String, String)>,
}

/// How deep `var()` lookups nest inside one value (a chain of variables
/// that name each other).
const MAX_VAR_DEPTH: usize = 16;
/// Most `var()` lookups for one value in all. Without it, a property
/// that names another one 8 times, 15 levels deep, asks for 8^15 lookups.
const MAX_VAR_LOOKUPS: usize = 1024;
/// The longest text one value may become through `var()`, with all the
/// text made on the way (the limit of the UI's own CSS, rf-markup).
const MAX_VALUE_LEN: usize = 64 * 1024;

/// What is left of the limits while one value is substituted.
struct VarBudget {
    lookups: usize,
    bytes: usize,
}

impl VarBudget {
    /// One more lookup; false when there are none left.
    fn lookup(&mut self) -> bool {
        self.lookups = self.lookups.saturating_sub(1);
        self.lookups > 0
    }

    /// `n` more bytes of text; false when over the limit.
    fn take(&mut self, n: usize) -> bool {
        if n > self.bytes {
            self.bytes = 0;
            return false;
        }
        self.bytes -= n;
        true
    }
}

impl Style {
    pub fn initial() -> Style {
        Style {
            fill: PaintSpec::Color(0xff00_0000),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            clip_rule: FillRule::NonZero,
            stroke: PaintSpec::None,
            stroke_width: 1.0,
            stroke_opacity: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter: 4.0,
            dash: Vec::new(),
            dash_offset: 0.0,
            color: 0xff00_0000,
            visible: true,
            stroke_first: false,
            markers: [None, None, None],
            font_size: 16.0,
            font_family: String::new(),
            font_weight: 400,
            letter_spacing: 0.0,
            italic: false,
            anchor: Anchor::Start,
            vars: Vec::new(),
        }
    }

    /// Apply the declarations of one element (in cascade order): custom
    /// properties first, then the rest with `var()` resolved.
    pub fn apply_all(&mut self, props: &[(String, String)], pct_base: f64) {
        for (k, v) in props {
            if k.starts_with("--") {
                match self.vars.iter_mut().find(|(n, _)| n == k) {
                    Some(slot) => slot.1 = v.trim().to_string(),
                    None => self.vars.push((k.clone(), v.trim().to_string())),
                }
            }
        }
        for (k, v) in props {
            if k.starts_with("--") {
                continue;
            }
            if v.contains("var(") {
                match self.substitute(v, 0) {
                    Subst::Text(t) => self.apply(k, &t, pct_base),
                    Subst::Host(name, fallback) => {
                        if k == "fill" || k == "stroke" {
                            let fb = fallback.and_then(|f| parse_paint(&f)).map(Box::new);
                            let p = PaintSpec::Var(name, fb);
                            if k == "fill" {
                                self.fill = p;
                            } else {
                                self.stroke = p;
                            }
                        } else if let Some(f) = fallback {
                            self.apply(k, &f, pct_base);
                        }
                    }
                    Subst::Invalid => {}
                }
            } else {
                self.apply(k, v, pct_base);
            }
        }
    }

    /// Replace `var()` in `v` with the custom properties set inside the
    /// SVG. A value that is one `var()` of a property the SVG does not set
    /// becomes `Host`: the UI may know it.
    ///
    /// The work has a limit: a property that names another one several
    /// times makes the text longer at every level, so the count of
    /// lookups and the length of the result are bounded
    /// (`MAX_VAR_LOOKUPS`, `MAX_VALUE_LEN`). A value over a limit is
    /// not valid, like one that names a property without a value.
    pub fn substitute(&self, v: &str, depth: usize) -> Subst {
        self.substitute_within(v, depth, &mut VarBudget { lookups: MAX_VAR_LOOKUPS, bytes: MAX_VALUE_LEN })
    }

    fn substitute_within(&self, v: &str, depth: usize, budget: &mut VarBudget) -> Subst {
        if depth > MAX_VAR_DEPTH {
            return Subst::Invalid;
        }
        let t = v.trim();
        if let Some((name, fallback, rest)) = split_var(t)
            && rest.trim().is_empty()
            && t.starts_with("var(")
        {
            if !budget.lookup() {
                return Subst::Invalid;
            }
            return match self.vars.iter().rev().find(|(n, _)| *n == name) {
                Some((_, val)) => self.substitute_within(val, depth + 1, budget),
                None => match fallback {
                    Some(f) => match self.substitute_within(f, depth + 1, budget) {
                        Subst::Text(f) => Subst::Host(name.to_string(), Some(f)),
                        _ => Subst::Host(name.to_string(), None),
                    },
                    None => Subst::Host(name.to_string(), None),
                },
            };
        }
        // var() inside a longer value: only the SVG's own properties
        let mut out = String::new();
        let mut rest = t;
        while let Some(i) = rest.find("var(") {
            if !budget.take(i) || !budget.lookup() {
                return Subst::Invalid;
            }
            out.push_str(&rest[..i]);
            let Some((name, fallback, after)) = split_var(&rest[i..]) else { return Subst::Invalid };
            let val = match self.vars.iter().rev().find(|(n, _)| *n == name) {
                Some((_, val)) => val.as_str(),
                None => match fallback {
                    Some(f) => f,
                    None => return Subst::Invalid,
                },
            };
            match self.substitute_within(val, depth + 1, budget) {
                // (the bytes of `s` are counted where they were made)
                Subst::Text(s) => out.push_str(&s),
                _ => return Subst::Invalid,
            }
            rest = after;
        }
        if !budget.take(rest.len()) {
            return Subst::Invalid;
        }
        out.push_str(rest);
        Subst::Text(out)
    }

    /// Apply one declaration. Unknown names and bad values are ignored.
    pub fn apply(&mut self, name: &str, val: &str, pct_base: f64) {
        let v = val.trim();
        if v == "inherit" {
            return;
        }
        match name {
            "fill" => {
                if let Some(p) = parse_paint(v) {
                    self.fill = p;
                }
            }
            "stroke" => {
                if let Some(p) = parse_paint(v) {
                    self.stroke = p;
                }
            }
            "fill-opacity" => {
                if let Some(o) = parse_opacity(v) {
                    self.fill_opacity = o;
                }
            }
            "stroke-opacity" => {
                if let Some(o) = parse_opacity(v) {
                    self.stroke_opacity = o;
                }
            }
            "fill-rule" | "clip-rule" => {
                let r = match v {
                    "evenodd" => FillRule::EvenOdd,
                    "nonzero" => FillRule::NonZero,
                    _ => return,
                };
                if name == "fill-rule" {
                    self.fill_rule = r;
                } else {
                    self.clip_rule = r;
                }
            }
            "stroke-width" => {
                if let Some(w) = length(v, pct_base).filter(|w| *w >= 0.0) {
                    self.stroke_width = w;
                }
            }
            "stroke-linecap" => match v {
                "butt" => self.cap = LineCap::Butt,
                "round" => self.cap = LineCap::Round,
                "square" => self.cap = LineCap::Square,
                _ => {}
            },
            "stroke-linejoin" => match v {
                "miter" | "miter-clip" | "arcs" => self.join = LineJoin::Miter,
                "round" => self.join = LineJoin::Round,
                "bevel" => self.join = LineJoin::Bevel,
                _ => {}
            },
            "stroke-miterlimit" => {
                if let Some(m) = parse_number(v).filter(|m| *m >= 1.0) {
                    self.miter = m;
                }
            }
            "stroke-dasharray" => {
                if let Some(d) = parse_dashes(v, pct_base) {
                    self.dash = d;
                }
            }
            "stroke-dashoffset" => {
                if let Some(o) = length(v, pct_base) {
                    self.dash_offset = o;
                }
            }
            "color" => {
                if let Some(Col::Rgba(c)) = parse_color(v) {
                    self.color = c;
                }
            }
            "visibility" => match v {
                "hidden" | "collapse" => self.visible = false,
                "visible" => self.visible = true,
                _ => {}
            },
            "paint-order" => {
                // the first of fill and stroke that is named decides
                let first = v.split_ascii_whitespace().find(|t| *t == "fill" || *t == "stroke");
                self.stroke_first = v != "normal" && first == Some("stroke");
            }
            "marker-start" | "marker-mid" | "marker-end" | "marker" => {
                let id = if v == "none" { None } else { url_id(v).map(str::to_string) };
                if v != "none" && id.is_none() {
                    return;
                }
                match name {
                    "marker-start" => self.markers[0] = id,
                    "marker-mid" => self.markers[1] = id,
                    "marker-end" => self.markers[2] = id,
                    _ => self.markers = [id.clone(), id.clone(), id],
                }
            }
            "font-size" => {
                let size = match v {
                    "xx-small" => Some(9.0),
                    "x-small" => Some(10.0),
                    "small" => Some(13.0),
                    "medium" => Some(16.0),
                    "large" => Some(18.0),
                    "x-large" => Some(24.0),
                    "xx-large" => Some(32.0),
                    _ => match v.strip_suffix("em") {
                        Some(e) if !v.ends_with("rem") => parse_number(e).map(|e| e * self.font_size),
                        _ => length(v, self.font_size),
                    },
                };
                if let Some(s) = size.filter(|s| *s >= 0.0 && *s < 1e6) {
                    self.font_size = s;
                }
            }
            "font-family" => self.font_family = v.to_string(),
            "letter-spacing" => {
                let s = match v {
                    "normal" => Some(0.0),
                    _ => match v.strip_suffix("em") {
                        Some(e) if !v.ends_with("rem") => parse_number(e).map(|e| e * self.font_size),
                        _ => length(v, self.font_size),
                    },
                };
                if let Some(s) = s.filter(|s| s.is_finite() && s.abs() < 1e6) {
                    self.letter_spacing = s;
                }
            }
            "font-weight" => {
                self.font_weight = match v {
                    "normal" => 400,
                    "bold" => 700,
                    "bolder" => (self.font_weight + 300).min(900),
                    "lighter" => self.font_weight.saturating_sub(300).max(100),
                    _ => match parse_number(v) {
                        Some(n) if (1.0..=1000.0).contains(&n) => n as u16,
                        _ => return,
                    },
                }
            }
            "font-style" => self.italic = matches!(v, "italic" | "oblique") || v.starts_with("oblique"),
            "font" => {
                // `font: italic bold 12px serif`: size and family at least
                let mut toks = v.split_ascii_whitespace().peekable();
                while let Some(t) = toks.next() {
                    match t {
                        "italic" | "oblique" => self.italic = true,
                        "bold" | "bolder" | "lighter" | "normal" => self.apply("font-weight", t, pct_base),
                        _ if t.bytes().all(|b| b.is_ascii_digit()) && t.len() == 3 => self.apply("font-weight", t, pct_base),
                        _ if t.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                            let size = t.split('/').next().unwrap_or(t);
                            self.apply("font-size", size, pct_base);
                            let family: Vec<&str> = toks.by_ref().collect();
                            if !family.is_empty() {
                                self.font_family = family.join(" ");
                            }
                        }
                        _ => {}
                    }
                }
            }
            "text-anchor" => match v {
                "start" => self.anchor = Anchor::Start,
                "middle" => self.anchor = Anchor::Middle,
                "end" => self.anchor = Anchor::End,
                _ => {}
            },
            _ => {}
        }
    }
}

/// What a value with `var()` turned into.
pub(crate) enum Subst {
    Text(String),
    /// A custom property for the UI to look up, and the fallback text.
    Host(String, Option<String>),
    Invalid,
}

/// `var(--name[, fallback])` at the start of `s`: the name, the fallback
/// and the text after the closing parenthesis.
fn split_var(s: &str) -> Option<(&str, Option<&str>, &str)> {
    let inner_start = s.find("var(")? + 4;
    let mut depth = 1usize;
    let mut close = None;
    for (i, b) in s.bytes().enumerate().skip(inner_start) {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let inner = &s[inner_start..close];
    let (name, fallback) = match inner.split_once(',') {
        Some((n, f)) => (n.trim(), Some(f.trim())),
        None => (inner.trim(), None),
    };
    name.starts_with("--").then_some((name, fallback, &s[close + 1..]))
}

/// The id in `url(#id)`.
pub(crate) fn url_id(v: &str) -> Option<&str> {
    let v = v.trim();
    if v.len() < 4 || !v.is_char_boundary(4) || !v[..4].eq_ignore_ascii_case("url(") {
        return None;
    }
    let close = v.find(')')?;
    let inner = v[4..close].trim().trim_matches(['"', '\'']).trim();
    inner.strip_prefix('#').filter(|id| !id.is_empty())
}

fn parse_dashes(v: &str, base: f64) -> Option<Vec<f32>> {
    if v == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for t in v.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|t| !t.is_empty()) {
        let n = length(t, base)?;
        if n < 0.0 {
            return None;
        }
        out.push(n as f32);
    }
    if out.is_empty() || out.iter().all(|d| *d == 0.0) {
        return Some(Vec::new());
    }
    if out.len() % 2 == 1 {
        let copy = out.clone();
        out.extend(copy);
    }
    Some(out)
}

/// A number or a percentage, clamped to 0..1.
pub(crate) fn parse_opacity(v: &str) -> Option<f64> {
    let v = v.trim();
    let o = match v.strip_suffix('%') {
        Some(p) => parse_number(p)? / 100.0,
        None => parse_number(v)?,
    };
    Some(o.clamp(0.0, 1.0))
}

/// `None` means the value is invalid. A valid `none` gives `Some(PaintSpec::None)`.
pub(crate) fn parse_paint(s: &str) -> Option<PaintSpec> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("none") {
        return Some(PaintSpec::None);
    }
    if s.len() >= 4 && s.is_char_boundary(4) && s[..4].eq_ignore_ascii_case("url(") {
        let close = s.find(')')?;
        let id = url_id(&s[..=close])?;
        let rest = s[close + 1..].trim();
        // the fallback is a color or none, never another url(): a chain of
        // url() parts would nest as deep as the attribute is long
        if rest.len() >= 4 && rest.is_char_boundary(4) && rest[..4].eq_ignore_ascii_case("url(") {
            return None;
        }
        let fb = if rest.is_empty() { None } else { parse_paint(rest).map(Box::new) };
        return Some(PaintSpec::Url(id.to_string(), fb));
    }
    match parse_color(s)? {
        Col::Rgba(c) => Some(PaintSpec::Color(c)),
        Col::Current => Some(PaintSpec::Current),
    }
}

/// Split declarations (`a: b; c: d !important`) into names, values and
/// whether they are important. Comments are removed.
pub(crate) fn parse_declarations(s: &str) -> Vec<(String, String, bool)> {
    let clean = crate::css::strip_comments(s);
    clean
        .split(';')
        .filter_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            let v = v.trim();
            let (v, important) = match v.strip_suffix("!important") {
                Some(v) => (v.trim(), true),
                None => (v, false),
            };
            let k = k.trim();
            // custom property names are case-sensitive
            let k = if k.starts_with("--") { k.to_string() } else { k.to_ascii_lowercase() };
            (!k.is_empty() && !v.is_empty()).then(|| (k, v.to_string(), important))
        })
        .collect()
}

/// Presentation attributes, then `<style>` rules, then the `style`
/// attribute, then important rules. Later entries win.
pub(crate) fn props(el: &Element) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = el.attrs.iter().filter(|(k, _)| k != "style").cloned().collect();
    out.extend(el.css.iter().cloned());
    if let Some(s) = el.attr("style") {
        let decls = parse_declarations(s);
        out.extend(decls.iter().filter(|d| !d.2).map(|(k, v, _)| (k.clone(), v.clone())));
        out.extend(el.css_important.iter().cloned());
        out.extend(decls.into_iter().filter(|d| d.2).map(|(k, v, _)| (k, v)));
    } else {
        out.extend(el.css_important.iter().cloned());
    }
    out
}

pub(crate) fn get<'a>(props: &'a [(String, String)], name: &str) -> Option<&'a str> {
    props.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}
