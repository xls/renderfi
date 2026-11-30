//! The SVG paint properties of CSS: `fill`, `stroke`, `stroke-width`,
//! `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`,
//! `stroke-dasharray`, `stroke-dashoffset`, `stroke-opacity`,
//! `fill-opacity`, `fill-rule` and `paint-order`.
//!
//! They are inherited, and they style the picture of an `svg` node: the
//! values a node inherits are where the picture's root element starts
//! from (its attributes win over them); the values set on the svg node
//! itself win over the attributes of the root element, as CSS wins over
//! presentation attributes on the web.
//!
//! Few nodes set them, so their values live in a table the program
//! shares ([`crate::intern`]): the rare text values of a style hold a
//! handle ([`crate::style::TextRare::svg`]). 0 is no value.

use crate::intern::{Interned, Table, hash_bytes};
use crate::math::LenEnv;
use rf_util::mem::Counter;
use std::sync::{Arc, LazyLock};

/// A `fill` or `stroke` value.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum SvgColor {
    #[default]
    None,
    /// Straight alpha 0xAARRGGBB.
    Color(u32),
    /// `currentColor`: the color of the svg node that draws the picture.
    Current,
    /// `url(#id)` of a gradient or a pattern of the picture, with an
    /// optional fallback color, as written.
    Url(Arc<str>),
}

/// The SVG paint values of a node (see the module).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SvgPaint {
    /// The properties that are set (the `SvgPaint::FILL` ... bits). For
    /// the others the picture keeps its own values.
    pub set: u16,
    /// The properties set on this node, not inherited from its parent.
    pub own: u16,
    pub fill: SvgColor,
    pub stroke: SvgColor,
    /// `stroke-width` and `stroke-dashoffset`: user units of the picture,
    /// or a percentage with [`SvgPaint::WIDTH_PERCENT`] and
    /// [`SvgPaint::OFFSET_PERCENT`] in `percent`.
    pub stroke_width: f32,
    pub dash_offset: f32,
    pub percent: u8,
    pub fill_opacity: f32,
    pub stroke_opacity: f32,
    pub miter: f32,
    /// `stroke-linecap`: 0 butt, 1 round, 2 square.
    pub cap: u8,
    /// `stroke-linejoin`: 0 miter, 1 round, 2 bevel.
    pub join: u8,
    /// `fill-rule: evenodd`.
    pub even_odd: bool,
    /// `paint-order` puts the stroke under the fill.
    pub stroke_first: bool,
    /// `stroke-dasharray` in user units (a number) or percentages (text
    /// with `%`), as SVG reads it; "none" for none.
    pub dash: Arc<str>,
    /// What the page's rules give the elements inside the picture (`.icon
    /// circle { fill: red }`), packed: for each declaration the number of
    /// the element (`rf_svg::shapes`), the name and the value, separated
    /// by U+1F, each one ended by U+1E. Empty for nearly every node (see
    /// [`SvgPaint::set_shapes`]).
    pub shapes: Arc<str>,
}

impl SvgPaint {
    pub const FILL: u16 = 1;
    pub const STROKE: u16 = 2;
    pub const STROKE_WIDTH: u16 = 4;
    pub const LINECAP: u16 = 8;
    pub const LINEJOIN: u16 = 16;
    pub const MITERLIMIT: u16 = 32;
    pub const DASHARRAY: u16 = 64;
    pub const DASHOFFSET: u16 = 128;
    pub const STROKE_OPACITY: u16 = 256;
    pub const FILL_OPACITY: u16 = 512;
    pub const FILL_RULE: u16 = 1024;
    pub const PAINT_ORDER: u16 = 2048;
    /// [`SvgPaint::shapes`] is not empty.
    pub const SHAPES: u16 = 4096;

    pub const WIDTH_PERCENT: u8 = 1;
    pub const OFFSET_PERCENT: u8 = 2;

    /// The bit of a property name; 0 for other names.
    pub fn bit(name: &str) -> u16 {
        match name {
            "fill" => Self::FILL,
            "stroke" => Self::STROKE,
            "stroke-width" => Self::STROKE_WIDTH,
            "stroke-linecap" => Self::LINECAP,
            "stroke-linejoin" => Self::LINEJOIN,
            "stroke-miterlimit" => Self::MITERLIMIT,
            "stroke-dasharray" => Self::DASHARRAY,
            "stroke-dashoffset" => Self::DASHOFFSET,
            "stroke-opacity" => Self::STROKE_OPACITY,
            "fill-opacity" => Self::FILL_OPACITY,
            "fill-rule" => Self::FILL_RULE,
            "paint-order" => Self::PAINT_ORDER,
            _ => 0,
        }
    }

