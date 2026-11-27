//! Style resolution: reflected properties -> computed layout + paint style.
//! Inherited properties (color, font-*) fall back to the parent's computed value.

use crate::atom::Atom;
use crate::builtin::atoms as a;
use crate::context::Context;
use crate::tree::NodeId;
use crate::types::TypeInfo;
use crate::math::LenEnv;
use crate::value::{Length, LengthUnit, Value};
use rf_layout as L;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    /// The side text starts at: left, or right with `direction: rtl`.
    #[default]
    Start,
    Center,
    End,
    Left,
    Right,
}

/// `unicode-bidi`: how the text of a text node is ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum UnicodeBidi {
    /// The node's direction is the paragraph direction (also `embed` and
    /// `isolate`: a text node is a block of its own).
    #[default]
    Normal,
    /// Every character runs in the node's direction.
    Override,
    /// Each paragraph takes its direction from its first strong character.
    Plaintext,
}

/// `font-family`: the property's text, interned. [`FontFamily::SANS`] and
/// [`FontFamily::MONO`] are the two built-in families; for any other value
/// (a family name, a list) the UI layer finds the font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontFamily(pub crate::atom::Atom);

impl FontFamily {
    // (two values no interned string has)
    pub const SANS: FontFamily = FontFamily(crate::atom::Atom::NONE);
    pub const MONO: FontFamily = FontFamily(crate::atom::Atom(u32::MAX));
}

impl Default for FontFamily {
    fn default() -> Self {
        FontFamily::SANS
    }
}

/// `vertical-align`: where a box or a span inside a text node sits on its line.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Middle,
    Top,
    Bottom,
    Sub,
    Super,
    TextTop,
    TextBottom,
    /// Raised by this many px (negative: lowered).
    Raise(f32),
    /// Raised by this percentage of the line height.
    RaisePercent(f32),
}

impl VerticalAlign {
    /// Px above the baseline for text of `font_size` (`sub`, `super`, a
    /// length, a percentage of the line height); 0 for the other values.
    pub fn raise(self, font_size: f32, line_height: f32) -> f32 {
        match self {
            VerticalAlign::Sub => -font_size / 5.0,
            VerticalAlign::Super => font_size / 3.0,
            VerticalAlign::Raise(px) => px,
            VerticalAlign::RaisePercent(p) => font_size * line_height * p / 100.0,
            _ => 0.0,
        }
    }
}

/// `font-smooth`: how text edges are smoothed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FontSmooth {
    /// LCD (subpixel) smoothing where it works well, else gray.
    #[default]
    Auto,
    Subpixel,
    Grayscale,
    /// On/off pixels.
    None,
}

/// `text-rendering`: what matters most when glyphs are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextRendering {
    #[default]
    Auto,
    /// Glyphs are fitted to the pixel rows (the same as `Auto`).
    OptimizeLegibility,
    /// The exact outlines, no hinting: for animated or zoomed text.
    GeometricPrecision,
    /// Hinting, and never LCD smoothing.
    OptimizeSpeed,
}

/// Inherited text properties.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub color: u32,
    pub font_size: f32,
    pub bold: bool,
    /// font-style: italic or oblique
    pub italic: bool,
    pub family: FontFamily,
    pub line_height: f32,
    /// Pixels added after each character.
    pub letter_spacing: f32,
    pub align: TextAlign,
    /// direction: rtl
    pub rtl: bool,
    /// unicode-bidi. Not inherited: every node starts with `Normal`.
    pub bidi: UnicodeBidi,
    /// white-space: nowrap or pre (one line per hard line break)
    pub nowrap: bool,
    /// visibility: hidden or collapse (kept here because it is inherited
    /// like the text properties): the node has its box but draws nothing.
    pub hidden: bool,
    pub smooth: FontSmooth,
    pub rendering: TextRendering,
    /// The rarer text properties, packed: see the constants of [`TextStyle`].
    pub bits: u16,
    /// `vertical-align` of a span as px above the baseline. Not inherited.
    pub rise: f32,
    /// The text values few nodes set ([`TextRare`]), as a number in a
    /// table shared by the program; 0: none is set. Read with
    /// [`TextStyle::rare`]. This keeps the style small: it is copied and
    /// compared for every node.
    pub rare: u16,
}

/// The text values few nodes set (see [`TextStyle::rare`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextRare {
    /// `text-indent`: px, or a percentage with [`TextStyle::INDENT_PERCENT`].
    pub indent: f32,
    /// `text-decoration-color`; alpha 0 means the text color.
    pub decoration_color: u32,
    /// `text-decoration-thickness` in px; 0 means auto.
    pub decoration_thickness: f32,
}

/// Every different [`TextRare`] in use (a handful per app).
static RARE: std::sync::RwLock<Vec<TextRare>> = std::sync::RwLock::new(Vec::new());

/// One CSS box shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub spread: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
}

impl Shadow {
    /// `x y [blur [spread]] [color]` in any order of the color. Lengths in px.
    /// Default color: semi-transparent black. `inset` is not supported (None).
    pub fn parse(s: &str) -> Option<Shadow> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return None;
        }
        let mut nums = Vec::new();
        let mut color = None;
        // rgba(0, 0, 0, 0.4) stays whole
        for t in split_spaces(s) {
            if t.eq_ignore_ascii_case("inset") {
                return None;
            }
            match t.strip_suffix("px").unwrap_or(t).parse::<f32>() {
                Ok(v) if v.is_finite() => nums.push(v),
                _ => color = Some(crate::value::parse_color(t)?),
            }
        }
        if !(2..=4).contains(&nums.len()) {
            return None;
        }
        Some(Shadow {
            dx: nums[0],
            dy: nums[1],
            blur: nums.get(2).copied().unwrap_or(0.0).max(0.0),
            spread: nums.get(3).copied().unwrap_or(0.0),
            color: color.unwrap_or(0x4D00_0000),
        })
    }
}

/// Split on spaces that are not inside parentheses.
fn split_spaces(s: &str) -> Vec<&str> {
    let (mut depth, mut start) = (0, 0);
    let mut tokens = Vec::new();
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ' ' | '\t' | '\n' if depth == 0 => {
                tokens.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    tokens.push(&s[start..]);
    tokens.retain(|t| !t.is_empty());
    tokens
}

/// A length as (px, percent). `auto` is not a length here.
fn px_percent(s: &str) -> Option<(f32, f32)> {
    let (percent, px) = dimension(Length::parse(s)?).linear()?;
    Some((px, percent))
}

/// One function of a CSS `transform` list.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum TransformFn {
    /// An unused slot of the list.
    #[default]
    None,
    /// Move by px plus a percentage of the node's own border box.
    Translate { x: f32, y: f32, x_percent: f32, y_percent: f32 },
    /// Degrees, clockwise.
    Rotate(f32),
    Scale(f32, f32),
}

impl TransformFn {
    /// This function, or for an unused slot the function of `other`'s kind
    /// that changes nothing.
    fn or_still_like(self, other: &TransformFn) -> TransformFn {
        match (self, other) {
            (TransformFn::None, TransformFn::Translate { .. }) => TransformFn::Translate { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0 },
            (TransformFn::None, TransformFn::Rotate(_)) => TransformFn::Rotate(0.0),
            (TransformFn::None, TransformFn::Scale(..)) => TransformFn::Scale(1.0, 1.0),
            _ => self,
        }
    }
}

/// A CSS `transform` value: a short list of functions. As in CSS the list
/// reads like nested boxes: `translate(10px, 0) rotate(45deg)` turns the node
/// and then moves it. Empty = no transform.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TransformList(pub [TransformFn; TransformList::MAX]);

impl TransformList {
    /// The most functions one list can hold.
    pub const MAX: usize = 4;

