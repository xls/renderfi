//! Reflected values and their CSS-like text forms.

use crate::atom::Atom;
use crate::tree::NodeId;
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LengthUnit {
    Px,
    Percent,
    Auto,
    /// `calc()`: `value` percent plus `offset` px.
    Calc,
    /// Times the font size of the node (of its parent, for `font-size`).
    Em,
    /// Times the font size of the root node.
    Rem,
    /// Percent of the window's width.
    Vw,
    /// Percent of the window's height.
    Vh,
    /// Percent of the smaller side of the window.
    Vmin,
    /// Percent of the larger side of the window.
    Vmax,
    /// The width of a `0`: taken as half an em.
    Ch,
    /// The height of an `x`: taken as half an em.
    Ex,
    /// Percent of the nearest container's width, height, inline size,
    /// block size, smaller side, larger side (`cqw`, `cqh`, `cqi`, `cqb`,
    /// `cqmin`, `cqmax`). Without a container: of the window.
    Cqw,
    Cqh,
    Cqi,
    Cqb,
    Cqmin,
    Cqmax,
    /// A math expression (`calc()` with other units, `min()`, `max()`,
    /// `clamp()`): `value` is its number in the expression table.
    Expr,
    /// `min-content`: the smallest size the content can take.
    MinContent,
    /// `max-content`: the size of the content without wrapping.
    MaxContent,
    /// `fit-content`: the content's size, within the space offered.
    FitContent,
    /// The node's line height (its parent's for `line-height`).
    Lh,
    /// The root node's line height.
    Rlh,
    /// The height of a capital letter: taken as 0.7 em.
    Cap,
    /// The width of a CJK ideograph: taken as one em.
    Ic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Length {
    pub value: f32,
    pub unit: LengthUnit,
    /// The px part of a `Calc` length (0 for the other units).
    pub offset: f32,
}

impl Length {
    pub const AUTO: Length = Length { value: 0.0, unit: LengthUnit::Auto, offset: 0.0 };
    pub const fn px(v: f32) -> Length {
        Length { value: v, unit: LengthUnit::Px, offset: 0.0 }
    }
    pub const fn percent(v: f32) -> Length {
        Length { value: v, unit: LengthUnit::Percent, offset: 0.0 }
    }
    /// `percent`% + `px`px, in the simplest unit.
    pub fn calc(percent: f32, px: f32) -> Length {
        match (percent == 0.0, px == 0.0) {
            (true, _) => Length::px(px),
            (false, true) => Length::percent(percent),
            _ => Length { value: percent, unit: LengthUnit::Calc, offset: px },
        }
    }
    /// "auto", "12", "12px", "-4px", "50%", "2em", "10vw",
    /// "calc(100% - 24px)", "min(100%, 40rem)", "clamp(1rem, 2.5vw, 2rem)"
    pub fn parse(s: &str) -> Option<Length> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("auto") {
            return Some(Length::AUTO);
        }
        // the common forms first: a number, px, percent
        if let Some(p) = s.strip_suffix('%')
            && let Ok(v) = p.trim().parse()
        {
            return Some(Length::percent(v));
        }
        let n = s.strip_suffix("px").unwrap_or(s).trim();
        if let Ok(v) = n.parse::<f32>() {
            return v.is_finite().then(|| Length::px(v));
        }
        // `calc-size(basis, size ...)`: the basis, with `size` in the
        // expression standing for it. A keyword basis (`auto`,
        // `fit-content` ...) with more than `size` counts as the basis.
        if let Some(inner) = s.strip_prefix("calc-size(").and_then(|r| r.strip_suffix(')')) {
            let (basis, expr) = inner.split_once(',')?;
            let (basis, expr) = (basis.trim(), expr.trim());
            let b = Length::parse(basis)?;
            if expr == "size" || matches!(b.unit, LengthUnit::Auto | LengthUnit::MinContent | LengthUnit::MaxContent | LengthUnit::FitContent) {
                return Some(b);
            }
            return Length::parse(&format!("calc({})", expr.replace("size", &format!("({basis})"))));
        }
        let keyword = |unit| Some(Length { value: 0.0, unit, offset: 0.0 });
        match s.to_ascii_lowercase().as_str() {
            "min-content" => keyword(LengthUnit::MinContent),
            "max-content" => keyword(LengthUnit::MaxContent),
            "fit-content" => keyword(LengthUnit::FitContent),
            _ => crate::math::parse(s),
        }
    }
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.unit {
            LengthUnit::Auto => write!(f, "auto"),
            LengthUnit::Px => write!(f, "{}px", self.value),
            LengthUnit::Percent => write!(f, "{}%", self.value),
            LengthUnit::Calc if self.offset < 0.0 => write!(f, "calc({}% - {}px)", self.value, -self.offset),
            LengthUnit::Calc => write!(f, "calc({}% + {}px)", self.value, self.offset),
            LengthUnit::Em => write!(f, "{}em", self.value),
            LengthUnit::Rem => write!(f, "{}rem", self.value),
            LengthUnit::Vw => write!(f, "{}vw", self.value),
            LengthUnit::Vh => write!(f, "{}vh", self.value),
            LengthUnit::Vmin => write!(f, "{}vmin", self.value),
            LengthUnit::Vmax => write!(f, "{}vmax", self.value),
            LengthUnit::Ch => write!(f, "{}ch", self.value),
            LengthUnit::Ex => write!(f, "{}ex", self.value),
            LengthUnit::Cqw => write!(f, "{}cqw", self.value),
            LengthUnit::Cqh => write!(f, "{}cqh", self.value),
            LengthUnit::Cqi => write!(f, "{}cqi", self.value),
            LengthUnit::Cqb => write!(f, "{}cqb", self.value),
            LengthUnit::Cqmin => write!(f, "{}cqmin", self.value),
            LengthUnit::Cqmax => write!(f, "{}cqmax", self.value),
            LengthUnit::MinContent => write!(f, "min-content"),
            LengthUnit::MaxContent => write!(f, "max-content"),
            LengthUnit::FitContent => write!(f, "fit-content"),
            LengthUnit::Lh => write!(f, "{}lh", self.value),
            LengthUnit::Rlh => write!(f, "{}rlh", self.value),
            LengthUnit::Cap => write!(f, "{}cap", self.value),
            LengthUnit::Ic => write!(f, "{}ic", self.value),
            LengthUnit::Expr => match crate::math::expr(self.value as u32) {
                Some(e) => f.write_str(&e.text),
                None => write!(f, "auto"),
            },
        }
    }
}

