//! Presentation properties, the `style` attribute and inheritance.

use crate::color::{Col, parse_color};
use crate::num::{length, parse_number};
use crate::xml::Element;
use crate::{FillRule, LineCap, LineJoin};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PaintSpec {
    None,
    Color(u32),
    Current,
    /// `url(#id)` with an optional fallback.
    Url(String, Option<Box<PaintSpec>>),
}

/// The inherited properties of one element.
#[derive(Clone)]
pub(crate) struct Style {
    pub fill: PaintSpec,
    pub fill_opacity: f64,
    pub fill_rule: FillRule,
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
}

impl Style {
    pub fn initial() -> Style {
        Style {
            fill: PaintSpec::Color(0xff00_0000),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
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
        }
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
            "fill-rule" => match v {
                "evenodd" => self.fill_rule = FillRule::EvenOdd,
                "nonzero" => self.fill_rule = FillRule::NonZero,
                _ => {}
            },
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
                "miter" | "miter-clip" => self.join = LineJoin::Miter,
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
            _ => {}
        }
    }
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
        let inner = s[4..close].trim().trim_matches(['"', '\'']).trim();
        let id = inner.strip_prefix('#')?;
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

/// Split a `style` attribute into `name: value` pairs.
pub(crate) fn parse_style_attr(s: &str) -> Vec<(String, String)> {
    let mut clean = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        clean.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => {
                rest = "";
            }
        }
    }
    clean.push_str(rest);
    clean
        .split(';')
        .filter_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            let v = v.trim();
            let v = v.strip_suffix("!important").unwrap_or(v).trim();
            let k = k.trim().to_ascii_lowercase();
            (!k.is_empty() && !v.is_empty()).then(|| (k, v.to_string()))
        })
        .collect()
}

/// Attributes first, then `style` declarations. Later entries win.
pub(crate) fn props(el: &Element) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = el.attrs.iter().filter(|(k, _)| k != "style").cloned().collect();
    if let Some(s) = el.attr("style") {
        out.extend(parse_style_attr(s));
    }
    out
}

pub(crate) fn get<'a>(props: &'a [(String, String)], name: &str) -> Option<&'a str> {
    props.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}