    pub fn is_none(&self) -> bool {
        self.0[0] == TransformFn::None
    }

    /// `none`, or functions separated by spaces: `translate(x[, y])`,
    /// `translateX(x)`, `translateY(y)` (px or %), `rotate(angle)` (deg, rad,
    /// turn, grad), `scale(s[, sy])`, `scaleX(s)`, `scaleY(s)`.
    /// The error says what is wrong, for a warning.
    pub fn parse(s: &str) -> Result<TransformList, String> {
        let s = s.trim();
        let mut list = TransformList::default();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(list);
        }
        let functions = split_spaces(s);
        if functions.len() > Self::MAX {
            return Err(format!("transform: '{s}' has more than {} functions", Self::MAX));
        }
        for (slot, text) in list.0.iter_mut().zip(functions) {
            let (name, args) = text.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(|| format!("transform: '{text}' is not a function"))?;
            let args: Vec<&str> = args.split(',').map(str::trim).collect();
            let bad = || format!("transform: wrong arguments in '{text}'");
            let length = |i: usize| args.get(i).map_or(Some((0.0, 0.0)), |a| px_percent(a)).ok_or_else(bad);
            let number = |i: usize| args[i].parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(bad);
            let count = |range: std::ops::RangeInclusive<usize>| if range.contains(&args.len()) { Ok(()) } else { Err(bad()) };
            *slot = match name {
                "translate" | "translateX" | "translateY" => {
                    count(1..=if name == "translate" { 2 } else { 1 })?;
                    let (first, second) = (length(0)?, length(1)?);
                    let (x, y) = if name == "translateY" { (second, first) } else { (first, second) };
                    TransformFn::Translate { x: x.0, y: y.0, x_percent: x.1, y_percent: y.1 }
                }
                "rotate" => {
                    count(1..=1)?;
                    TransformFn::Rotate(parse_angle(args[0]).ok_or_else(bad)?)
                }
                "scale" => {
                    count(1..=2)?;
                    let x = number(0)?;
                    TransformFn::Scale(x, if args.len() == 2 { number(1)? } else { x })
                }
                "scaleX" => {
                    count(1..=1)?;
                    TransformFn::Scale(number(0)?, 1.0)
                }
                "scaleY" => {
                    count(1..=1)?;
                    TransformFn::Scale(1.0, number(0)?)
                }
                _ => {
                    return Err(format!(
                        "transform: '{name}' is not supported (only translate, translateX, translateY, rotate, scale, scaleX, scaleY; no matrix, skew or 3D)"
                    ));
                }
            };
        }
        Ok(list)
    }

    /// The list between `self` (at `t` = 0) and `to` (at 1), function by
    /// function. A missing function counts as one that does nothing, so
    /// `none` animates to any list. `None` when a pair of functions differs
    /// in kind: CSS would mix the matrices; callers here switch at the end.
    pub fn mix(&self, to: &TransformList, t: f32) -> Option<TransformList> {
        let l = |a: f32, b: f32| a + (b - a) * t;
        let mut out = TransformList::default();
        for (slot, pair) in out.0.iter_mut().zip(self.0.iter().zip(&to.0)) {
            *slot = match (pair.0.or_still_like(pair.1), pair.1.or_still_like(pair.0)) {
                (TransformFn::None, _) => TransformFn::None,
                (TransformFn::Translate { x, y, x_percent, y_percent }, TransformFn::Translate { x: x1, y: y1, x_percent: xp1, y_percent: yp1 }) => {
                    TransformFn::Translate { x: l(x, x1), y: l(y, y1), x_percent: l(x_percent, xp1), y_percent: l(y_percent, yp1) }
                }
                (TransformFn::Rotate(a), TransformFn::Rotate(b)) => TransformFn::Rotate(l(a, b)),
                (TransformFn::Scale(x, y), TransformFn::Scale(x1, y1)) => TransformFn::Scale(l(x, x1), l(y, y1)),
                _ => return None,
            };
        }
        Some(out)
    }

    /// The matrix `a b c d e f` (x' = a x + c y + e, y' = b x + d y + f) for a
    /// node with the border box `x, y, width, height`.
    pub fn matrix(&self, origin: &TransformOrigin, rect: [f32; 4]) -> [f32; 6] {
        let [x, y, width, height] = rect;
        let (ox, oy) = (x + origin.x + origin.x_percent * width / 100.0, y + origin.y + origin.y_percent * height / 100.0);
        // move the origin to its place, apply the functions, move the origin to (0, 0) first
        let mut m = [1.0, 0.0, 0.0, 1.0, ox, oy];
        let translate = |m: &mut [f32; 6], tx: f32, ty: f32| {
            m[4] += m[0] * tx + m[2] * ty;
            m[5] += m[1] * tx + m[3] * ty;
        };
        for f in self.0 {
            match f {
                TransformFn::None => break,
                TransformFn::Translate { x, y, x_percent, y_percent } => translate(&mut m, x + x_percent * width / 100.0, y + y_percent * height / 100.0),
                TransformFn::Rotate(degrees) => {
                    let (sin, cos) = degrees.to_radians().sin_cos();
                    m = [m[0] * cos + m[2] * sin, m[1] * cos + m[3] * sin, m[2] * cos - m[0] * sin, m[3] * cos - m[1] * sin, m[4], m[5]];
                }
                TransformFn::Scale(sx, sy) => m = [m[0] * sx, m[1] * sx, m[2] * sy, m[3] * sy, m[4], m[5]],
            }
        }
        translate(&mut m, -ox, -oy);
        m
    }
}

/// `45deg`, `0.5turn`, `1.57rad`, `50grad`, or a plain number (degrees). Result in degrees.
fn parse_angle(s: &str) -> Option<f32> {
    let (number, to_degrees) = [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / std::f32::consts::PI), ("turn", 360.0)]
        .iter()
        .find_map(|(unit, k)| s.strip_suffix(unit).map(|n| (n, *k)))
        .unwrap_or((s, 1.0));
    number.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v * to_degrees)
}

/// CSS `transform-origin`: the point a transform turns and scales around, as
/// px plus a percentage of the border box, from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformOrigin {
    pub x: f32,
    pub y: f32,
    pub x_percent: f32,
    pub y_percent: f32,
}

impl Default for TransformOrigin {
    fn default() -> Self {
        TransformOrigin::CENTER
    }
}

impl TransformOrigin {
    pub const CENTER: TransformOrigin = TransformOrigin { x: 0.0, y: 0.0, x_percent: 50.0, y_percent: 50.0 };