/// A reflected value. Mirrors `RfValue` in the C API.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(Arc<str>),
    /// Straight alpha 0xAARRGGBB.
    Color(u32),
    Length(Length),
    /// top, right, bottom, left (pixels)
    Edges([f32; 4]),
    Atom(Atom),
    Node(NodeId),
}

impl Value {
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::Float(f) => Some(*f as f32),
            Value::Int(i) => Some(*i as f32),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
    pub fn kind_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::String(_) => "string",
            Value::Color(_) => "color",
            Value::Length(_) => "length",
            Value::Edges(_) => "edges",
            Value::Atom(_) => "atom",
            Value::Node(_) => "node",
        }
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Value::Int(v as i64)
    }
}
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Int(v)
    }
}
impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Value::Float(v as f64)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::String(Arc::from(v))
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::String(Arc::from(v))
    }
}
impl From<Length> for Value {
    fn from(v: Length) -> Self {
        Value::Length(v)
    }
}
impl From<[f32; 4]> for Value {
    fn from(v: [f32; 4]) -> Self {
        Value::Edges(v)
    }
}
impl From<Atom> for Value {
    fn from(v: Atom) -> Self {
        Value::Atom(v)
    }
}
impl From<NodeId> for Value {
    fn from(v: NodeId) -> Self {
        Value::Node(v)
    }
}