    /// The values of handle `h` (none for 0).
    pub fn of(h: u32) -> SvgPaint {
        if h == 0 {
            return SvgPaint::default();
        }
        TABLE.get(h).unwrap_or_default()
    }

    /// The handle of these values (0 when none is set).
    pub fn handle(self) -> u32 {
        if self.set == 0 { 0 } else { TABLE.intern(self) }
    }

    /// Read one property. An empty value (the default, `initial`) takes
    /// the property away: the picture keeps its own. False when the value
    /// is not valid (the node keeps what it had).
    pub fn apply(&mut self, name: &str, value: &str, env: &LenEnv) -> bool {
        let bit = Self::bit(name);
        let v = value.trim();
        if bit == 0 {
            return false;
        }
        if v.is_empty() || v.eq_ignore_ascii_case("initial") || v.eq_ignore_ascii_case("unset") {
            self.set &= !bit;
            self.own &= !bit;
            return true;
        }
        let ok = match bit {
            Self::FILL | Self::STROKE => match paint(v) {
                Some(p) => {
                    if bit == Self::FILL {
                        self.fill = p;
                    } else {
                        self.stroke = p;
                    }
                    true
                }
                None => false,
            },
            Self::STROKE_WIDTH | Self::DASHOFFSET => match length(v, env) {
                Some((n, pct)) if bit == Self::STROKE_WIDTH && n >= 0.0 => {
                    self.stroke_width = n;
                    self.percent = if pct { self.percent | Self::WIDTH_PERCENT } else { self.percent & !Self::WIDTH_PERCENT };
                    true
                }
                Some((n, pct)) if bit == Self::DASHOFFSET => {
                    self.dash_offset = n;
                    self.percent = if pct { self.percent | Self::OFFSET_PERCENT } else { self.percent & !Self::OFFSET_PERCENT };
                    true
                }
                _ => false,
            },
            Self::LINECAP => word(v, &["butt", "round", "square"]).map(|i| self.cap = i).is_some(),
            Self::LINEJOIN => match v.to_ascii_lowercase().as_str() {
                "miter" | "miter-clip" | "arcs" => {
                    self.join = 0;
                    true
                }
                "round" => {
                    self.join = 1;
                    true
                }
                "bevel" => {
                    self.join = 2;
                    true
                }
                _ => false,
            },
            Self::MITERLIMIT => match v.parse::<f32>() {
                Ok(m) if m.is_finite() && m >= 1.0 => {
                    self.miter = m;
                    true
                }
                _ => false,
            },
            Self::DASHARRAY => match dashes(v, env) {
                Some(d) => {
                    self.dash = d.into();
                    true
                }
                None => false,
            },
            Self::STROKE_OPACITY | Self::FILL_OPACITY => match opacity(v) {
                Some(o) => {
                    if bit == Self::FILL_OPACITY {
                        self.fill_opacity = o;
                    } else {
                        self.stroke_opacity = o;
                    }
                    true
                }
                None => false,
            },
            Self::FILL_RULE => word(v, &["nonzero", "evenodd"]).map(|i| self.even_odd = i == 1).is_some(),
            Self::PAINT_ORDER => {
                let words: Vec<String> = v.split_ascii_whitespace().map(str::to_ascii_lowercase).collect();
                let known = !words.is_empty() && words.iter().all(|w| matches!(w.as_str(), "normal" | "fill" | "stroke" | "markers"));
                if known {
                    // the first of fill and stroke that is named decides
                    self.stroke_first = words.iter().find(|w| *w == "fill" || *w == "stroke").is_some_and(|w| w == "stroke");
                }
                known
            }
            _ => false,
        };
        if ok {
            self.set |= bit;
            self.own |= bit;
        }
        ok
    }