    /// One or two of: `left`, `center`, `right`, `top`, `bottom`, a length or
    /// a percentage. A missing value is `center`.
    pub fn parse(s: &str) -> Result<TransformOrigin, String> {
        let bad = || format!("transform-origin: '{s}' is not one or two of left, center, right, top, bottom, a length or a percentage");
        let mut tokens = split_spaces(s.trim());
        if tokens.is_empty() {
            return Ok(TransformOrigin::CENTER);
        }
        if tokens.len() > 2 {
            return Err(bad());
        }
        // `top left` and a lone `top` name the y axis first
        let is_y = |t: &str| t == "top" || t == "bottom";
        let is_x = |t: &str| t == "left" || t == "right";
        if tokens.len() == 1 {
            tokens.push("center");
        }
        if is_y(tokens[0]) || is_x(tokens[1]) {
            tokens.swap(0, 1);
        }
        if is_y(tokens[0]) || is_x(tokens[1]) {
            return Err(bad());
        }
        let value = |t: &str| match t {
            "left" | "top" => Some((0.0, 0.0)),
            "center" => Some((0.0, 50.0)),
            "right" | "bottom" => Some((0.0, 100.0)),
            _ => px_percent(t),
        };
        let (x, y) = (value(tokens[0]).ok_or_else(bad)?, value(tokens[1]).ok_or_else(bad)?);
        Ok(TransformOrigin { x: x.0, y: y.0, x_percent: x.1, y_percent: y.1 })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintStyle {
    pub background: u32,
    /// Bottom color of a vertical gradient. 0: none. A color with no
    /// alpha (other than 0 itself, see [`GRADIENT_TO_CLEAR`]) is a
    /// gradient to transparent.
    pub gradient_to: u32,
    pub border_width: f32,
    pub border_color: u32,
    pub border_radius: f32,
    pub opacity: f32,
    pub clip: bool,
    pub shadow: Option<Shadow>,
    /// CSS `transform`: changes painting and hit testing, never layout.
    /// `None` for nearly every node, and boxed so that their styles stay small.
    pub transform: Option<Box<NodeTransform>>,
}

/// The transform of one node: a list with at least one function, and the
/// point it turns and scales around.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeTransform {
    pub list: TransformList,
    pub origin: TransformOrigin,
}

impl NodeTransform {
    /// The matrix for a node with the border box `x, y, width, height` (see [`TransformList::matrix`]).
    pub fn matrix(&self, rect: [f32; 4]) -> [f32; 6] {
        self.list.matrix(&self.origin, rect)
    }
}

impl PaintStyle {
    /// The functions of the `transform` (an empty list if there is none).
    pub fn transform_list(&self) -> TransformList {
        self.transform.as_ref().map_or_else(TransformList::default, |t| t.list)
    }

    /// Set the functions of the `transform` and keep its origin. An empty
    /// list removes the transform; a first one starts around the center.
    pub fn set_transform_list(&mut self, list: TransformList) {
        match &mut self.transform {
            _ if list.is_none() => self.transform = None,
            Some(t) => t.list = list,
            None => self.transform = Some(Box::new(NodeTransform { list, origin: TransformOrigin::CENTER })),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    pub layout: L::Style,
    pub paint: PaintStyle,
    pub text: TextStyle,
    pub vertical_align: VerticalAlign,
    pub scroll: ScrollStyle,
    /// `z-index`; `None` is auto.
    pub z_index: Option<i32>,
    /// `position: sticky` (in `layout` it is a relative node).
    pub sticky: bool,
    /// The line between the columns of a box with columns (`column-rule`).
    pub column_rule: Option<Box<ColumnRule>>,
}

/// `column-rule`: the line drawn in the middle of the gap between two columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnRule {
    pub width: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
}

/// The scrolling properties of a node: scroll snapping, `overscroll-behavior`,
/// `scroll-behavior` and `scroll-drag`. They change no layout and no paint; the scroll
/// physics read them.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ScrollStyle {
    /// `scroll-snap-type` of a scroll container: which axes snap.
    pub snap_x: bool,
    pub snap_y: bool,
    /// `mandatory`: always come to rest on a snap position. Else (`proximity`)
    /// only when one is near.
    pub snap_mandatory: bool,
    /// `scroll-snap-align` of an item: (block = vertical, inline = horizontal).
    pub snap_align: (SnapAlign, SnapAlign),
    /// `scroll-padding`: top, right, bottom, left.
    pub padding: [f32; 4],
    pub overscroll: Overscroll,
    /// `scroll-behavior: smooth`.
    pub smooth: bool,
    /// `scroll-drag: mouse`: a mouse drag scrolls the container.
    pub mouse_drag: bool,
}

impl ScrollStyle {
    /// `scroll-snap-type`: `none`, or `x`, `y`, `both`, `block`, `inline`,
    /// then `mandatory` or `proximity` (the default). None: not valid.
    pub fn parse_snap_type(s: &str) -> Option<(bool, bool, bool)> {
        let t = split_spaces(s.trim());
        let (x, y) = match t.first().copied() {
            None | Some("none") if t.len() <= 1 => return Some((false, false, false)),
            Some("x" | "inline") => (true, false),
            Some("y" | "block") => (false, true),
            Some("both") => (true, true),
            _ => return None,
        };
        let mandatory = match t.get(1).copied() {
            None | Some("proximity") => false,
            Some("mandatory") => true,
            _ => return None,
        };
        (t.len() <= 2).then_some((x, y, mandatory))
    }

    /// `scroll-snap-align`: one value for both axes, or the block then the
    /// inline value. None: not valid.
    pub fn parse_snap_align(s: &str) -> Option<(SnapAlign, SnapAlign)> {
        let one = |t: &str| {
            Some(match t {
                "none" => SnapAlign::None,
                "start" => SnapAlign::Start,
                "center" => SnapAlign::Center,
                "end" => SnapAlign::End,
                _ => return None,
            })
        };
        match split_spaces(s.trim())[..] {
            [] => Some((SnapAlign::None, SnapAlign::None)),
            [b] => one(b).map(|b| (b, b)),
            [b, i] => Some((one(b)?, one(i)?)),
            _ => None,
        }
    }
}

/// `scroll-snap-align`: where an item rests in its scroll container's view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SnapAlign {
    #[default]
    None,
    Start,
    Center,
    End,
}

/// `overscroll-behavior`: what happens at the end of a scroll container.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Overscroll {
    /// The scroll goes on to the container around it; a rubber band may show.
    #[default]
    Auto,
    /// No chaining; a rubber band may show.
    Contain,
    /// No chaining and no rubber band.
    None,
}

fn len(v: &Value, env: &LenEnv) -> L::Dimension {
    match v {
        Value::Length(l) => l.resolve(env),
        _ => L::Dimension::Auto,
    }
}

/// A reflected length as a layout dimension. Units that depend on the font
/// or the window are measured with the defaults (see [`Length::resolve`]
/// for the real thing).
pub fn dimension(l: Length) -> L::Dimension {
    l.resolve(&LenEnv::default())
}

/// A number property: a plain number, or a length without a percentage
/// (`2em`, `calc(1rem + 2px)`) in px.
fn num(v: &Value, env: &LenEnv) -> Option<f32> {
    match v {
        Value::Length(l) => l.resolve_px(env),
        v => v.as_f32(),
    }
}

/// A number property where a percentage means that share of `whole`
/// (`opacity: 50%`, `font-size: 120%`).
fn num_or_percent(v: &Value, env: &LenEnv, whole: f32) -> Option<f32> {
    match v {
        Value::Length(Length { unit: LengthUnit::Percent, value, .. }) => Some(whole * value / 100.0),
        v => num(v, env),
    }
}

fn f(v: Value, d: f32) -> f32 {
    v.as_f32().unwrap_or(d)
}

/// A color value; `currentColor` is the text color `current`.
/// `background-gradient-to` of a fully transparent color: a gradient to
/// transparent (the value 0 means no gradient).
pub const GRADIENT_TO_CLEAR: u32 = 1;

fn color(v: &Value, current: u32) -> u32 {
    match v {
        Value::Color(c) => *c,
        Value::Atom(a::CURRENTCOLOR) => current,
        _ => 0,
    }
}

fn edges(v: Value) -> [f32; 4] {
    match v {
        Value::Edges(e) => e,
        _ => [0.0; 4],
    }
}

/// A text property read with `parse`. A value that cannot be read is
/// reported in `warnings` and counts as not set.
fn parsed<T: Default>(value: Option<Value>, parse: fn(&str) -> Result<T, String>, warnings: &mut Vec<String>) -> T {
    match value {
        Some(Value::String(text)) if !text.is_empty() => parse(&text).unwrap_or_else(|e| {
            warnings.push(e);
            T::default()
        }),
        _ => T::default(),
    }
}