/// Wrapper to pass a color explicitly: `Color(0xFF336699)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);
impl From<Color> for Value {
    fn from(c: Color) -> Self {
        Value::Color(c.0)
    }
}

pub use crate::color::named_colors;

/// "#rgb", "#rgba", "#rrggbb", "#rrggbbaa", "rgb()", "rgba()", "hsl()",
/// "hsla()", "hwb()", "lab()", "lch()", "oklab()", "oklch()", "color()",
/// "color-mix()", "light-dark()", the relative forms ("rgb(from red r g b)"),
/// "transparent" and every CSS named color. Returns straight alpha
/// 0xAARRGGBB in sRGB. (`currentColor` is not a color by itself: see
/// [`crate::types::coerce`]. Inside a function it and `light-dark()` read
/// [`crate::color::with_context`].)
/// [`parse_color`], and `currentColor` (any case): the text color of
/// [`crate::color::with_context`]. For the color values that are text
/// (a side of a border, a shadow), not a keyword of the property's kind.
pub fn parse_color_or_current(s: &str) -> Option<u32> {
    if s.trim().eq_ignore_ascii_case("currentcolor") {
        return Some(crate::color::current());
    }
    parse_color(s)
}

pub fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim();
    // (`color-mix()` holds colors: one call per level)
    if rf_util::text::nested_deeper_than(s, rf_util::text::MAX_NESTING) {
        return None;
    }
    if let Some(h) = s.strip_prefix('#') {
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let d = |i: usize| u32::from_str_radix(&h[i..i + 1], 16).ok().map(|v| v * 17);
        let dd = |i: usize| u32::from_str_radix(&h[i..i + 2], 16).ok();
        let (r, g, b, a) = match h.len() {
            3 => (d(0)?, d(1)?, d(2)?, 255),
            4 => (d(0)?, d(1)?, d(2)?, d(3)?),
            6 => (dd(0)?, dd(2)?, dd(4)?, 255),
            8 => (dd(0)?, dd(2)?, dd(4)?, dd(6)?),
            _ => return None,
        };
        return Some((a << 24) | (r << 16) | (g << 8) | b);
    }
    let lower = s.to_ascii_lowercase();
    if !lower.ends_with(')') {
        return crate::color::named(&lower);
    }
    parse_rgb_function(&lower).or_else(|| crate::color::function(&lower))
}

/// `rgb(255, 0, 0)`, `rgba(0, 0, 0, 0.4)`, `rgb(0 0 0 / 40%)`, channels as
/// 0..255 or percentages, alpha as 0..1 or a percentage.
fn parse_rgb_function(lower: &str) -> Option<u32> {
    let inner = lower.strip_prefix("rgba(").or_else(|| lower.strip_prefix("rgb("))?.strip_suffix(')')?;
    let (channels, alpha) = match inner.split_once('/') {
        Some((c, a)) => (c, Some(a.trim())),
        None => (inner, None),
    };
    let mut parts: Vec<&str> = channels.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()).collect();
    let alpha = match (alpha, parts.len()) {
        (Some(a), 3) => a,
        (None, 4) => parts.pop().unwrap(),
        (None, 3) => "1",
        _ => return None,
    };
    let channel = |p: &str| -> Option<u32> {
        let v = match p.strip_suffix('%') {
            Some(pc) => pc.parse::<f32>().ok()? * 2.55,
            None => p.parse::<f32>().ok()?,
        };
        v.is_finite().then(|| v.round().clamp(0.0, 255.0) as u32)
    };
    let a = match alpha.strip_suffix('%') {
        Some(pc) => pc.parse::<f32>().ok()? / 100.0,
        None => alpha.parse::<f32>().ok()?,
    };
    if !a.is_finite() {
        return None;
    }
    let a = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
    Some((a << 24) | (channel(parts[0])? << 16) | (channel(parts[1])? << 8) | channel(parts[2])?)
}