    /// Set the declarations of the elements inside the picture: (the
    /// element's number, name, value), in cascade order per element and
    /// the elements in order.
    pub fn set_shapes(&mut self, decls: &[(u32, &str, &str)]) {
        let mut packed = String::new();
        for (i, name, value) in decls {
            packed.push_str(&format!("{i}\u{1f}{name}\u{1f}{value}\u{1e}"));
        }
        if packed.is_empty() {
            self.set &= !Self::SHAPES;
            self.own &= !Self::SHAPES;
        } else {
            self.set |= Self::SHAPES;
            self.own |= Self::SHAPES;
        }
        if *self.shapes != *packed {
            self.shapes = packed.into();
        }
    }

    /// [`SvgPaint::shapes`] unpacked: (element number, its declarations),
    /// in element order.
    pub fn shape_declarations(&self) -> Vec<(u32, Vec<(String, String)>)> {
        let mut out: Vec<(u32, Vec<(String, String)>)> = Vec::new();
        for rec in self.shapes.split('\u{1e}').filter(|r| !r.is_empty()) {
            let mut parts = rec.splitn(3, '\u{1f}');
            let (Some(Ok(i)), Some(name), Some(value)) = (parts.next().map(str::parse::<u32>), parts.next(), parts.next()) else { continue };
            match out.last_mut() {
                Some(last) if last.0 == i => last.1.push((name.to_string(), value.to_string())),
                _ => out.push((i, vec![(name.to_string(), value.to_string())])),
            }
        }
        out
    }

    /// The values as SVG presentation properties: (name, value) text,
    /// for the properties in `mask` that are set.
    pub fn declarations(&self, mask: u16) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let on = |bit: u16| self.set & mask & bit != 0;
        let color = |c: &SvgColor| match c {
            SvgColor::None => "none".to_string(),
            SvgColor::Color(c) => format!("#{:06x}{:02x}", c & 0xff_ffff, c >> 24),
            SvgColor::Current => "currentColor".to_string(),
            SvgColor::Url(u) => u.to_string(),
        };
        let len = |n: f32, pct: bool| if pct { format!("{n}%") } else { format!("{n}") };
        if on(Self::FILL) {
            out.push(("fill".into(), color(&self.fill)));
        }
        if on(Self::STROKE) {
            out.push(("stroke".into(), color(&self.stroke)));
        }
        if on(Self::STROKE_WIDTH) {
            out.push(("stroke-width".into(), len(self.stroke_width, self.percent & Self::WIDTH_PERCENT != 0)));
        }
        if on(Self::LINECAP) {
            out.push(("stroke-linecap".into(), ["butt", "round", "square"][self.cap.min(2) as usize].into()));
        }
        if on(Self::LINEJOIN) {
            out.push(("stroke-linejoin".into(), ["miter", "round", "bevel"][self.join.min(2) as usize].into()));
        }
        if on(Self::MITERLIMIT) {
            out.push(("stroke-miterlimit".into(), format!("{}", self.miter)));
        }
        if on(Self::DASHARRAY) {
            out.push(("stroke-dasharray".into(), self.dash.to_string()));
        }
        if on(Self::DASHOFFSET) {
            out.push(("stroke-dashoffset".into(), len(self.dash_offset, self.percent & Self::OFFSET_PERCENT != 0)));
        }
        if on(Self::STROKE_OPACITY) {
            out.push(("stroke-opacity".into(), format!("{}", self.stroke_opacity)));
        }
        if on(Self::FILL_OPACITY) {
            out.push(("fill-opacity".into(), format!("{}", self.fill_opacity)));
        }
        if on(Self::FILL_RULE) {
            out.push(("fill-rule".into(), if self.even_odd { "evenodd" } else { "nonzero" }.into()));
        }
        if on(Self::PAINT_ORDER) {
            out.push(("paint-order".into(), if self.stroke_first { "stroke" } else { "normal" }.into()));
        }
        out
    }

    /// The color of `fill` or `stroke` for an animation: `currentColor`
    /// is `current`; none, `url()` and a value that is not set are
    /// transparent.
    pub fn color_of(&self, bit: u16, current: u32) -> u32 {
        let c = if bit == Self::FILL { &self.fill } else { &self.stroke };
        match c {
            _ if self.set & bit == 0 => 0,
            SvgColor::Color(c) => *c,
            SvgColor::Current => current,
            _ => 0,
        }
    }
}