/// The `transform-origin` from its property value. [`compute_layered`] reads
/// it only for a node with a transform; a caller that gives a node a
/// transform later (an animation) reads it with this.
pub fn transform_origin(value: Option<Value>, warnings: &mut Vec<String>) -> TransformOrigin {
    parsed(value, TransformOrigin::parse, warnings)
}

fn overflow(x: Atom) -> L::Overflow {
    match x {
        // (clip: like hidden, which nothing scrolls here; auto: like
        // scroll, whose bar shows only when there is more than fits)
        a::HIDDEN | a::CLIP => L::Overflow::Hidden,
        a::SCROLL | a::AUTO => L::Overflow::Scroll,
        _ => L::Overflow::Visible,
    }
}

/// A padding: `auto` is no padding.
fn no_auto(d: L::Dimension) -> L::Dimension {
    if d == L::Dimension::Auto { L::Dimension::Px(0.0) } else { d }
}

fn atom(v: Value) -> crate::atom::Atom {
    match v {
        Value::Atom(x) => x,
        _ => crate::atom::Atom::NONE,
    }
}

impl TextStyle {
    pub const ROOT: TextStyle = TextStyle {
        color: 0xFFE6_E6E6,
        font_size: 13.0,
        bold: false,
        italic: false,
        family: FontFamily::SANS,
        line_height: 1.25,
        letter_spacing: 0.0,
        align: TextAlign::Start,
        rtl: false,
        bidi: UnicodeBidi::Normal,
        nowrap: false,
        hidden: false,
        smooth: FontSmooth::Auto,
        rendering: TextRendering::Auto,
        bits: 0,
        rise: 0.0,
        rare: 0,
    };

    // `bits`:
    /// text-decoration-line (three bits).
    pub const UNDERLINE: u16 = 1;
    pub const OVERLINE: u16 = 2;
    pub const LINE_THROUGH: u16 = 4;
    pub const DECORATION: u16 = 7;
    /// text-decoration-style, in the three bits from [`TextStyle::DECORATION_STYLE_SHIFT`]:
    /// 0 solid, 1 double, 2 dotted, 3 dashed, 4 wavy.
    pub const DECORATION_STYLE_SHIFT: u16 = 3;
    /// text-transform, in the two bits from [`TextStyle::TRANSFORM_SHIFT`]:
    /// 0 none, 1 uppercase, 2 lowercase, 3 capitalize.
    pub const TRANSFORM_SHIFT: u16 = 6;
    pub const TRANSFORM: u16 = 3 << 6;
    /// word-break: break-all.
    pub const BREAK_ALL: u16 = 1 << 8;
    /// word-break: keep-all.
    pub const KEEP_ALL: u16 = 1 << 9;
    /// overflow-wrap: normal (a word that is too wide is not cut).
    pub const KEEP_WORDS: u16 = 1 << 10;
    /// white-space: break-spaces.
    pub const BREAK_SPACES: u16 = 1 << 11;
    /// font-variant-numeric: tabular-nums.
    pub const TABULAR: u16 = 1 << 12;
    /// text-overflow: ellipsis. Not inherited.
    pub const ELLIPSIS: u16 = 1 << 13;
    /// `indent` is a percentage of the text's width.
    pub const INDENT_PERCENT: u16 = 1 << 14;
    /// The bits that change how text is laid out (the others only how it is drawn).
    pub const LAYOUT_BITS: u16 = Self::TRANSFORM | Self::BREAK_ALL | Self::KEEP_ALL | Self::KEEP_WORDS | Self::BREAK_SPACES | Self::TABULAR | Self::ELLIPSIS | Self::INDENT_PERCENT;

    /// text-decoration-style as its number (see [`TextStyle::DECORATION_STYLE_SHIFT`]).
    pub fn decoration_style(&self) -> u16 {
        (self.bits >> Self::DECORATION_STYLE_SHIFT) & 7
    }

    fn set_bits(&mut self, mask: u16, value: u16) {
        self.bits = (self.bits & !mask) | (value & mask);
    }

    /// The indent and the decoration color and thickness.
    pub fn rare(&self) -> TextRare {
        if self.rare == 0 {
            return TextRare::default();
        }
        let table = RARE.read().unwrap_or_else(|p| p.into_inner());
        table.get(self.rare as usize - 1).copied().unwrap_or_default()
    }

    /// Change the rare values. (More than 65535 different sets: the new
    /// one is dropped.)
    fn set_rare(&mut self, change: impl FnOnce(&mut TextRare)) {
        let mut r = self.rare();
        change(&mut r);
        self.rare = if r == TextRare::default() {
            0
        } else {
            let mut table = RARE.write().unwrap_or_else(|p| p.into_inner());
            match table.iter().position(|x| *x == r) {
                Some(i) => i as u16 + 1,
                None if table.len() < u16::MAX as usize => {
                    table.push(r);
                    table.len() as u16
                }
                None => 0,
            }
        };
    }
}

/// Compute the style of `node` given its parent's text style.
pub fn compute(ctx: &Context, node: NodeId, parent_text: &TextStyle) -> ComputedStyle {
    compute_layered(ctx, node, parent_text, &[], &LenEnv::default(), &mut Vec::new())
}

/// Like [`compute`], with a stylesheet layer. A value comes from, in order:
/// the node itself (set from code or inline `style`), then `sheet` (the CSS
/// cascade: the winning values, already converted to the property's kind),
/// then the parent (inherited properties only), then the type default.
/// Values that cannot be used (an unsupported `transform`) are skipped and
/// reported in `warnings`.
///
/// `env` says what `rem` and the viewport units measure (its `em` is not
/// read: `em` is the font size of the parent for `font-size`, of the node
/// for the rest). A `rem` that is not a number means "this node is the
/// root": `rem` is then its own font size. What was used is noted in
/// `env.used`.
///
/// The work follows what is declared: the style starts as the type's
/// defaults (made once per type, see [`StyleBase`]) and only the values of
/// the sheet and of the node are applied on top.
pub fn compute_layered(ctx: &Context, node: NodeId, parent_text: &TextStyle, sheet: &[(Atom, Value)], env: &LenEnv, warnings: &mut Vec<String>) -> ComputedStyle {
    let base = ctx.type_info(node).map(|t| t.style_base.get_or_init(|| StyleBase::new(ctx, t)));
    let mut late = Late::default();
    let mut cs = match base {
        Some(base) => {
            late = Late { transform: base.transform.as_ref(), origin: base.origin.as_ref(), ..Late::default() };
            ComputedStyle { text: *parent_text, ..base.style.clone() }
        }
        None => blank(*parent_text),
    };
    cs.text.bidi = UnicodeBidi::Normal;
    cs.text.bits &= !TextStyle::ELLIPSIS;
    cs.text.rise = 0.0;
    // A type that overrides an inherited property's default (like `b` for
    // font-weight) uses that default instead of the parent's value, the way a
    // browser's built-in stylesheet does.
    let inherited = base.map_or(&[][..], |b| &b.text);
    let own = ctx.node(node).map_or(&[][..], |n| &n.props);
    // later values win: type defaults, then the sheet, then the node
    let all = || inherited.iter().chain(sheet).chain(own);
    // The font size and the text color first: `em` lengths and
    // `currentColor` in the other values read them.
    let is_root = env.rem.is_nan();
    let mut local = LenEnv::new(parent_text.font_size, if is_root { TextStyle::ROOT.font_size } else { env.rem }, env.viewport);
    // (a value of `Null` in the sheet is CSS `inherit` for a text property)
    for (name, value) in all().filter(|(name, _)| matches!(*name, a::FONT_SIZE | a::COLOR)) {
        match value {
            Value::Null => inherit_text(&mut cs.text, parent_text, *name),
            _ => apply(ctx, &mut cs, &mut late, &local, *name, value),
        }
    }
    local.em = cs.text.font_size;
    if is_root {
        local.rem = cs.text.font_size;
    }
    for (name, value) in all().filter(|(name, _)| !matches!(*name, a::FONT_SIZE | a::COLOR)) {
        match value {
            Value::Null => inherit_text(&mut cs.text, parent_text, *name),
            _ => apply(ctx, &mut cs, &mut late, &local, *name, value),
        }
    }
    env.used.set(env.used.get() | local.used.get());
    finish(&mut cs, late, warnings);
    cs
}

