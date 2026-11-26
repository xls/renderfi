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
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Length {
    pub value: f32,
    pub unit: LengthUnit,
}

impl Length {
    pub const AUTO: Length = Length { value: 0.0, unit: LengthUnit::Auto };
    pub const fn px(v: f32) -> Length {
        Length { value: v, unit: LengthUnit::Px }
    }
    pub const fn percent(v: f32) -> Length {
        Length { value: v, unit: LengthUnit::Percent }
    }
    /// "auto", "12", "12px", "50%"
    pub fn parse(s: &str) -> Option<Length> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("auto") {
            return Some(Length::AUTO);
        }
        if let Some(p) = s.strip_suffix('%') {
            return p.trim().parse().ok().map(Length::percent);
        }
        let n = s.strip_suffix("px").unwrap_or(s).trim();
        n.parse().ok().filter(|v: &f32| v.is_finite()).map(Length::px)
    }
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.unit {
            LengthUnit::Auto => write!(f, "auto"),
            LengthUnit::Px => write!(f, "{}px", self.value),
            LengthUnit::Percent => write!(f, "{}%", self.value),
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

/// "#rgb", "#rgba", "#rrggbb", "#rrggbbaa", "rgb()", "rgba()", "transparent",
/// a few named colors. Returns straight alpha 0xAARRGGBB.
pub fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim();
    if let Some(c) = parse_rgb_function(s) {
        return Some(c);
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
    Some(match s.to_ascii_lowercase().as_str() {
        "transparent" => 0x0000_0000,
        "black" => 0xFF00_0000,
        "white" => 0xFFFF_FFFF,
        "red" => 0xFFFF_0000,
        "green" => 0xFF00_8000,
        "blue" => 0xFF00_00FF,
        "gray" | "grey" => 0xFF80_8080,
        "orange" => 0xFFFF_A500,
        "yellow" => 0xFFFF_FF00,
        _ => return None,
    })
}

/// `rgb(255, 0, 0)`, `rgba(0, 0, 0, 0.4)`, `rgb(0 0 0 / 40%)`, channels as
/// 0..255 or percentages, alpha as 0..1 or a percentage.
fn parse_rgb_function(s: &str) -> Option<u32> {
    let lower = s.to_ascii_lowercase();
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
        assert_eq!(parse_edges("4 8"), Some([4.0, 8.0, 4.0, 8.0]));
        assert_eq!(parse_edges("1 2 3"), Some([1.0, 2.0, 3.0, 2.0]));
        assert_eq!(parse_edges(""), None);
    }
}