/// CSS shorthand: "4", "4 8", "4 8 2", "4 8 2 1" (pixels; "px" suffix optional).
pub fn parse_edges(s: &str) -> Option<[f32; 4]> {
    let v: Vec<f32> = s
        .split_whitespace()
        .map(|t| t.strip_suffix("px").unwrap_or(t).parse::<f32>())
        .collect::<Result<_, _>>()
        .ok()?;
    if v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    Some(match v.len() {
        1 => [v[0]; 4],
        2 => [v[0], v[1], v[0], v[1]],
        3 => [v[0], v[1], v[2], v[1]],
        4 => [v[0], v[1], v[2], v[3]],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse_color("#fff"), Some(0xFFFF_FFFF));
        assert_eq!(parse_color("#11223344"), Some(0x4411_2233));
        assert_eq!(parse_color("#102030"), Some(0xFF10_2030));
        assert_eq!(parse_color("#12"), None);
        assert_eq!(parse_color("#zzz"), None);
        assert_eq!(parse_color("transparent"), Some(0));
        assert_eq!(parse_color("rgb(255, 0, 0)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("rgba(0, 0, 0, 0.4)"), Some(0x6600_0000));
        assert_eq!(parse_color("rgb(0 128 255 / 50%)"), Some(0x8000_80FF));
        assert_eq!(parse_color("rgb(100%, 0%, 0%)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("rgb(1, 2)"), None);
    }

    #[test]
    fn lengths_and_edges() {
        assert_eq!(Length::parse("auto"), Some(Length::AUTO));
        assert_eq!(Length::parse("12px"), Some(Length::px(12.0)));
        assert_eq!(Length::parse("12"), Some(Length::px(12.0)));
        assert_eq!(Length::parse("50%"), Some(Length::percent(50.0)));
        assert_eq!(Length::parse("abc"), None);
        assert_eq!(Length::parse("-4px"), Some(Length::px(-4.0)));
        assert_eq!(Length::parse("calc(100% - 24px)"), Some(Length::calc(100.0, -24.0)));
        assert_eq!(Length::parse("calc(100% / 3)"), Some(Length::percent(100.0 / 3.0)));
        assert_eq!(Length::parse("calc((50% + 10px) * 2 - 4px)"), Some(Length::calc(100.0, 16.0)));
        assert_eq!(Length::parse("calc(2 * 8px)"), Some(Length::px(16.0)));
        assert_eq!(Length::parse("calc(10px * 10px)"), None, "px * px is not a length");
        // (CSS Values 4: infinite, clamped to the largest length)
        assert_eq!(Length::parse("calc(10px / 0)"), Some(Length::px(rf_layout::MATH_MAX)));
        assert_eq!(Length::parse("calc(50% - 4px").map(|l| l.unit), None);
        // outside a function a value is one term: a slash separates values
        // (`border-radius: 30 / 12`), it never divides
        assert_eq!(Length::parse("30 / 12"), None);
        assert_eq!(Length::parse("30px / 12px"), None);
        assert_eq!(Length::parse("10px + 2px"), None);
        assert_eq!(Length::parse("2 * 1em"), None);
        assert_eq!(Length::parse("(10px)"), None);
        assert_eq!(Length::parse("calc(30px / 12)"), Some(Length::px(2.5)));
        assert_eq!(Length::parse("-2em"), Some(Length { value: -2.0, unit: LengthUnit::Em, offset: 0.0 }));
        assert_eq!(Length::calc(100.0, -24.0).to_string(), "calc(100% - 24px)");
        assert_eq!(Length::parse(&Length::calc(50.0, 3.0).to_string()), Some(Length::calc(50.0, 3.0)));
        assert_eq!(parse_edges("4 8"), Some([4.0, 8.0, 4.0, 8.0]));
        assert_eq!(parse_edges("1 2 3"), Some([1.0, 2.0, 3.0, 2.0]));
        assert_eq!(parse_edges(""), None);
    }
}