/// The text properties CSS `inherit` copies from the parent's computed
/// style ([`inherits_computed`]).
const INHERIT_COMPUTED: [Atom; 9] = [a::COLOR, a::FONT_SIZE, a::FONT_WEIGHT, a::FONT_STYLE, a::FONT_FAMILY, a::LINE_HEIGHT, a::LETTER_SPACING, a::TEXT_ALIGN, a::VISIBILITY];

/// True for the properties whose `inherit` is a `Value::Null` in the sheet
/// values of [`compute_layered`]: the parent's computed value is copied.
pub fn inherits_computed(name: Atom) -> bool {
    INHERIT_COMPUTED.contains(&name)
}

/// CSS `inherit` for one text property: the parent's computed value, also
/// where the node's type has a default of its own.
fn inherit_text(t: &mut TextStyle, parent: &TextStyle, name: Atom) {
    match name {
        a::COLOR => t.color = parent.color,
        a::FONT_SIZE => t.font_size = parent.font_size,
        a::FONT_WEIGHT => t.bold = parent.bold,
        a::FONT_STYLE => t.italic = parent.italic,
        a::FONT_FAMILY => t.family = parent.family,
        a::LINE_HEIGHT => t.line_height = parent.line_height,
        a::LETTER_SPACING => t.letter_spacing = parent.letter_spacing,
        a::TEXT_ALIGN => t.align = parent.align,
        a::VISIBILITY => t.hidden = parent.hidden,
        _ => {}
    }
}

/// The style every node of one type starts from: the type's defaults for
/// all properties that are not inherited. Made once per type.
#[derive(Clone, Debug)]
pub struct StyleBase {
    style: ComputedStyle,
    /// Inherited (text) properties whose default this type or one of its
    /// bases (not `node` itself) declares: they win over the parent's value.
    text: Vec<(Atom, Value)>,
    transform: Option<Value>,
    origin: Option<Value>,
}

impl StyleBase {
    fn new(ctx: &Context, ty: &TypeInfo) -> StyleBase {
        let node_type = ctx.registry().node_type();
        let mut style = blank(TextStyle::ROOT);
        let mut late = Late::default();
        let mut text = Vec::new();
        for p in &ty.props {
            let declared = Some(p.declared_by) != node_type;
            match p.name {
                a::COLOR | a::FONT_SIZE | a::FONT_WEIGHT | a::FONT_STYLE | a::FONT_FAMILY | a::LINE_HEIGHT | a::LETTER_SPACING | a::TEXT_ALIGN | a::DIRECTION | a::WHITE_SPACE | a::FONT_SMOOTH | a::TEXT_RENDERING | a::VISIBILITY
                | a::TEXT_DECORATION_LINE | a::TEXT_DECORATION_STYLE | a::TEXT_DECORATION_COLOR | a::TEXT_DECORATION_THICKNESS | a::TEXT_TRANSFORM | a::WORD_BREAK | a::OVERFLOW_WRAP | a::TEXT_INDENT | a::FONT_VARIANT_NUMERIC => {
                    if declared {
                        text.push((p.name, p.default.clone()));
                    }
                }
                // a placement counts only when the node or the sheet sets it;
                // a transform also when a derived type declares one
                a::GRID_COLUMN | a::GRID_ROW | a::GRID_ROW_START | a::GRID_ROW_END | a::GRID_COLUMN_START | a::GRID_COLUMN_END => {}
                // so do the longhands of margin, padding, gap and overflow:
                // their defaults must not undo the shorthand of a type
                a::MARGIN_TOP | a::MARGIN_RIGHT | a::MARGIN_BOTTOM | a::MARGIN_LEFT | a::PADDING_TOP | a::PADDING_RIGHT | a::PADDING_BOTTOM | a::PADDING_LEFT | a::ROW_GAP | a::COLUMN_GAP | a::OVERFLOW_X | a::OVERFLOW_Y => {}
                a::TRANSFORM | a::TRANSFORM_ORIGIN if !declared => {}
                // no gradient (the blank style has none): the default color,
                // transparent, would be a gradient to transparent
                a::BACKGROUND_GRADIENT_TO if !declared => {}
                _ => apply(ctx, &mut style, &mut late, &LenEnv::default(), p.name, &p.default),
            }
        }
        StyleBase { style, text, transform: late.transform.cloned(), origin: late.origin.cloned() }
    }
}

/// Values that are read at the end, when the others are known.
#[derive(Default)]
struct Late<'v> {
    transform: Option<&'v Value>,
    /// Only matters with a transform.
    origin: Option<&'v Value>,
    /// The logical margins and paddings that are set (nearly no node has
    /// one). Which side they are is known when the direction is.
    logical: Option<Box<Logical>>,
    /// `overflow-x` and `overflow-y`, where set after `overflow`.
    overflow: (Option<L::Overflow>, Option<L::Overflow>),
    /// A column gap was declared (else it is 1em between columns).
    gap_set: bool,
    /// `column-rule-width` (default 3), `-style` is a line, `-color`
    /// (default: the text color).
    rule: (Option<f32>, bool, Option<u32>),
    /// `grid-row-start`, `grid-row-end`, `grid-column-start` and
    /// `grid-column-end`, where set: they win over `grid-row` and
    /// `grid-column`.
    lines: [Option<L::GridLine>; 4],
}

/// `margin-inline-start`, `margin-inline-end`, `padding-inline-start` and
/// `padding-inline-end`, where set.
#[derive(Default)]
struct Logical {
    margin: (Option<L::Dimension>, Option<L::Dimension>),
    padding: (Option<L::Dimension>, Option<L::Dimension>),
}

impl Logical {
    /// Put the values on the sides they mean in a style with direction `rtl`.
    fn apply(&self, s: &mut L::Style) {
        for (edges, (start, end)) in [(&mut s.margin, self.margin), (&mut s.padding, self.padding)] {
            let (left, right) = if s.rtl { (end, start) } else { (start, end) };
            if let Some(d) = left {
                edges.left = d;
            }
            if let Some(d) = right {
                edges.right = d;
            }
        }
    }
}

/// A style with nothing declared.
fn blank(text: TextStyle) -> ComputedStyle {
    let paint = PaintStyle { background: 0, gradient_to: 0, border_width: 0.0, border_color: 0, border_radius: 0.0, opacity: 1.0, clip: false, shadow: None, transform: None };
    ComputedStyle { layout: L::Style::default(), paint, text, vertical_align: VerticalAlign::Baseline, scroll: ScrollStyle::default(), z_index: None, sticky: false, column_rule: None }
}