/// `none`, `currentColor`, `url(#id) [fallback]` or a color.
fn paint(v: &str) -> Option<SvgColor> {
    let l = v.to_ascii_lowercase();
    if l == "none" {
        return Some(SvgColor::None);
    }
    if l == "currentcolor" {
        return Some(SvgColor::Current);
    }
    if l.starts_with("url(") {
        // (the picture finds the id; a fallback is checked here)
        let close = v.find(')')?;
        let rest = v[close + 1..].trim();
        if !rest.is_empty() && paint(rest).is_none_or(|p| matches!(p, SvgColor::Url(_))) {
            return None;
        }
        return Some(SvgColor::Url(v.into()));
    }
    crate::value::parse_color(v).map(SvgColor::Color)
}

/// A length in user units (px and numbers; em and the other units made
/// px) or a percentage: (number, is a percentage).
fn length(v: &str, env: &LenEnv) -> Option<(f32, bool)> {
    let l = crate::value::Length::parse(v)?;
    match l.unit {
        crate::value::LengthUnit::Percent => Some((l.value, true)),
        crate::value::LengthUnit::Auto => None,
        _ => l.resolve_px(env).filter(|n| n.is_finite()).map(|n| (n, false)),
    }
}

/// `stroke-dasharray`: `none`, or lengths separated by spaces or commas.
fn dashes(v: &str, env: &LenEnv) -> Option<String> {
    if v.eq_ignore_ascii_case("none") {
        return Some("none".into());
    }
    let mut out = Vec::new();
    for t in v.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|t| !t.is_empty()) {
        let (n, pct) = length(t, env)?;
        if n < 0.0 {
            return None;
        }
        out.push(if pct { format!("{n}%") } else { format!("{n}") });
    }
    (!out.is_empty()).then(|| out.join(" "))
}

/// A number or a percentage, clamped to 0..1.
fn opacity(v: &str) -> Option<f32> {
    let o = match v.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
        None => v.parse::<f32>().ok()?,
    };
    o.is_finite().then(|| o.clamp(0.0, 1.0))
}

fn word(v: &str, words: &[&str]) -> Option<u8> {
    words.iter().position(|w| v.eq_ignore_ascii_case(w)).map(|i| i as u8)
}

/// Every different [`SvgPaint`] in use (see `crate::intern`). The rare
/// text values that hold one pin it.
static TABLE: LazyLock<Table<SvgPaint>> = LazyLock::new(|| Table::new("svg paint values", &BYTES, None));
static BYTES: Counter = Counter::new("styles/svg paint values");

impl Interned for SvgPaint {
    fn hash_key(&self) -> u64 {
        let c = |c: &SvgColor| match c {
            SvgColor::None => 1u64,
            SvgColor::Color(c) => 2 | (*c as u64) << 8,
            SvgColor::Current => 3,
            SvgColor::Url(u) => 4 | (u.len() as u64) << 8 ^ u.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64)) << 16,
        };
        hash_bytes([
            self.set as u64 | (self.own as u64) << 16 | (self.percent as u64) << 32 | (self.cap as u64) << 40 | (self.join as u64) << 48 | (self.even_odd as u64) << 56 | (self.stroke_first as u64) << 57,
            c(&self.fill),
            c(&self.stroke),
            self.stroke_width.to_bits() as u64 | (self.dash_offset.to_bits() as u64) << 32,
            self.fill_opacity.to_bits() as u64 | (self.stroke_opacity.to_bits() as u64) << 32,
            self.miter.to_bits() as u64 | (self.dash.len() as u64) << 32,
            self.shapes.bytes().fold(self.shapes.len() as u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64)),
        ])
    }

    fn heap_bytes(&self) -> usize {
        let url = |c: &SvgColor| if let SvgColor::Url(u) = c { u.len() } else { 0 };
        self.dash.len() + self.shapes.len() + url(&self.fill) + url(&self.stroke)
    }
}

/// Keep the values of a handle while a rare text value holds it.
pub(crate) fn pin(h: u32) {
    TABLE.pin(h);
}

pub(crate) fn unpin(h: u32) {
    TABLE.unpin(h);
}

/// How many values the table holds (for tests).
pub fn table_len() -> usize {
    TABLE.len()
}

pub(crate) fn advance_clock(seconds: f64) {
    TABLE.advance_clock(seconds);
}