/// Apply one declared value (already of the property's kind) to a style.
/// Properties that are not style properties do nothing.
fn apply<'v>(ctx: &Context, cs: &mut ComputedStyle, late: &mut Late<'v>, env: &LenEnv, name: Atom, value: &'v Value) {
    let current = cs.text.color;
    let s = &mut cs.layout;
    let v = || value.clone();
    let px = |e: [f32; 4]| L::Edges { top: L::Dimension::Px(e[0]), right: L::Dimension::Px(e[1]), bottom: L::Dimension::Px(e[2]), left: L::Dimension::Px(e[3]) };
    let text = || value.as_str().unwrap_or_default();
    let items = |x: Atom| match x {
        x if x == a::FLEX_START => L::AlignItems::FlexStart,
        x if x == a::FLEX_END => L::AlignItems::FlexEnd,
        x if x == a::CENTER => L::AlignItems::Center,
        x if x == a::BASELINE => L::AlignItems::Baseline,
        _ => L::AlignItems::Stretch,
    };
    let own = |x: Atom| match x {
        x if x == a::FLEX_START => L::AlignSelf::FlexStart,
        x if x == a::FLEX_END => L::AlignSelf::FlexEnd,
        x if x == a::CENTER => L::AlignSelf::Center,
        x if x == a::STRETCH => L::AlignSelf::Stretch,
        x if x == a::BASELINE => L::AlignSelf::Baseline,
        _ => L::AlignSelf::Auto,
    };
    match name {
        a::DISPLAY => {
            s.display = match atom(v()) {
                x if x == a::NONE => L::Display::None,
                // inline flow is the text node's job; inside, these are blocks
                x if x == a::BLOCK || x == a::INLINE || x == a::INLINE_BLOCK => L::Display::Block,
                x if x == a::GRID || x == a::INLINE_GRID => L::Display::Grid,
                x if x == a::CONTENTS => L::Display::Contents,
                _ => L::Display::Flex,
            }
        }
        a::POSITION => {
            let x = atom(v());
            s.position = match x {
                a::ABSOLUTE => L::Position::Absolute,
                a::FIXED => L::Position::Fixed,
                _ => L::Position::Relative,
            };
            // (a sticky node is in the flow; it is moved when it is drawn)
            cs.sticky = x == a::STICKY;
        }
        a::Z_INDEX => cs.z_index = text().trim().parse().ok(),
        a::VISIBILITY => cs.text.hidden = atom(v()) != a::VISIBLE,
        a::TOP => s.inset.top = len(value, env),
        a::RIGHT => s.inset.right = len(value, env),
        a::BOTTOM => s.inset.bottom = len(value, env),
        a::LEFT => s.inset.left = len(value, env),
        a::WIDTH => s.size.width = len(value, env),
        a::HEIGHT => s.size.height = len(value, env),
        a::MIN_WIDTH => s.min_size.width = len(value, env),
        a::MIN_HEIGHT => s.min_size.height = len(value, env),
        a::MAX_WIDTH => s.max_size.width = len(value, env),
        a::MAX_HEIGHT => s.max_size.height = len(value, env),
        a::FLEX_GROW => s.flex_grow = f(v(), 0.0),
        a::FLEX_SHRINK => s.flex_shrink = f(v(), 1.0),
        a::FLEX_BASIS => s.flex_basis = len(value, env),
        a::MARGIN => s.margin = px(edges(v())),
        a::PADDING => s.padding = px(edges(v())),
        a::MARGIN_TOP => s.margin.top = len(value, env),
        a::MARGIN_RIGHT => s.margin.right = len(value, env),
        a::MARGIN_BOTTOM => s.margin.bottom = len(value, env),
        a::MARGIN_LEFT => s.margin.left = len(value, env),
        // (padding has no auto)
        a::PADDING_TOP => s.padding.top = no_auto(len(value, env)),
        a::PADDING_RIGHT => s.padding.right = no_auto(len(value, env)),
        a::PADDING_BOTTOM => s.padding.bottom = no_auto(len(value, env)),
        a::PADDING_LEFT => s.padding.left = no_auto(len(value, env)),
        a::ROW_GAP => s.gap.height = num(value, env).unwrap_or(0.0).max(0.0),
        a::COLUMN_GAP => {
            let gap = num(value, env).unwrap_or(0.0);
            // (negative: `normal`)
            late.gap_set = gap >= 0.0;
            s.gap.width = gap.max(0.0);
        }
        a::COLUMN_COUNT => s.columns.count = if let Value::Int(n) = value { (*n).clamp(0, u16::MAX as i64) as u16 } else { 0 },
        a::COLUMN_WIDTH => s.columns.width = if let L::Dimension::Px(w) = len(value, env) { w.max(0.0) } else { 0.0 },
        a::COLUMN_FILL => s.columns.fill_auto = atom(v()) == a::AUTO,
        a::COLUMN_SPAN => s.column_span = atom(v()) == a::ALL,
        a::BREAK_INSIDE => s.break_avoid = atom(v()) != a::AUTO,
        a::CONTAINER_TYPE => {
            s.contain = match atom(v()) {
                a::INLINE_SIZE => 1,
                a::SIZE => 3,
                _ => 0,
            }
        }
        a::COLUMN_RULE_WIDTH => late.rule.0 = num(value, env),
        a::COLUMN_RULE_STYLE => late.rule.1 = !matches!(atom(v()), a::NONE | a::HIDDEN),
        a::COLUMN_RULE_COLOR => late.rule.2 = Some(color(value, current)),
        a::MARGIN_INLINE_START | a::MARGIN_INLINE_END | a::PADDING_INLINE_START | a::PADDING_INLINE_END => {
            // (auto: not set; a later value that is auto takes an earlier one back)
            let d = Some(len(value, env)).filter(|d| *d != L::Dimension::Auto);
            if d.is_some() || late.logical.is_some() {
                let l = late.logical.get_or_insert_default();
                match name {
                    a::MARGIN_INLINE_START => l.margin.0 = d,
                    a::MARGIN_INLINE_END => l.margin.1 = d,
                    a::PADDING_INLINE_START => l.padding.0 = d,
                    _ => l.padding.1 = d,
                }
            }
        }
        a::BORDER_WIDTH => {
            let bw = num(value, env).unwrap_or(0.0).max(0.0);
            s.border = L::Edges::all(bw);
            cs.paint.border_width = bw;
        }
        a::GAP => {
            let gap = num(value, env).unwrap_or(0.0);
            late.gap_set = gap >= 0.0;
            let gap = gap.max(0.0);
            s.gap = L::Size { width: gap, height: gap };
        }
        a::FLEX_DIRECTION => {
            s.flex_direction = match atom(v()) {
                x if x == a::COLUMN => L::FlexDirection::Column,
                x if x == a::ROW_REVERSE => L::FlexDirection::RowReverse,
                x if x == a::COLUMN_REVERSE => L::FlexDirection::ColumnReverse,
                _ => L::FlexDirection::Row,
            }
        }
        a::FLEX_WRAP => {
            s.flex_wrap = match atom(v()) {
                a::WRAP => L::FlexWrap::Wrap,
                a::WRAP_REVERSE => L::FlexWrap::WrapReverse,
                _ => L::FlexWrap::NoWrap,
            }
        }
        a::ORDER => s.order = if let Value::Int(n) = value { (*n).clamp(i32::MIN as i64, i32::MAX as i64) as i32 } else { 0 },
        a::BOX_SIZING => s.content_box = atom(v()) == a::CONTENT_BOX,
        a::ASPECT_RATIO => s.aspect_ratio = value.as_f32().filter(|r| r.is_finite() && *r > 0.0),
        a::JUSTIFY_CONTENT => {
            s.justify_content = match atom(v()) {
                x if x == a::FLEX_END => L::JustifyContent::FlexEnd,
                x if x == a::CENTER => L::JustifyContent::Center,
                x if x == a::SPACE_BETWEEN => L::JustifyContent::SpaceBetween,
                x if x == a::SPACE_AROUND => L::JustifyContent::SpaceAround,
                x if x == a::SPACE_EVENLY => L::JustifyContent::SpaceEvenly,
                _ => L::JustifyContent::FlexStart,
            }
        }
        a::ALIGN_ITEMS => s.align_items = items(atom(v())),
        a::ALIGN_SELF => s.align_self = own(atom(v())),
        a::ALIGN_CONTENT => {
            s.align_content = match atom(v()) {
                x if x == a::FLEX_START => L::AlignContent::FlexStart,
                x if x == a::FLEX_END => L::AlignContent::FlexEnd,
                x if x == a::CENTER => L::AlignContent::Center,
                x if x == a::SPACE_BETWEEN => L::AlignContent::SpaceBetween,
                x if x == a::SPACE_AROUND => L::AlignContent::SpaceAround,
                _ => L::AlignContent::Stretch,
            }
        }
        // grid: track lists and placements are CSS strings parsed by rf-layout
        // (an invalid value falls back to the default, like an invalid CSS
        // declaration). `finish` drops them from boxes that are no grid.
        a::GRID_TEMPLATE_COLUMNS => s.grid_mut().columns = L::parse_tracks(text()).unwrap_or_default(),
        a::GRID_TEMPLATE_ROWS => s.grid_mut().rows = L::parse_tracks(text()).unwrap_or_default(),
        a::GRID_AUTO_COLUMNS => s.grid_mut().auto_columns = L::parse_track(text()).unwrap_or_default(),
        a::GRID_AUTO_ROWS => s.grid_mut().auto_rows = L::parse_track(text()).unwrap_or_default(),
        a::GRID_AUTO_FLOW => {
            s.grid_mut().auto_flow = match atom(v()) {
                x if x == a::COLUMN => L::GridAutoFlow::Column,
                x if x == a::ROW_DENSE => L::GridAutoFlow::RowDense,
                x if x == a::COLUMN_DENSE => L::GridAutoFlow::ColumnDense,
                _ => L::GridAutoFlow::Row,
            }
        }
        a::JUSTIFY_ITEMS => s.grid_mut().justify_items = items(atom(v())),
        // placement is kept on every node: its parent may be a grid
        a::GRID_COLUMN => s.grid_column = L::parse_placement(text()).unwrap_or(L::GridPlacement::AUTO),
        a::GRID_ROW => s.grid_row = L::parse_placement(text()).unwrap_or(L::GridPlacement::AUTO),
        a::GRID_ROW_START | a::GRID_ROW_END | a::GRID_COLUMN_START | a::GRID_COLUMN_END if !text().trim().is_empty() => {
            let k = [a::GRID_ROW_START, a::GRID_ROW_END, a::GRID_COLUMN_START, a::GRID_COLUMN_END].iter().position(|x| *x == name).unwrap_or(0);
            // (one line: a placement without a `/`)
            let line = L::parse_placement(text()).ok().filter(|_| !text().contains('/')).map(|p| p.start);
            late.lines[k] = Some(line.unwrap_or(L::GridLine::Auto));
        }
        a::JUSTIFY_SELF => s.justify_self = own(atom(v())),
        a::OVERFLOW => {
            s.overflow = overflow(atom(v()));
            late.overflow = (None, None);
        }
        a::OVERFLOW_X => late.overflow.0 = Some(overflow(atom(v()))),
        a::OVERFLOW_Y => late.overflow.1 = Some(overflow(atom(v()))),
        a::TRANSFORM => late.transform = Some(value),
        a::TRANSFORM_ORIGIN => late.origin = Some(value),
        a::BACKGROUND_COLOR => cs.paint.background = color(value, current),
        a::BACKGROUND_GRADIENT_TO => {
            cs.paint.gradient_to = match color(value, current) {
                // a transparent end is still a gradient (0 is none)
                0 if matches!(value, Value::Color(_)) || matches!(value, Value::Atom(a::CURRENTCOLOR)) => GRADIENT_TO_CLEAR,
                c => c,
            }
        }
        a::BORDER_COLOR => cs.paint.border_color = color(value, current),
        a::BORDER_RADIUS => cs.paint.border_radius = num(value, env).unwrap_or(0.0).max(0.0),
        a::OPACITY => cs.paint.opacity = num_or_percent(value, env, 1.0).unwrap_or(1.0).clamp(0.0, 1.0),
        a::BOX_SHADOW => cs.paint.shadow = value.as_str().and_then(Shadow::parse),
        // (`currentColor` here is the parent's color: the value so far)
        a::COLOR => cs.text.color = color(value, current),
        // (`em` and a percentage are of the parent's font size: `env.em` here)
        a::FONT_SIZE => {
            if let Some(size) = num_or_percent(value, env, env.em) {
                cs.text.font_size = size.max(1.0);
            }
        }
        a::FONT_WEIGHT => cs.text.bold = atom(v()) == a::BOLD,
        a::FONT_STYLE => cs.text.italic = atom(v()) != a::NORMAL,
        a::LETTER_SPACING => {
            if let Some(space) = num(value, env).filter(|v| v.is_finite()) {
                cs.text.letter_spacing = space;
            }
        }
        a::FONT_FAMILY => {
            cs.text.family = match value.as_str().map(str::trim) {
                Some("mono") => FontFamily::MONO,
                Some("sans") | Some("") | None => FontFamily::SANS,
                Some(list) => FontFamily(ctx.intern(list)),
            }
        }
        a::LINE_HEIGHT => {
            // a number is a multiple of the font size; so is a percentage;
            // a length (`20px`, `1.5em`) is divided by the font size
            let h = match value {
                Value::Length(Length { unit: LengthUnit::Percent, value, .. }) => Some(value / 100.0),
                Value::Length(l) => l.resolve_px(env).map(|px| px / cs.text.font_size),
                v => v.as_f32(),
            };
            if let Some(h) = h {
                cs.text.line_height = h.max(0.1);
            }
        }
        a::TEXT_ALIGN => {
            cs.text.align = match atom(v()) {
                x if x == a::CENTER => TextAlign::Center,
                x if x == a::END => TextAlign::End,
                x if x == a::LEFT => TextAlign::Left,
                x if x == a::RIGHT => TextAlign::Right,
                _ => TextAlign::Start,
            }
        }
        a::DIRECTION => cs.text.rtl = atom(v()) == a::RTL,
        a::DIR => match atom(v()) {
            x if x == a::RTL => cs.text.rtl = true,
            x if x == a::LTR => cs.text.rtl = false,
            _ => {}
        },
        a::UNICODE_BIDI => {
            cs.text.bidi = match atom(v()) {
                x if x == a::BIDI_OVERRIDE => UnicodeBidi::Override,
                x if x == a::PLAINTEXT => UnicodeBidi::Plaintext,
                _ => UnicodeBidi::Normal,
            }
        }
        a::WHITE_SPACE => {
            let x = atom(v());
            cs.text.nowrap = matches!(x, a::NOWRAP | a::PRE);
            cs.text.set_bits(TextStyle::BREAK_SPACES, if x == a::BREAK_SPACES { TextStyle::BREAK_SPACES } else { 0 });
        }
        a::TEXT_DECORATION_LINE => {
            let mut lines = 0;
            for word in text().split_ascii_whitespace() {
                lines |= match word {
                    "underline" => TextStyle::UNDERLINE,
                    "overline" => TextStyle::OVERLINE,
                    "line-through" => TextStyle::LINE_THROUGH,
                    _ => 0,
                };
            }
            cs.text.set_bits(TextStyle::DECORATION, lines);
        }
        a::TEXT_DECORATION_STYLE => {
            let style = match atom(v()) {
                a::DOUBLE => 1,
                a::DOTTED => 2,
                a::DASHED => 3,
                a::WAVY => 4,
                _ => 0,
            };
            cs.text.set_bits(7 << TextStyle::DECORATION_STYLE_SHIFT, style << TextStyle::DECORATION_STYLE_SHIFT);
        }
        // (`currentColor` stays 0: the line follows the text color when it is drawn)
        a::TEXT_DECORATION_COLOR => {
            let c = color(value, 0);
            if c != 0 || cs.text.rare != 0 {
                cs.text.set_rare(|r| r.decoration_color = c);
            }
        }
        a::TEXT_DECORATION_THICKNESS => {
            let t = num(value, env).unwrap_or(0.0).max(0.0);
            if t != 0.0 || cs.text.rare != 0 {
                cs.text.set_rare(|r| r.decoration_thickness = t);
            }
        }
        a::TEXT_OVERFLOW => cs.text.set_bits(TextStyle::ELLIPSIS, if atom(v()) == a::ELLIPSIS { TextStyle::ELLIPSIS } else { 0 }),
        a::TEXT_TRANSFORM => {
            let t = match atom(v()) {
                a::UPPERCASE => 1,
                a::LOWERCASE => 2,
                a::CAPITALIZE => 3,
                _ => 0,
            };
            cs.text.set_bits(TextStyle::TRANSFORM, t << TextStyle::TRANSFORM_SHIFT);
        }
        a::WORD_BREAK => {
            let b = match atom(v()) {
                a::BREAK_ALL => TextStyle::BREAK_ALL,
                a::KEEP_ALL => TextStyle::KEEP_ALL,
                _ => 0,
            };
            cs.text.set_bits(TextStyle::BREAK_ALL | TextStyle::KEEP_ALL, b);
        }
        a::OVERFLOW_WRAP => cs.text.set_bits(TextStyle::KEEP_WORDS, if atom(v()) == a::NORMAL { TextStyle::KEEP_WORDS } else { 0 }),
        a::TEXT_INDENT => match value {
            Value::Length(Length { unit: LengthUnit::Percent, value, .. }) => {
                let p = *value;
                cs.text.set_rare(|r| r.indent = p);
                cs.text.bits |= TextStyle::INDENT_PERCENT;
            }
            v => {
                let px = num(v, env).unwrap_or(0.0);
                if px != 0.0 || cs.text.rare != 0 {
                    cs.text.set_rare(|r| r.indent = px);
                }
                cs.text.bits &= !TextStyle::INDENT_PERCENT;
            }
        },
        a::FONT_VARIANT_NUMERIC => {
            let on = text().split_ascii_whitespace().any(|w| w == "tabular-nums");
            cs.text.set_bits(TextStyle::TABULAR, if on { TextStyle::TABULAR } else { 0 });
        }
        a::FONT_SMOOTH => {
            cs.text.smooth = match atom(v()) {
                x if x == a::SUBPIXEL => FontSmooth::Subpixel,
                x if x == a::GRAYSCALE => FontSmooth::Grayscale,
                x if x == a::NONE => FontSmooth::None,
                _ => FontSmooth::Auto,
            }
        }
        a::TEXT_RENDERING => {
            cs.text.rendering = match atom(v()) {
                x if x == a::OPTIMIZELEGIBILITY => TextRendering::OptimizeLegibility,
                x if x == a::GEOMETRICPRECISION => TextRendering::GeometricPrecision,
                x if x == a::OPTIMIZESPEED => TextRendering::OptimizeSpeed,
                _ => TextRendering::Auto,
            }
        }
        a::VERTICAL_ALIGN => {
            cs.vertical_align = match value {
                Value::Length(Length { unit: LengthUnit::Percent, value, .. }) => VerticalAlign::RaisePercent(*value),
                Value::Length(l) => VerticalAlign::Raise(l.resolve_px(env).unwrap_or(0.0)),
                _ => match atom(v()) {
                    a::MIDDLE => VerticalAlign::Middle,
                    a::TOP => VerticalAlign::Top,
                    a::BOTTOM => VerticalAlign::Bottom,
                    a::SUB => VerticalAlign::Sub,
                    a::SUPER => VerticalAlign::Super,
                    a::TEXT_TOP => VerticalAlign::TextTop,
                    a::TEXT_BOTTOM => VerticalAlign::TextBottom,
                    _ => VerticalAlign::Baseline,
                },
            }
        }
        a::SCROLL_BEHAVIOR => cs.scroll.smooth = atom(v()) == a::SMOOTH,
        a::OVERSCROLL_BEHAVIOR => {
            cs.scroll.overscroll = match atom(v()) {
                x if x == a::CONTAIN => Overscroll::Contain,
                x if x == a::NONE => Overscroll::None,
                _ => Overscroll::Auto,
            }
        }
        // a value that cannot be read counts as none
        a::SCROLL_SNAP_TYPE => (cs.scroll.snap_x, cs.scroll.snap_y, cs.scroll.snap_mandatory) = ScrollStyle::parse_snap_type(text()).unwrap_or_default(),
        a::SCROLL_SNAP_ALIGN => cs.scroll.snap_align = ScrollStyle::parse_snap_align(text()).unwrap_or_default(),
        a::SCROLL_PADDING => cs.scroll.padding = edges(v()).map(|e| e.max(0.0)),
        a::SCROLL_DRAG => cs.scroll.mouse_drag = atom(v()) == a::MOUSE,
        _ => {}
    }
}

/// What depends on several values: grid properties count on a grid only,
/// the box clips when it does not show its overflow, and the transform.
fn finish(cs: &mut ComputedStyle, late: Late, warnings: &mut Vec<String>) {
    // how far a span with this style is raised on its line
    cs.text.rise = cs.vertical_align.raise(cs.text.font_size, cs.text.line_height);
    let s = &mut cs.layout;
    // the layout mirrors with the text direction, and the logical sides
    // become real ones
    s.rtl = cs.text.rtl;
    if let Some(logical) = &late.logical {
        logical.apply(s);
    }
    let lines = late.lines;
    for (side, line) in [&mut s.grid_row.start, &mut s.grid_row.end, &mut s.grid_column.start, &mut s.grid_column.end].into_iter().zip(lines) {
        if let Some(line) = line {
            *side = line;
        }
    }
    if s.display != L::Display::Grid {
        s.grid = None;
    } else if s.grid.as_deref() == Some(&L::GridTemplate::DEFAULT) {
        // (all at their defaults: the same as none, so styles compare equal)
        s.grid = None;
    }
    // one mode for the box: the stronger of the two directions
    if let (x, y) = late.overflow
        && (x.is_some() || y.is_some())
    {
        let rank = |o: L::Overflow| match o {
            L::Overflow::Visible => 0,
            L::Overflow::Hidden => 1,
            L::Overflow::Scroll => 2,
        };
        let (x, y) = (x.unwrap_or(s.overflow), y.unwrap_or(s.overflow));
        s.overflow = if rank(x) >= rank(y) { x } else { y };
    }
    cs.paint.clip = s.overflow != L::Overflow::Visible;
    // columns are for block boxes
    if s.display != L::Display::Block {
        s.columns = L::Columns::default();
    }
    cs.column_rule = None;
    if s.columns.any() {
        if !late.gap_set && s.gap.width == 0.0 {
            // `column-gap: normal` between columns
            s.gap.width = cs.text.font_size;
        }
        let width = late.rule.0.unwrap_or(3.0);
        if late.rule.1 && width > 0.0 {
            cs.column_rule = Some(Box::new(ColumnRule { width, color: late.rule.2.unwrap_or(cs.text.color) }));
        }
    }
    // nearly no node has a transform; the origin only matters with one
    let list: TransformList = parsed(late.transform.cloned(), TransformList::parse, warnings);
    cs.paint.transform = (!list.is_none()).then(|| Box::new(NodeTransform { list, origin: transform_origin(late.origin.cloned(), warnings) }));
}
