//! Style resolution: reflected properties -> computed layout + paint style.
//! Inherited properties (color, font-*) fall back to the parent's computed value.

use crate::transform3d as m3;
use crate::atom::Atom;
use crate::builtin::atoms as a;
use crate::context::Context;
use crate::tree::NodeId;
use crate::types::TypeInfo;
use crate::anchoring::{self, AnchorExpr, AnchorStyle, PositionAnchor, PositionArea, TryOption, TryOrder};
use crate::math::LenEnv;
use crate::value::{Length, LengthUnit, Value};
use crate::deco::{BoxDeco, Line, Side, TextShadows};
use crate::effects::{Blend, ClipPath, FilterList, NodeEffects};
use crate::intern::{Interned, Table};
use rf_util::mem::Counter;
use std::sync::{Arc, LazyLock};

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
    /// Lines that wrap fill the width.
    Justify,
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
    pub fn raise(self, font_size: f32, line_px: f32) -> f32 {
        match self {
            VerticalAlign::Sub => -font_size / 5.0,
            VerticalAlign::Super => font_size / 3.0,
            VerticalAlign::Raise(px) => px,
            VerticalAlign::RaisePercent(p) => line_px * p / 100.0,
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
    /// font-weight: 100 to 900 (400 is normal, 700 is bold).
    pub weight: u16,
    /// font-style: italic or oblique
    pub italic: bool,
    pub family: FontFamily,
    /// A multiple of `font_size`. [`TextStyle::LINE_HEIGHT_NORMAL`] (0) is
    /// `line-height: normal`: the text layout takes the height from the
    /// font's metrics.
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
    /// text-shadow
    pub shadows: TextShadows,
    /// The rarer text properties, packed: see the constants of [`TextStyle`].
    pub bits: u32,
    /// `vertical-align` of a span as px above the baseline. Not inherited.
    pub rise: f32,
    /// The text values few nodes set ([`TextRare`]), as a number in a
    /// table shared by the program; 0: none is set. Read with
    /// [`TextStyle::rare`]. This keeps the style small: it is copied and
    /// compared for every node.
    pub rare: u32,
}

/// Split on spaces that are not inside parentheses.
pub(crate) fn split_spaces(s: &str) -> Vec<&str> {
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
pub(crate) fn px_percent(s: &str) -> Option<(f32, f32)> {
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
    /// `skew(ax, ay)`: degrees.
    Skew(f32, f32),
    /// `matrix(a, b, c, d, e, f)`.
    Matrix([f32; 6]),
    /// `translate3d()`, `translateZ()`: like `Translate`, and `z` px towards the eye.
    Translate3d { x: f32, y: f32, x_percent: f32, y_percent: f32, z: f32 },
    /// `rotate3d(x, y, z, angle)`, `rotateX()`, `rotateY()`: degrees around the axis.
    Rotate3d { x: f32, y: f32, z: f32, degrees: f32 },
    /// `scale3d()`, `scaleZ()`.
    Scale3d(f32, f32, f32),
    /// `perspective(d)`: the eye is `d` px in front. 0 is `none`.
    Perspective(f32),
    /// `matrix3d()`: 16 numbers, column by column.
    Matrix3d([f32; 16]),
}

impl TransformFn {
    /// This function, or for an unused slot the function of `other`'s kind
    /// that changes nothing.
    fn or_still_like(self, other: &TransformFn) -> TransformFn {
        if self != TransformFn::None {
            return self;
        }
        match other {
            TransformFn::None => TransformFn::None,
            TransformFn::Translate { .. } => TransformFn::Translate { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0 },
            TransformFn::Rotate(_) => TransformFn::Rotate(0.0),
            TransformFn::Scale(..) => TransformFn::Scale(1.0, 1.0),
            TransformFn::Skew(..) => TransformFn::Skew(0.0, 0.0),
            TransformFn::Matrix(_) => TransformFn::Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            TransformFn::Translate3d { .. } => TransformFn::Translate3d { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0, z: 0.0 },
            TransformFn::Rotate3d { x, y, z, .. } => TransformFn::Rotate3d { x: *x, y: *y, z: *z, degrees: 0.0 },
            TransformFn::Scale3d(..) => TransformFn::Scale3d(1.0, 1.0, 1.0),
            TransformFn::Perspective(_) => TransformFn::Perspective(0.0),
            TransformFn::Matrix3d(_) => TransformFn::Matrix3d(m3::IDENTITY),
        }
    }

    /// True for a function that can move things out of the plane.
    pub fn is_3d(&self) -> bool {
        matches!(self, TransformFn::Translate3d { .. } | TransformFn::Rotate3d { .. } | TransformFn::Scale3d(..) | TransformFn::Perspective(_) | TransformFn::Matrix3d(_))
    }

    /// The function as a 4x4 matrix for a border box `width x height`.
    pub fn matrix3d(&self, width: f32, height: f32) -> m3::Mat4 {
        match *self {
            TransformFn::None => m3::IDENTITY,
            TransformFn::Translate { x, y, x_percent, y_percent } => m3::translate(x + x_percent * width / 100.0, y + y_percent * height / 100.0, 0.0),
            TransformFn::Translate3d { x, y, x_percent, y_percent, z } => m3::translate(x + x_percent * width / 100.0, y + y_percent * height / 100.0, z),
            TransformFn::Rotate(degrees) => m3::rotate(0.0, 0.0, 1.0, degrees),
            TransformFn::Rotate3d { x, y, z, degrees } => m3::rotate(x, y, z, degrees),
            TransformFn::Scale(x, y) => m3::scale(x, y, 1.0),
            TransformFn::Scale3d(x, y, z) => m3::scale(x, y, z),
            TransformFn::Skew(ax, ay) => m3::skew(ax, ay),
            TransformFn::Matrix(m) => m3::from_2d(&m),
            TransformFn::Perspective(d) => m3::perspective(d),
            TransformFn::Matrix3d(m) => m,
        }
    }

    /// The same function with the 3D form of its kind (`translate` as
    /// `translate3d`): how functions of one family are blended.
    fn widened(self) -> TransformFn {
        match self {
            TransformFn::Translate { x, y, x_percent, y_percent } => TransformFn::Translate3d { x, y, x_percent, y_percent, z: 0.0 },
            TransformFn::Rotate(degrees) => TransformFn::Rotate3d { x: 0.0, y: 0.0, z: 1.0, degrees },
            TransformFn::Scale(x, y) => TransformFn::Scale3d(x, y, 1.0),
            TransformFn::Matrix(m) => TransformFn::Matrix3d(m3::from_2d(&m)),
            f => f,
        }
    }

    /// The function between `self` and `to`, when both are of one family.
    /// `Err(())`: the pair cannot be blended by its numbers.
    fn mix(self, to: TransformFn, t: f32) -> Result<TransformFn, ()> {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Ok(match (self, to) {
            (TransformFn::None, TransformFn::None) => TransformFn::None,
            (TransformFn::Translate { x, y, x_percent, y_percent }, TransformFn::Translate { x: x1, y: y1, x_percent: xp1, y_percent: yp1 }) => {
                TransformFn::Translate { x: l(x, x1), y: l(y, y1), x_percent: l(x_percent, xp1), y_percent: l(y_percent, yp1) }
            }
            (TransformFn::Rotate(a), TransformFn::Rotate(b)) => TransformFn::Rotate(l(a, b)),
            (TransformFn::Scale(x, y), TransformFn::Scale(x1, y1)) => TransformFn::Scale(l(x, x1), l(y, y1)),
            (TransformFn::Skew(x, y), TransformFn::Skew(x1, y1)) => TransformFn::Skew(l(x, x1), l(y, y1)),
            (TransformFn::Translate3d { x, y, x_percent, y_percent, z }, TransformFn::Translate3d { x: x1, y: y1, x_percent: xp1, y_percent: yp1, z: z1 }) => {
                TransformFn::Translate3d { x: l(x, x1), y: l(y, y1), x_percent: l(x_percent, xp1), y_percent: l(y_percent, yp1), z: l(z, z1) }
            }
            (TransformFn::Scale3d(x, y, z), TransformFn::Scale3d(x1, y1, z1)) => TransformFn::Scale3d(l(x, x1), l(y, y1), l(z, z1)),
            // by 1 / d, so `none` (the eye infinitely far) blends too
            (TransformFn::Perspective(a), TransformFn::Perspective(b)) => {
                let inverse = |d: f32| if d > 0.0 { 1.0 / d } else { 0.0 };
                let k = l(inverse(a), inverse(b));
                TransformFn::Perspective(if k > 0.0 { 1.0 / k } else { 0.0 })
            }
            (TransformFn::Rotate3d { x, y, z, degrees }, TransformFn::Rotate3d { x: x1, y: y1, z: z1, degrees: d1 }) => {
                let unit = |x: f32, y: f32, z: f32| {
                    let len = (x * x + y * y + z * z).sqrt();
                    (len > 1e-6).then(|| [x / len, y / len, z / len])
                };
                match (unit(x, y, z), unit(x1, y1, z1)) {
                    // the same axis: the angle blends
                    (Some(a), Some(b)) if a.iter().zip(&b).all(|(p, q)| (p - q).abs() < 1e-4) => TransformFn::Rotate3d { x, y, z, degrees: l(degrees, d1) },
                    // no turn on one side: the axis of the other
                    (Some(_), _) if d1 == 0.0 => TransformFn::Rotate3d { x, y, z, degrees: l(degrees, 0.0) },
                    (_, Some(_)) if degrees == 0.0 => TransformFn::Rotate3d { x: x1, y: y1, z: z1, degrees: l(0.0, d1) },
                    (None, None) => self,
                    _ => return Err(()),
                }
            }
            (TransformFn::Matrix(a), TransformFn::Matrix(b)) => match m3::interpolate(&m3::from_2d(&a), &m3::from_2d(&b), t) {
                Some(m) => TransformFn::Matrix(m3::affine_part(&m)),
                None if t < 0.5 => self,
                None => to,
            },
            (TransformFn::Matrix3d(a), TransformFn::Matrix3d(b)) => match m3::interpolate(&a, &b, t) {
                Some(m) => TransformFn::Matrix3d(m),
                None if t < 0.5 => self,
                None => to,
            },
            (a, b) => {
                // `translate` with `translate3d`, `rotate` with `rotateX`, ...
                let (wa, wb) = (a.widened(), b.widened());
                if std::mem::discriminant(&wa) != std::mem::discriminant(&wb) || (wa == a && wb == b) {
                    return Err(());
                }
                return wa.mix(wb, t);
            }
        })
    }
}

/// A CSS `transform` value: a short list of functions. As in CSS the list
/// reads like nested boxes: `translate(10px, 0) rotate(45deg)` turns the node
/// and then moves it. Empty = no transform.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TransformList(pub [TransformFn; TransformList::MAX]);

impl TransformList {
    /// The most functions one list can hold.
    pub const MAX: usize = 6;

    pub fn is_none(&self) -> bool {
        self.0[0] == TransformFn::None
    }

    /// True when a function of the list can move things out of the plane:
    /// the node is drawn through a 4x4 matrix.
    pub fn is_3d(&self) -> bool {
        self.0.iter().any(TransformFn::is_3d)
    }

    /// `none`, or functions separated by spaces.
    /// - 2D: `translate(x[, y])`, `translateX(x)`, `translateY(y)` (px or
    ///   %), `rotate(angle)`, `rotateZ(angle)` (deg, rad, turn, grad),
    ///   `scale(s[, sy])`, `scaleX(s)`, `scaleY(s)`, `skew(ax[, ay])`,
    ///   `skewX(a)`, `skewY(a)`, `matrix(a, b, c, d, e, f)`.
    /// - 3D: `translateZ(z)`, `translate3d(x, y, z)`, `rotateX(angle)`,
    ///   `rotateY(angle)`, `rotate3d(x, y, z, angle)`, `scaleZ(s)`,
    ///   `scale3d(x, y, z)`, `perspective(d | none)`, `matrix3d(16 numbers)`.
    ///
    /// The error says what is wrong, for a warning.
    pub fn parse(s: &str) -> Result<TransformList, String> {
        let s = s.trim();
        let mut list = TransformList::default();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(list);
        }
        let functions = split_functions(s);
        if functions.len() > Self::MAX {
            return Err(format!("transform: '{s}' has more than {} functions", Self::MAX));
        }
        for (slot, text) in list.0.iter_mut().zip(functions) {
            let (name, args) = text.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(|| format!("transform: '{text}' is not a function"))?;
            let name = name.trim();
            let args: Vec<&str> = split_commas(args);
            let bad = || format!("transform: wrong arguments in '{text}'");
            let length = |i: usize| args.get(i).map_or(Some((0.0, 0.0)), |a| px_percent(a)).ok_or_else(bad);
            // a z distance: px only
            let depth = |i: usize| px_percent(args[i]).filter(|(_, percent)| *percent == 0.0).map(|(px, _)| px).ok_or_else(bad);
            let number = |i: usize| parse_number(args[i]).ok_or_else(bad);
            let angle = |i: usize| parse_angle(args[i]).ok_or_else(bad);
            let count = |range: std::ops::RangeInclusive<usize>| if range.contains(&args.len()) { Ok(()) } else { Err(bad()) };
            *slot = match name {
                "translate" | "translateX" | "translateY" => {
                    count(1..=if name == "translate" { 2 } else { 1 })?;
                    let (first, second) = (length(0)?, length(1)?);
                    let (x, y) = if name == "translateY" { (second, first) } else { (first, second) };
                    TransformFn::Translate { x: x.0, y: y.0, x_percent: x.1, y_percent: y.1 }
                }
                "translateZ" => {
                    count(1..=1)?;
                    TransformFn::Translate3d { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0, z: depth(0)? }
                }
                "translate3d" => {
                    count(3..=3)?;
                    let (x, y) = (length(0)?, length(1)?);
                    TransformFn::Translate3d { x: x.0, y: y.0, x_percent: x.1, y_percent: y.1, z: depth(2)? }
                }
                "rotate" | "rotateZ" => {
                    count(1..=1)?;
                    TransformFn::Rotate(angle(0)?)
                }
                "rotateX" => {
                    count(1..=1)?;
                    TransformFn::Rotate3d { x: 1.0, y: 0.0, z: 0.0, degrees: angle(0)? }
                }
                "rotateY" => {
                    count(1..=1)?;
                    TransformFn::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: angle(0)? }
                }
                "rotate3d" => {
                    count(4..=4)?;
                    TransformFn::Rotate3d { x: number(0)?, y: number(1)?, z: number(2)?, degrees: angle(3)? }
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
                "scaleZ" => {
                    count(1..=1)?;
                    TransformFn::Scale3d(1.0, 1.0, number(0)?)
                }
                "scale3d" => {
                    count(3..=3)?;
                    TransformFn::Scale3d(number(0)?, number(1)?, number(2)?)
                }
                "skew" => {
                    count(1..=2)?;
                    TransformFn::Skew(angle(0)?, if args.len() == 2 { angle(1)? } else { 0.0 })
                }
                "skewX" => {
                    count(1..=1)?;
                    TransformFn::Skew(angle(0)?, 0.0)
                }
                "skewY" => {
                    count(1..=1)?;
                    TransformFn::Skew(0.0, angle(0)?)
                }
                "perspective" => {
                    count(1..=1)?;
                    if args[0].eq_ignore_ascii_case("none") { TransformFn::Perspective(0.0) } else { TransformFn::Perspective(depth(0).ok().filter(|d| *d >= 0.0).ok_or_else(bad)?) }
                }
                "matrix" => {
                    count(6..=6)?;
                    let mut m = [0.0; 6];
                    for (i, v) in m.iter_mut().enumerate() {
                        *v = number(i)?;
                    }
                    TransformFn::Matrix(m)
                }
                "matrix3d" => {
                    count(16..=16)?;
                    let mut m = [0.0; 16];
                    for (i, v) in m.iter_mut().enumerate() {
                        *v = number(i)?;
                    }
                    // one that stays in the plane is a plain 2D matrix
                    if m3::is_2d(&m) { TransformFn::Matrix(m3::affine_part(&m)) } else { TransformFn::Matrix3d(m) }
                }
                _ => {
                    return Err(format!(
                        "transform: '{name}' is not one of translate, translateX, translateY, translateZ, translate3d, rotate, rotateX, rotateY, rotateZ, rotate3d, scale, scaleX, scaleY, scaleZ, scale3d, skew, skewX, skewY, perspective, matrix, matrix3d"
                    ));
                }
            };
        }
        Ok(list)
    }

    /// True when a function moves by a percentage of the node's box.
    fn has_percent(&self) -> bool {
        self.0.iter().any(|f| matches!(f, TransformFn::Translate { x_percent, y_percent, .. } | TransformFn::Translate3d { x_percent, y_percent, .. } if *x_percent != 0.0 || *y_percent != 0.0))
    }

    /// The list between `self` (at `t` = 0) and `to` (at 1), as CSS blends
    /// transforms.
    /// - Function by function while each pair is of one kind (`translate`
    ///   with `translate3d` counts, and so on). A missing function counts
    ///   as one that does nothing, so `none` animates to any list.
    /// - From the first pair that does not match on, the rest of both
    ///   lists becomes one matrix each, and the two matrices are blended
    ///   by their parts (`transform3d::interpolate`). So
    ///   `translate(10px) rotate(20deg)` to `translate(50px) scale(2)`
    ///   moves in a straight line, and only the turn and the scale go
    ///   through matrices. A matrix that squashes everything flat has no
    ///   parts: the rest switches half way.
    /// - `None` when the rest that does not match moves by a percentage:
    ///   its matrix is not known without the node's size. Callers switch
    ///   at the end.
    pub fn mix(&self, to: &TransformList, t: f32) -> Option<TransformList> {
        let mut out = TransformList::default();
        // how many pairs from the start match
        let mut same = TransformList::MAX;
        for (i, (slot, pair)) in out.0.iter_mut().zip(self.0.iter().zip(&to.0)).enumerate() {
            match pair.0.or_still_like(pair.1).mix(pair.1.or_still_like(pair.0), t) {
                Ok(f) => *slot = f,
                Err(()) => {
                    same = i;
                    break;
                }
            }
        }
        if same == TransformList::MAX {
            return Some(out);
        }
        let (from_rest, to_rest) = (self.from(same), to.from(same));
        if from_rest.has_percent() || to_rest.has_percent() {
            return None;
        }
        match m3::interpolate(&from_rest.local3d(0.0, 0.0), &to_rest.local3d(0.0, 0.0), t) {
            Some(m) => {
                out.0[same] = if m3::is_2d(&m) { TransformFn::Matrix(m3::affine_part(&m)) } else { TransformFn::Matrix3d(m) };
                out.0[same + 1..].fill(TransformFn::None);
            }
            None => out.0[same..].copy_from_slice(&if t < 0.5 { *self } else { *to }.0[same..]),
        }
        Some(out)
    }

    /// The functions from index `start` on, as a list of their own.
    fn from(&self, start: usize) -> TransformList {
        let mut rest = TransformList::default();
        rest.0[..TransformList::MAX - start].copy_from_slice(&self.0[start..]);
        rest
    }

    /// The functions multiplied, without the origin, for a border box
    /// `width x height`.
    pub fn local3d(&self, width: f32, height: f32) -> m3::Mat4 {
        let mut m = m3::IDENTITY;
        for f in &self.0 {
            if *f == TransformFn::None {
                break;
            }
            m = m3::mul(&m, &f.matrix3d(width, height));
        }
        m
    }

    /// The functions that are used (up to the first empty slot).
    fn used(&self) -> impl Iterator<Item = &TransformFn> + Clone {
        self.0.iter().take_while(|f| **f != TransformFn::None)
    }

    /// The 4x4 matrix for a node with the border box `x, y, width, height`
    /// (column by column, as CSS `matrix3d()`), around `origin`.
    pub fn matrix3d(&self, origin: &TransformOrigin, rect: [f32; 4]) -> m3::Mat4 {
        matrix3d_of(self.used(), origin, rect)
    }

    /// The matrix `a b c d e f` (x' = a x + c y + e, y' = b x + d y + f) for a
    /// node with the border box `x, y, width, height`. For a list with 3D
    /// functions this is only the 2D part of [`TransformList::matrix3d`].
    pub fn matrix(&self, origin: &TransformOrigin, rect: [f32; 4]) -> [f32; 6] {
        matrix_of(self.used(), origin, rect)
    }
}

/// The 4x4 matrix of the functions `fns` (the first is the outermost) for
/// a node with the border box `x, y, width, height`, around `origin`.
fn matrix3d_of<'f>(fns: impl Iterator<Item = &'f TransformFn>, origin: &TransformOrigin, rect: [f32; 4]) -> m3::Mat4 {
    let [x, y, width, height] = rect;
    let (ox, oy) = (x + origin.x + origin.x_percent * width / 100.0, y + origin.y + origin.y_percent * height / 100.0);
    let local = fns.fold(m3::IDENTITY, |m, f| m3::mul(&m, &f.matrix3d(width, height)));
    m3::mul(&m3::translate(ox, oy, origin.z), &m3::mul(&local, &m3::translate(-ox, -oy, -origin.z)))
}

/// [`matrix3d_of`] as a 2D matrix `a b c d e f`: only its 2D part when a
/// function is 3D.
fn matrix_of<'f>(fns: impl Iterator<Item = &'f TransformFn> + Clone, origin: &TransformOrigin, rect: [f32; 4]) -> [f32; 6] {
    let [x, y, width, height] = rect;
    let (ox, oy) = (x + origin.x + origin.x_percent * width / 100.0, y + origin.y + origin.y_percent * height / 100.0);
    // move the origin to its place, apply the functions, move the origin to (0, 0) first
    let mut m = [1.0, 0.0, 0.0, 1.0, ox, oy];
    let translate = |m: &mut [f32; 6], tx: f32, ty: f32| {
        m[4] += m[0] * tx + m[2] * ty;
        m[5] += m[1] * tx + m[3] * ty;
    };
    // `n` is applied first
    let then = |m: &[f32; 6], n: &[f32; 6]| [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]];
    for f in fns.clone() {
        match *f {
            TransformFn::None => break,
            TransformFn::Translate { x, y, x_percent, y_percent } => translate(&mut m, x + x_percent * width / 100.0, y + y_percent * height / 100.0),
            TransformFn::Rotate(degrees) => {
                let (sin, cos) = degrees.to_radians().sin_cos();
                m = [m[0] * cos + m[2] * sin, m[1] * cos + m[3] * sin, m[2] * cos - m[0] * sin, m[3] * cos - m[1] * sin, m[4], m[5]];
            }
            TransformFn::Scale(sx, sy) => m = [m[0] * sx, m[1] * sx, m[2] * sy, m[3] * sy, m[4], m[5]],
            TransformFn::Skew(ax, ay) => m = then(&m, &[1.0, ay.to_radians().tan(), ax.to_radians().tan(), 1.0, 0.0, 0.0]),
            TransformFn::Matrix(n) => m = then(&m, &n),
            // a 3D function: the whole list through 4x4 matrices
            _ => return m3::affine_part(&matrix3d_of(fns, origin, rect)),
        }
    }
    translate(&mut m, -ox, -oy);
    m
}

/// Which of the single transform properties: `translate`, `rotate` or
/// `scale`. They are applied in this order, before `transform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Single {
    Translate = 0,
    Rotate = 1,
    Scale = 2,
}

impl Single {
    pub const ALL: [Single; 3] = [Single::Translate, Single::Rotate, Single::Scale];

    /// The property's name.
    pub fn name(self) -> &'static str {
        match self {
            Single::Translate => "translate",
            Single::Rotate => "rotate",
            Single::Scale => "scale",
        }
    }

    /// Read a value of the property as one transform function.
    /// `none` (and an empty value) is `TransformFn::None`.
    /// - `translate`: one to three lengths, x and y in px or % of the box,
    ///   z in px.
    /// - `rotate`: an angle; an axis (`x`, `y`, `z` or three numbers) and
    ///   an angle, in either order.
    /// - `scale`: one to three numbers or percentages; one is for x and y.
    ///
    /// The error says what is wrong, for a warning.
    pub fn parse(self, s: &str) -> Result<TransformFn, String> {
        let s = s.trim();
        let words = split_spaces(s);
        let bad = || match self {
            Single::Translate => format!("translate: '{s}' is not none or one to three lengths"),
            Single::Rotate => format!("rotate: '{s}' is not none, an angle, or an axis (x, y, z or three numbers) and an angle"),
            Single::Scale => format!("scale: '{s}' is not none or one to three numbers or percentages"),
        };
        if words.is_empty() || (words.len() == 1 && words[0].eq_ignore_ascii_case("none")) {
            return Ok(TransformFn::None);
        }
        match self {
            Single::Translate => {
                // (the HTML attribute `translate="no"` is about the language, not this)
                if matches!(s, "yes" | "no") {
                    return Ok(TransformFn::None);
                }
                if words.len() > 3 {
                    return Err(bad());
                }
                let length = |i: usize| words.get(i).map_or(Some((0.0, 0.0)), |w| px_percent(w)).ok_or_else(bad);
                let ((x, x_percent), (y, y_percent)) = (length(0)?, length(1)?);
                match words.get(2) {
                    None => Ok(TransformFn::Translate { x, y, x_percent, y_percent }),
                    Some(w) => {
                        let z = px_percent(w).filter(|(_, percent)| *percent == 0.0).ok_or_else(bad)?.0;
                        Ok(TransformFn::Translate3d { x, y, x_percent, y_percent, z })
                    }
                }
            }
            Single::Rotate => {
                // the angle is the first or the last word
                let (angle, axis) = match parse_angle_unit(words[0]) {
                    Some(a) if words.len() > 1 => (a, &words[1..]),
                    _ => (parse_angle_unit(words[words.len() - 1]).or_else(|| (words.len() == 1).then(|| parse_angle(words[0])).flatten()).ok_or_else(bad)?, &words[..words.len() - 1]),
                };
                let [x, y, z] = match axis {
                    [] => [0.0, 0.0, 1.0],
                    [w] => match w.to_ascii_lowercase().as_str() {
                        "x" => [1.0, 0.0, 0.0],
                        "y" => [0.0, 1.0, 0.0],
                        "z" => [0.0, 0.0, 1.0],
                        _ => return Err(bad()),
                    },
                    [a, b, c] => {
                        let n = |w: &str| parse_number(w).ok_or_else(bad);
                        [n(a)?, n(b)?, n(c)?]
                    }
                    _ => return Err(bad()),
                };
                // a turn around z stays in the plane
                if x == 0.0 && y == 0.0 && z > 0.0 { Ok(TransformFn::Rotate(angle)) } else { Ok(TransformFn::Rotate3d { x, y, z, degrees: angle }) }
            }
            Single::Scale => {
                if words.len() > 3 {
                    return Err(bad());
                }
                let number = |w: &str| match w.strip_suffix('%') {
                    Some(p) if !w.contains('(') => p.trim().parse::<f32>().ok().map(|v| v / 100.0),
                    _ => parse_number(w),
                }
                .filter(|v| v.is_finite())
                .ok_or_else(bad);
                let x = number(words[0])?;
                let y = words.get(1).map_or(Ok(x), |w| number(w))?;
                match words.get(2) {
                    Some(w) if number(w)? != 1.0 => Ok(TransformFn::Scale3d(x, y, number(w)?)),
                    _ => Ok(TransformFn::Scale(x, y)),
                }
            }
        }
    }
}

/// Split a `transform` value into its functions: each ends at the `)` that
/// closes it, so a space before `(` or after a comma does no harm.
fn split_functions(s: &str) -> Vec<&str> {
    let (mut depth, mut start) = (0, 0);
    let mut out = Vec::new();
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    out.push(s[start..=i].trim());
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    if !s[start..].trim().is_empty() {
        out.push(s[start..].trim());
    }
    out
}

/// [`parse_angle`] for a value with a unit only (`45deg`, not `45`), or
/// math that gives an angle (`calc(45deg * 2)`, `atan2(1, 1)`).
fn parse_angle_unit(s: &str) -> Option<f32> {
    let lower = s.to_ascii_lowercase();
    if lower.contains('(') {
        return crate::math::parse_angle(&lower);
    }
    ["deg", "grad", "rad", "turn"].iter().any(|u| lower.ends_with(u)).then(|| parse_angle(&lower)).flatten()
}

/// Split the arguments of a function at the commas that are not inside
/// brackets (`atan2(1, 2), 3` is two).
pub(crate) fn split_commas(s: &str) -> Vec<&str> {
    let (mut depth, mut start) = (0, 0);
    let mut out = Vec::new();
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

/// A number, or math that gives one (`calc(1 / 3)`, `sin(30deg)`).
pub(crate) fn parse_number(s: &str) -> Option<f32> {
    match s.parse::<f32>() {
        Ok(v) => v.is_finite().then_some(v),
        Err(_) if s.contains('(') => crate::math::parse_number(s),
        Err(_) => None,
    }
}

/// `45deg`, `0.5turn`, `1.57rad`, `50grad`, a plain number (degrees), or
/// math that gives an angle (`calc(90deg / 2)`). Result in degrees.
pub(crate) fn parse_angle(s: &str) -> Option<f32> {
    if s.contains('(') {
        return crate::math::parse_angle(s).or_else(|| crate::math::parse_number(s).filter(|v| *v == 0.0));
    }
    let (number, to_degrees) = [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / std::f32::consts::PI), ("turn", 360.0)]
        .iter()
        .find_map(|(unit, k)| s.strip_suffix(unit).map(|n| (n, *k)))
        .unwrap_or((s, 1.0));
    number.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v * to_degrees)
}

/// CSS `transform-origin`: the point a transform turns and scales around, as
/// px plus a percentage of the border box, from its top left corner, and a
/// z in px. Also used for `perspective-origin` (z is 0 there).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformOrigin {
    pub x: f32,
    pub y: f32,
    pub x_percent: f32,
    pub y_percent: f32,
    pub z: f32,
}

impl Default for TransformOrigin {
    fn default() -> Self {
        TransformOrigin::CENTER
    }
}

impl TransformOrigin {
    pub const CENTER: TransformOrigin = TransformOrigin { x: 0.0, y: 0.0, x_percent: 50.0, y_percent: 50.0, z: 0.0 };

    /// One or two of: `left`, `center`, `right`, `top`, `bottom`, a length or
    /// a percentage, then an optional z length. A missing value is `center`.
    pub fn parse(s: &str) -> Result<TransformOrigin, String> {
        Self::parse_as("transform-origin", s, true)
    }

    /// `parse` for the property `name`. `with_z`: a third value (px) is allowed.
    pub fn parse_as(name: &str, s: &str, with_z: bool) -> Result<TransformOrigin, String> {
        let bad = || {
            let z = if with_z { ", then an optional z length" } else { "" };
            format!("{name}: '{s}' is not one or two of left, center, right, top, bottom, a length or a percentage{z}")
        };
        let mut tokens = split_spaces(s.trim());
        if tokens.is_empty() {
            return Ok(TransformOrigin::CENTER);
        }
        let mut z = 0.0;
        if tokens.len() == 3 && with_z {
            z = px_percent(tokens[2]).filter(|(_, percent)| *percent == 0.0).ok_or_else(bad)?.0;
            tokens.pop();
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
        Ok(TransformOrigin { x: x.0, y: y.0, x_percent: x.1, y_percent: y.1, z })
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
    /// `border_color` is the text color because no rule set one (the CSS
    /// start value `currentColor`): it follows the text color when that
    /// moves in a transition or an animation.
    pub border_current: bool,
    pub border_radius: f32,
    pub opacity: f32,
    pub clip: bool,
    /// CSS `window-material`: what the OS draws behind the window. Read
    /// on the root only.
    pub window_material: rf_util::Material,
    /// Background images, box shadows, a radius per corner, a border per
    /// side and the outline (`deco.rs`). `None` for nearly every node.
    pub deco: Option<Box<BoxDeco>>,
    /// CSS `transform`: changes painting and hit testing, never layout.
    /// `None` for nearly every node, and boxed so that their styles stay small.
    pub transform: Option<Box<NodeTransform>>,
    /// `filter`, `backdrop-filter`, `mix-blend-mode`, `mask-image`,
    /// `clip-path`, `will-change` and `isolation`. `None` for nearly every node.
    pub effects: Option<Box<NodeEffects>>,
    /// `object-fit` and `object-position`: how an image's picture fills
    /// its box. `None` when neither is set.
    pub object: Option<Box<ObjectPlace>>,
}

/// CSS `object-fit`: how a picture fills its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectFit {
    /// Stretched to the box.
    Fill,
    /// As large as fits, aspect kept.
    Contain,
    /// Covers the box, aspect kept; what is outside is cut.
    Cover,
    /// The natural size.
    None,
    /// `None` or `Contain`, the smaller.
    ScaleDown,
}

impl ObjectFit {
    /// From its name; `None` for a name that is not a fit.
    pub fn parse(s: &str) -> Option<ObjectFit> {
        Some(match s {
            "fill" => ObjectFit::Fill,
            "contain" => ObjectFit::Contain,
            "cover" => ObjectFit::Cover,
            "none" => ObjectFit::None,
            "scale-down" => ObjectFit::ScaleDown,
            _ => return None,
        })
    }

    /// The size of a picture of the natural size `natural` (width, height)
    /// in a box of the size `room`.
    pub fn size(self, natural: (f32, f32), room: (f32, f32)) -> (f32, f32) {
        let (nw, nh) = natural;
        if nw <= 0.0 || nh <= 0.0 {
            return room;
        }
        let (sx, sy) = (room.0 / nw, room.1 / nh);
        match self {
            ObjectFit::Fill => room,
            ObjectFit::Contain => (nw * sx.min(sy), nh * sx.min(sy)),
            ObjectFit::Cover => (nw * sx.max(sy), nh * sx.max(sy)),
            ObjectFit::None => natural,
            ObjectFit::ScaleDown => {
                let k = sx.min(sy).min(1.0);
                (nw * k, nh * k)
            }
        }
    }
}

/// `object-fit` and `object-position` of a node that sets one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectPlace {
    /// `None`: not set (an image uses its `fit` attribute).
    pub fit: Option<ObjectFit>,
    /// `object-position`: x and y. A percentage lines up that point of the
    /// picture with that point of the box, as in `background-position`.
    pub position: [crate::effects::Len; 2],
}

impl ObjectPlace {
    pub const DEFAULT: ObjectPlace = ObjectPlace { fit: None, position: [crate::effects::Len::HALF, crate::effects::Len::HALF] };

    /// Where a picture of the size `size` goes in the box `room` (x, y,
    /// width, height): its top left corner.
    pub fn place(&self, size: (f32, f32), room: [f32; 4]) -> (f32, f32) {
        let [x, y, w, h] = room;
        let at = |l: crate::effects::Len, free: f32| l.px + l.percent * free / 100.0;
        (x + at(self.position[0], w - size.0), y + at(self.position[1], h - size.1))
    }
}

/// The transform of one node: the function list and the point it turns and
/// scales around, and the 3D properties of the node. A node has one when
/// its list is not empty or one of the 3D properties is set.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeTransform {
    pub list: TransformList,
    /// CSS `translate`, `rotate` and `scale` (see [`Single`]), applied in
    /// this order before `list`. `TransformFn::None`: not set.
    pub single: [TransformFn; 3],
    pub origin: TransformOrigin,
    /// CSS `perspective`: the distance of the eye for the node's children.
    /// 0 = none.
    pub perspective: f32,
    /// CSS `perspective-origin`: where the eye looks at, in the border box.
    pub perspective_origin: TransformOrigin,
    /// CSS `transform-style: preserve-3d`: the children stay in the node's
    /// 3D space and are not flattened into its plane.
    pub preserve_3d: bool,
    /// CSS `backface-visibility: hidden`: nothing is drawn while the node
    /// shows its back.
    pub backface_hidden: bool,
    /// The motion path (`offset-path` and the other `offset-*`
    /// properties): nearly no node has one.
    pub offset: Option<Box<crate::offset::Offset>>,
    /// CSS `transform-box: content-box` or `fill-box`: the origin and the
    /// percentages are of the content box, not the border box.
    pub content_box: bool,
}

impl Default for NodeTransform {
    fn default() -> Self {
        NodeTransform { list: TransformList::default(), single: [TransformFn::None; 3], origin: TransformOrigin::CENTER, perspective: 0.0, perspective_origin: TransformOrigin::CENTER, preserve_3d: false, backface_hidden: false, offset: None, content_box: false }
    }
}

impl NodeTransform {
    /// A transform with these functions around the center, and nothing else.
    pub fn of(list: TransformList) -> NodeTransform {
        NodeTransform { list, ..NodeTransform::default() }
    }

    /// Nothing is set: the node needs no `NodeTransform`.
    pub fn is_none(&self) -> bool {
        !self.moves() && self.perspective <= 0.0 && !self.preserve_3d && !self.backface_hidden
    }

    /// A function is set: `transform`, `translate`, `rotate`, `scale`
    /// or `offset-path`.
    pub fn moves(&self) -> bool {
        !self.list.is_none() || self.single != [TransformFn::None; 3] || self.offset.as_ref().is_some_and(|o| o.moves())
    }

    /// The motion path, when the node moves on one.
    pub fn path(&self) -> Option<&crate::offset::Offset> {
        self.offset.as_deref().filter(|o| o.moves())
    }

    /// True when a function can move things out of the plane: the node is
    /// drawn through a 4x4 matrix.
    pub fn is_3d(&self) -> bool {
        self.list.is_3d() || self.single.iter().any(TransformFn::is_3d)
    }

    /// All functions in the order they apply: `translate`, `rotate`,
    /// `scale`, the motion path (as the last layout placed the node), then
    /// the `transform` list (the first is the outermost).
    pub fn functions(&self) -> impl Iterator<Item = &TransformFn> + Clone {
        let path = self.path().map(|o| &o.resolved).filter(|f| **f != TransformFn::None);
        self.single.iter().filter(|f| **f != TransformFn::None).chain(path).chain(self.list.used())
    }

    /// The matrix for a node with the border box `x, y, width, height` (see [`TransformList::matrix`]).
    pub fn matrix(&self, rect: [f32; 4]) -> [f32; 6] {
        matrix_of(self.functions(), &self.origin, rect)
    }

    /// The 4x4 matrix for a node with the border box `x, y, width, height`
    /// (see [`TransformList::matrix3d`]).
    pub fn matrix3d(&self, rect: [f32; 4]) -> m3::Mat4 {
        matrix3d_of(self.functions(), &self.origin, rect)
    }

    /// The matrix of the node's `perspective` for its children: the eye is
    /// in front of `perspective-origin`. `rect` is the node's border box in
    /// the children's coordinates. `None` without a perspective.
    pub fn perspective_matrix(&self, rect: [f32; 4]) -> Option<m3::Mat4> {
        if self.perspective <= 0.0 {
            return None;
        }
        let [x, y, width, height] = rect;
        let o = &self.perspective_origin;
        let (ox, oy) = (x + o.x + o.x_percent * width / 100.0, y + o.y + o.y_percent * height / 100.0);
        Some(m3::mul(&m3::translate(ox, oy, 0.0), &m3::mul(&m3::perspective(self.perspective), &m3::translate(-ox, -oy, 0.0))))
    }
}

impl PaintStyle {
    /// True when `other` draws the same picture inside the node's own
    /// layer: all but the values that only change how a finished picture
    /// is put on screen (`opacity`, `transform`, `filter`,
    /// `backdrop-filter`, `mix-blend-mode`, `will-change`).
    pub fn same_content(&self, other: &PaintStyle) -> bool {
        fn shape(p: &PaintStyle) -> (&[crate::effects::MaskLayer], Option<&ClipPath>) {
            p.effects.as_ref().map_or((&[], None), |e| (&e.masks[..], e.clip_path.as_ref()))
        }
        self.background == other.background
            && self.gradient_to == other.gradient_to
            && self.border_width == other.border_width
            && self.border_color == other.border_color
            && self.border_radius == other.border_radius
            && self.clip == other.clip
            && self.deco == other.deco
            && shape(self) == shape(other)
            && self.object == other.object
    }

    /// The effects, made empty when the node has none (for an animation
    /// that brings one). Call [`PaintStyle::trim_effects`] after a change.
    pub fn effects_mut(&mut self) -> &mut NodeEffects {
        self.effects.get_or_insert_default()
    }

    /// Drop the effects box when nothing is in it.
    pub fn trim_effects(&mut self) {
        if self.effects.as_ref().is_some_and(|e| e.is_none()) {
            self.effects = None;
        }
    }

    /// The decorations, made empty when the node has none (for an
    /// animation that brings one). Call [`PaintStyle::trim_deco`] after a change.
    pub fn deco_mut(&mut self) -> &mut BoxDeco {
        self.deco.get_or_insert_default()
    }

    /// Drop the decorations box when nothing is in it.
    pub fn trim_deco(&mut self) {
        if self.deco.as_ref().is_some_and(|d| d.is_none()) {
            self.deco = None;
        }
    }

    /// The corner radii in px: top left, top right, bottom right, bottom
    /// left, each (across, down). A corner without a radius of its own has
    /// `border-radius`.
    pub fn radii(&self) -> [[f32; 2]; 4] {
        self.radii_in(0.0, 0.0)
    }

    /// The radius of corner `i` (0: top left, then clockwise), across and
    /// down, with its percentages. A corner without a radius of its own
    /// has `border-radius`.
    pub fn corner(&self, i: usize) -> [crate::effects::Len; 2] {
        let all = [crate::effects::Len::px(self.border_radius); 2];
        self.deco.as_ref().and_then(|d| d.corners[i]).unwrap_or(all)
    }

    /// [`PaintStyle::radii`] of a border box of `width` and `height`:
    /// a percentage is of the width across and of the height down.
    pub fn radii_in(&self, width: f32, height: f32) -> [[f32; 2]; 4] {
        let all = [self.border_radius; 2];
        self.deco.as_ref().map_or([all; 4], |d| d.corners.map(|c| c.map_or(all, |[a, b]| [a.resolve(width), b.resolve(height)])))
    }

    /// The sides of the border as they are drawn: top, right, bottom,
    /// left, each (width, color, line). A side that is not drawn has the
    /// width 0.
    pub fn border_sides(&self) -> [(f32, u32, Line); 4] {
        let all = Side { width: Some(self.border_width), color: Some(self.border_color), line: Some(self.deco.as_ref().map_or(Line::Solid, |d| d.line)) };
        let sides = self.deco.as_ref().map_or([Side::default(); 4], |d| d.sides);
        sides.map(|s| {
            let line = s.line.or(all.line).unwrap_or_default();
            let width = if line == Line::None { 0.0 } else { s.width.or(all.width).unwrap_or(0.0).max(0.0) };
            (width, s.color.or(all.color).unwrap_or(0), line)
        })
    }

    /// The functions of the `transform` (an empty list if there is none).
    pub fn transform_list(&self) -> TransformList {
        self.transform.as_ref().map_or_else(TransformList::default, |t| t.list)
    }

    /// Set the functions of the `transform` and keep its origin. An empty
    /// list removes the transform; a first one starts around the center.
    pub fn set_transform_list(&mut self, list: TransformList) {
        match &mut self.transform {
            Some(t) => {
                t.list = list;
                if t.is_none() {
                    self.transform = None;
                }
            }
            None if list.is_none() => {}
            None => self.transform = Some(Box::new(NodeTransform::of(list))),
        }
    }

    /// The function of `translate`, `rotate` or `scale` (`TransformFn::None`
    /// when it is not set).
    pub fn single_transform(&self, which: Single) -> TransformFn {
        self.transform.as_ref().map_or(TransformFn::None, |t| t.single[which as usize])
    }

    /// Set `translate`, `rotate` or `scale` and keep the rest, as
    /// [`PaintStyle::set_transform_list`] does.
    pub fn set_single_transform(&mut self, which: Single, f: TransformFn) {
        match &mut self.transform {
            Some(t) => {
                t.single[which as usize] = f;
                if t.is_none() {
                    self.transform = None;
                }
            }
            None if f == TransformFn::None => {}
            None => {
                let mut t = NodeTransform::default();
                t.single[which as usize] = f;
                self.transform = Some(Box::new(t));
            }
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
    /// `display: inline` (in `layout` it is a block). A text node inside
    /// a text node with it flows in that text like a span.
    pub inline: bool,
    /// `display: list-item` (in `layout` it is a block): the node shows a
    /// marker and counts in the `list-item` counter.
    pub list_item: bool,
    /// `display: contents-box` (in `layout` it is `Contents`): the node
    /// keeps the box around its children, with its background and hover.
    /// Plain `contents` has no box at all.
    pub contents_box: bool,
    /// `display` is set to `flex`, `inline-flex`, `grid` or `inline-grid`
    /// by a sheet or the node (a type's default does not count). A text
    /// node with it lays its children out as flex or grid items (CSS
    /// blockification), not as pieces of its text. A button with
    /// `display: block` has it too: it is a flex box (see `button_box`).
    pub items: bool,
    /// `display` is `inline-block`, `inline-flex`, `inline-grid` or `inline-table`: a box
    /// that sits in a line (in `layout` a block, a flex or a grid box).
    pub inline_box: bool,
    /// `display` is set to `block`, `flow-root`, `list-item` or `table` by a sheet
    /// or the node (a type's default does not count): a block-level box,
    /// also when its element is inline by default (an `a`, a `span`, an
    /// `svg`). In a text it stands on a line of its own.
    pub block: bool,
    /// `position` is set to `relative`, `absolute`, `fixed` or `sticky` by
    /// a sheet or the node (a type's default does not count): a positioned
    /// box, drawn after the in-flow boxes of its stacking context.
    pub positioned: bool,
    /// The line between the columns of a box with columns (`column-rule`).
    pub column_rule: Option<Box<ColumnRule>>,
    /// `content-visibility`.
    pub content_visibility: ContentVisibility,
    /// The anchor positioning values (`anchor-name`, `position-anchor`,
    /// `anchor()` in an inset ...): `None` for nearly every node.
    pub anchor: Option<Arc<AnchorStyle>>,
}

/// `content-visibility`: whether what is inside the node is laid out and
/// drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ContentVisibility {
    #[default]
    Visible,
    /// Not while the node is out of view.
    Auto,
    /// Never.
    Hidden,
}

/// Bits of `rf_layout::Style::contain` that the layout does not read.
/// The node is a container for `@container` rules (`container-type`).
pub const CONTAIN_QUERY: u8 = 0x08;
/// `contain: paint`: nothing inside is drawn outside the padding box.
pub const CONTAIN_PAINT: u8 = 0x40;
/// `contain-intrinsic-size: auto ...`: the size the content had when it
/// was last laid out is used in place of the set one.
pub const CONTAIN_REMEMBER: u8 = 0x80;

/// The bits of a `contain` value (`size`, `inline-size`, `layout`,
/// `paint`, `style`, `strict`, `content`, `none`). Words that are not
/// known count for nothing.
pub fn contain_bits(value: &str) -> u8 {
    // (the size bits of `contain`: the higher bit of each pair, see
    // `rf_layout::Style::CONTAIN_WIDTH`; `container-type` sets the lower)
    let (width, height) = (0x10, 0x20);
    value.split_ascii_whitespace().fold(0, |bits, word| {
        bits | match word {
            "size" => width | height,
            "inline-size" => width,
            "layout" => L::Style::CONTAIN_LAYOUT,
            "paint" => CONTAIN_PAINT,
            "strict" => width | height | L::Style::CONTAIN_LAYOUT | CONTAIN_PAINT,
            "content" => L::Style::CONTAIN_LAYOUT | CONTAIN_PAINT,
            _ => 0,
        }
    })
}

/// A `contain-intrinsic-size` value: the size, and whether `auto` is in it.
/// `none` and what cannot be read is no size (0). One length is for both
/// directions.
pub fn contain_intrinsic_size(value: &str, env: &LenEnv) -> (L::Size<f32>, bool) {
    let mut auto = false;
    let mut sizes = [None::<f32>; 2];
    for word in value.split_ascii_whitespace() {
        if word == "auto" {
            auto = true;
        } else if let Some(px) = (word != "none").then(|| crate::value::Length::parse(word)).flatten().and_then(|l| l.resolve_px(env))
            && let Some(slot) = sizes.iter_mut().find(|s| s.is_none())
        {
            *slot = Some(px.max(0.0));
        }
    }
    let width = sizes[0].unwrap_or(0.0);
    (L::Size { width, height: sizes[1].unwrap_or(width) }, auto)
}

/// `column-rule`: the line drawn in the middle of the gap between two columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnRule {
    pub width: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
    /// `column-rule-style`: solid, dashed, dotted and double are drawn as
    /// such; groove, ridge, inset and outset as solid lines.
    pub line: Line,
}

/// The width of a line (a border, an outline, a column rule) as browsers
/// use it: whole device pixels, rounded down, and one device pixel for a
/// width between 0 and one device pixel. `scale` is device pixels per px.
/// At scale 1, 0.5px and 1.5px are 1px; at scale 2 they stay.
pub fn snap_line_width(width: f32, scale: f32) -> f32 {
    let snaps = width > 0.0 && scale > 0.0 && width.is_finite();
    if !snaps {
        return width.max(0.0);
    }
    let device = width * scale;
    // (a little room: a width snapped before stays what it is)
    let whole = if device < 1.0 { 1.0 } else { (device + 1e-3).floor() };
    whole / scale
}

impl ComputedStyle {
    /// Snap the widths of the border, the outline and the column rule to
    /// device pixels ([`snap_line_width`]) and give the layout the new
    /// border. True when one of them has a width (it depends on `scale`).
    pub fn snap_line_widths(&mut self, scale: f32) -> bool {
        let mut any = false;
        let mut moved = false;
        let mut snap = |w: &mut f32| {
            if *w > 0.0 {
                any = true;
                let s = snap_line_width(*w, scale);
                moved |= s != *w;
                *w = s;
            }
        };
        snap(&mut self.paint.border_width);
        if let Some(d) = &mut self.paint.deco {
            for side in &mut d.sides {
                if let Some(w) = &mut side.width {
                    snap(w);
                }
            }
            snap(&mut d.outline.width);
        }
        if let Some(rule) = &mut self.column_rule {
            snap(&mut rule.width);
        }
        if moved {
            self.sync_border();
        }
        any
    }

    /// Give the layout the border widths of the paint style. Call it after
    /// a change of a border width or style.
    pub fn sync_border(&mut self) {
        let w = match &self.paint.deco {
            None => [self.paint.border_width; 4],
            Some(_) => self.paint.border_sides().map(|s| s.0),
        };
        self.layout.border = L::Edges { top: w[0], right: w[1], bottom: w[2], left: w[3] };
        self.layout.reorient();
    }

    /// The `overflow` of this box when it is not `visible` on both axes:
    /// the one mode of the layout and the bits of the axes
    /// ([`ScrollStyle::axes`]).
    pub fn own_overflow(&self) -> Option<(L::Overflow, u8)> {
        let axes = self.scroll.axes;
        (self.layout.overflow != L::Overflow::Visible || axes & (ScrollStyle::CLIP_X | ScrollStyle::CLIP_Y) != 0).then_some((self.layout.overflow, axes))
    }

    /// Make the overflow of this box `visible`: it went to the viewport
    /// (the `overflow` of `body` in a page, see [`ComputedStyle::viewport_overflow`]).
    pub fn drop_overflow(&mut self) {
        self.layout.overflow = L::Overflow::Visible;
        self.scroll.axes = 0;
        self.scroll.clip_margin = 0.0;
        self.paint.clip = self.layout.contain & CONTAIN_PAINT != 0 || self.content_visibility != ContentVisibility::Visible;
    }

    /// This box is the viewport (the root): CSS gives the viewport's
    /// `visible` as `auto` and its `clip` as `hidden`, so the root scrolls
    /// what does not fit in it, unless `overflow` says `hidden` or `clip`.
    /// `with`: the overflow of `body` ([`ComputedStyle::own_overflow`]),
    /// which is used when this box has none of its own.
    pub fn viewport_overflow(&mut self, with: Option<(L::Overflow, u8)>) {
        let (mode, axes) = self.own_overflow().or(with).unwrap_or((L::Overflow::Visible, 0));
        let hidden_x = match mode {
            L::Overflow::Visible => axes & ScrollStyle::CLIP_X != 0,
            L::Overflow::Hidden => true,
            L::Overflow::Scroll => axes & ScrollStyle::FIXED_X != 0,
        };
        let hidden_y = match mode {
            L::Overflow::Visible => axes & ScrollStyle::CLIP_Y != 0,
            L::Overflow::Hidden => true,
            L::Overflow::Scroll => axes & ScrollStyle::FIXED_Y != 0,
        };
        if hidden_x && hidden_y {
            self.layout.overflow = L::Overflow::Hidden;
            self.scroll.axes = axes & ScrollStyle::CLIPPED;
        } else {
            self.layout.overflow = L::Overflow::Scroll;
            self.scroll.axes = if hidden_x { ScrollStyle::FIXED_X } else { 0 } | if hidden_y { ScrollStyle::FIXED_Y } else { 0 };
        }
        self.scroll.clip_margin = 0.0;
        self.paint.clip = true;
    }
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
    /// `scroll-margin` of an item: a handle for [`ScrollStyle::margin`]
    /// (0: none, nearly every node).
    pub margin_handle: u32,
    /// `overscroll-behavior-x` and `overscroll-behavior-y`.
    pub overscroll: [Overscroll; 2],
    /// `scroll-snap-stop: always` of an item.
    pub snap_stop: bool,
    /// `scrollbar-width`.
    pub bar_width: BarWidth,
    /// `scroll-behavior: smooth`.
    pub smooth: bool,
    /// `scroll-drag: mouse`: a mouse drag scrolls the container.
    pub mouse_drag: bool,
    /// `touch-action` of a node: the pans that a scroll container around
    /// it may take from a drag that starts on it.
    pub touch: TouchAction,
    /// `scrollbar-gutter`: room kept for the scroll bar.
    pub gutter: Gutter,
    /// The overflow of each axis, as bits ([`ScrollStyle::CLIP_X`] ...):
    /// what the one mode of the layout does not say.
    pub axes: u8,
    /// `overflow-clip-margin` in px, from the padding box.
    pub clip_margin: f32,
}

impl ScrollStyle {
    /// The paint clips the x axis only, the node's own clip (`clip`) is
    /// off: `overflow-x: clip` with `overflow-y: visible`, or a clip with
    /// a margin.
    pub const CLIP_X: u8 = 1;
    /// The same for the y axis.
    pub const CLIP_Y: u8 = 2;
    /// `overflow-x: hidden` (or clip) in a box that scrolls: the user does
    /// not scroll along x.
    pub const FIXED_X: u8 = 4;
    /// The same for the y axis.
    pub const FIXED_Y: u8 = 8;
    /// Both axes are `clip`: the box clips, but scrolls never (no gutter).
    pub const CLIPPED: u8 = 16;
}

/// `scrollbar-width`: the thickness of the built-in scroll bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BarWidth {
    /// The skin's size.
    #[default]
    Auto,
    /// The skin's thin size.
    Thin,
    /// No bar; the container still scrolls.
    None,
}

/// The `scroll-margin` values of the nodes that have one: few nodes do,
/// so a style holds a handle. Values are kept (they come from sheets).
static SCROLL_MARGINS: LazyLock<Table<Margins>> = LazyLock::new(|| Table::keeping("scroll margins", &MARGIN_BYTES));
static MARGIN_BYTES: Counter = Counter::new("styles/scroll margins");

/// Four sides (top, right, bottom, left) in px.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Margins([f32; 4]);

impl Interned for Margins {
    fn hash_key(&self) -> u64 {
        crate::intern::hash_bytes(self.0.map(|v| v.to_bits() as u64))
    }
}

/// `scrollbar-gutter`: does a scroll container keep room for its bar?
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Gutter {
    /// The bar floats over the content.
    #[default]
    Auto,
    /// Room at the end of the lines.
    Stable,
    /// Room at both sides.
    Both,
}

impl Gutter {
    /// `auto`, `stable` or `stable both-edges`. None: it cannot be read.
    pub fn parse(s: &str) -> Option<Gutter> {
        let words: Vec<&str> = s.split_whitespace().collect();
        match words.as_slice() {
            [] | ["auto"] => Some(Gutter::Auto),
            ["stable"] => Some(Gutter::Stable),
            ["stable", "both-edges"] | ["both-edges", "stable"] => Some(Gutter::Both),
            _ => None,
        }
    }
}

/// `touch-action`: which pans a scroll container may take from a drag that
/// starts on the node (a mouse drag with `scroll-drag: mouse`, a finger on
/// a touch screen). The values of the node and of the nodes between it and
/// the container count together: a pan must be allowed by all of them.
/// `auto` and `manipulation`: both pans. `none`: no pan. `pan-x`, `pan-y`:
/// that pan only (`pan-x pan-y`: both). `pan-left`, `pan-right`, `pan-up`
/// and `pan-down` count as the axis they are on. `pinch-zoom` alone allows
/// no pan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchAction {
    pub pan_x: bool,
    pub pan_y: bool,
}

impl Default for TouchAction {
    fn default() -> TouchAction {
        TouchAction::AUTO
    }
}

impl TouchAction {
    pub const AUTO: TouchAction = TouchAction { pan_x: true, pan_y: true };
    pub const NONE: TouchAction = TouchAction { pan_x: false, pan_y: false };

    /// The value of `touch-action`. None: not valid.
    pub fn parse(s: &str) -> Option<TouchAction> {
        let words = split_spaces(s.trim());
        match words[..] {
            [] | ["auto"] | ["manipulation"] => return Some(TouchAction::AUTO),
            ["none"] => return Some(TouchAction::NONE),
            _ => {}
        }
        let mut t = TouchAction::NONE;
        for w in words {
            match w {
                "pan-x" | "pan-left" | "pan-right" => t.pan_x = true,
                "pan-y" | "pan-up" | "pan-down" => t.pan_y = true,
                "pinch-zoom" => {}
                _ => return None,
            }
        }
        Some(t)
    }

    /// Both values must allow a pan.
    pub fn and(self, other: TouchAction) -> TouchAction {
        TouchAction { pan_x: self.pan_x && other.pan_x, pan_y: self.pan_y && other.pan_y }
    }

    /// The pans of either value.
    pub fn or(self, other: TouchAction) -> TouchAction {
        TouchAction { pan_x: self.pan_x || other.pan_x, pan_y: self.pan_y || other.pan_y }
    }

    /// True when the pan along the axis of a move by (dx, dy) is allowed.
    pub fn allows(self, dx: f32, dy: f32) -> bool {
        if dy.abs() > dx.abs() { self.pan_y } else { self.pan_x }
    }
}

impl ScrollStyle {
    /// `scroll-margin`: top, right, bottom, left (px).
    pub fn margin(&self) -> [f32; 4] {
        if self.margin_handle == 0 { [0.0; 4] } else { SCROLL_MARGINS.get(self.margin_handle).map_or([0.0; 4], |m| m.0) }
    }

    /// Set `scroll-margin`.
    pub fn set_margin(&mut self, m: [f32; 4]) {
        self.margin_handle = if m == [0.0; 4] { 0 } else { SCROLL_MARGINS.intern(Margins(m)) };
    }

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

/// A track size that is math or has a unit (`calc(var(--w) * 2)`,
/// `min(20%, 200px)`, `10em`): `Len` with percentages of the grid's content
/// box. `None`: not a length.
fn track_len(t: &str, env: &LenEnv) -> Option<L::TrackSize> {
    let l = Length::parse(t).filter(|l| l.is_number())?;
    Some(match l.resolve(env) {
        L::Dimension::Px(v) => L::TrackSize::Px(v),
        L::Dimension::Percent(p) => L::TrackSize::Percent(p),
        d @ (L::Dimension::Calc(..) | L::Dimension::Expr(_)) => L::TrackSize::Len(d),
        _ => return None,
    })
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
        // a color that reads the node: `light-dark()`, `rgb(from currentColor ...)`
        // (see `crate::types::coerce`; the scheme is in the context)
        Value::String(s) => crate::color::with_current(current, || crate::value::parse_color(s)).unwrap_or(0),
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

/// The kind of an `overflow` value: 0 visible, 1 clip, 2 hidden, 3 scroll or auto.
fn overflow_kind(x: Atom) -> u8 {
    match x {
        a::CLIP => 1,
        a::HIDDEN => 2,
        a::SCROLL | a::AUTO => 3,
        _ => 0,
    }
}

/// `overflow-clip-margin`: px, after an optional box keyword, measured
/// from the padding box (`border-box` adds the border, `content-box`
/// takes the padding off).
fn clip_margin(value: &str, s: &L::Style, env: &LenEnv) -> f32 {
    let mut px = 0.0;
    let mut from = 0.0;
    for word in value.split_ascii_whitespace() {
        match word {
            "padding-box" => {}
            "border-box" => from = s.border.top.max(0.0),
            "content-box" => from = -match s.padding.top {
                L::Dimension::Px(p) => p,
                _ => 0.0,
            },
            w => px = Length::parse(w).and_then(|l| l.resolve_px(env)).unwrap_or(0.0).max(0.0),
        }
    }
    px + from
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

/// Set the `text4` bits `mask` of the style's rare text values to `bits`
/// (no rare values are made for zeros).
fn set_text4(cs: &mut ComputedStyle, mask: u32, bits: u32) {
    if bits != 0 || (cs.text.rare != 0 && cs.text.rare().text4 & mask != 0) {
        cs.text.set_rare(|r| r.text4 = (r.text4 & !mask) | (bits & mask));
    }
}

/// Set the `variants` bits `mask` of the style's rare text values to
/// `bits` (no rare values are made for zeros).
fn set_variants(cs: &mut ComputedStyle, mask: u32, bits: u32) {
    if bits != 0 || (cs.text.rare != 0 && cs.text.rare().variants & mask != 0) {
        cs.text.set_rare(|r| r.variants = (r.variants & !mask) | (bits & mask));
    }
}

/// `font-variant-east-asian` as `TextRare::EAST_ASIAN_BITS`.
fn east_asian_bits(s: &str) -> u32 {
    let mut bits = 0;
    for w in s.split_ascii_whitespace() {
        bits |= match w {
            "jis78" => 1 << TextRare::EAST_ASIAN_SHIFT,
            "jis83" => 2 << TextRare::EAST_ASIAN_SHIFT,
            "jis90" => 3 << TextRare::EAST_ASIAN_SHIFT,
            "jis04" => 4 << TextRare::EAST_ASIAN_SHIFT,
            "simplified" => 5 << TextRare::EAST_ASIAN_SHIFT,
            "traditional" => 6 << TextRare::EAST_ASIAN_SHIFT,
            "full-width" => 1 << (TextRare::EAST_ASIAN_SHIFT + 3),
            "proportional-width" => 2 << (TextRare::EAST_ASIAN_SHIFT + 3),
            "ruby" => TextRare::RUBY,
            _ => 0,
        };
    }
    bits
}

/// `text-wrap-style`: balance, pretty, or neither (auto, stable).
fn set_wrap_style(cs: &mut ComputedStyle, balance: bool, pretty: bool) {
    set_text4(cs, TextRare::PRETTY, if pretty { TextRare::PRETTY } else { 0 });
    if balance || (cs.text.rare != 0 && cs.text.rare().flags & TextRare::BALANCE != 0) {
        cs.text.set_rare(|r| r.flags = if balance { r.flags | TextRare::BALANCE } else { r.flags & !TextRare::BALANCE });
    }
}

/// Read CSS `text-box-edge` as `TextRare::EDGE_*` bits: `auto`, or one
/// or two of `text`, `cap`, `ex`, `ideographic`, `ideographic-ink` (above)
/// and `text`, `alphabetic`, `ideographic`, `ideographic-ink` (below).
/// One value is for both sides; `cap` and `ex` are alphabetic below.
/// The ideographic edges are taken as `text`. `None`: not valid.
pub fn text_box_edge(s: &str) -> Option<u32> {
    let words: Vec<String> = s.split_ascii_whitespace().map(str::to_ascii_lowercase).collect();
    let over = |w: &str| match w {
        "text" | "ideographic" | "ideographic-ink" => Some(0),
        "cap" => Some(1),
        "ex" => Some(2),
        _ => None,
    };
    let under = |w: &str| match w {
        "text" | "ideographic" | "ideographic-ink" => Some(0),
        "alphabetic" => Some(TextRare::EDGE_ALPHABETIC),
        _ => None,
    };
    let (o, u) = match words.as_slice() {
        [] => (0, 0),
        [w] if w == "auto" => (0, 0),
        [w] => {
            let o = over(w)?;
            (o, if o == 0 { 0 } else { TextRare::EDGE_ALPHABETIC })
        }
        [a, b] => (over(a)?, under(b)?),
        _ => return None,
    };
    Some(o << TextRare::EDGE_OVER_SHIFT | u)
}

/// Read CSS `hyphenate-character`: `auto` (all `'\0'`) or a quoted text
/// of one to four characters (`\2010` and the other CSS escapes work).
/// `None`: not valid.
pub fn hyphenate_character(s: &str) -> Option<[char; 4]> {
    let s = s.trim();
    let mut out = ['\0'; 4];
    if s.is_empty() || s.eq_ignore_ascii_case("auto") {
        return Some(out);
    }
    let q = s.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let inner = s.strip_prefix(q)?.strip_suffix(q)?;
    let chars: Vec<char> = css_unescape(inner).chars().collect();
    if chars.is_empty() || chars.len() > 4 || chars.contains(&'\0') {
        return None;
    }
    out[..chars.len()].copy_from_slice(&chars);
    Some(out)
}

/// The text of a CSS string without its escapes: `\2010 ` is U+2010, `\"`
/// is `"`.
fn css_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6 && it.peek().is_some_and(char::is_ascii_hexdigit) {
            hex.push(it.next().unwrap_or('0'));
        }
        if hex.is_empty() {
            out.extend(it.next());
            continue;
        }
        // (one white space after the digits belongs to the escape)
        if it.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            it.next();
        }
        out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
    }
    out
}

fn atom(v: Value) -> crate::atom::Atom {
    match v {
        Value::Atom(x) => x,
        _ => crate::atom::Atom::NONE,
    }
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
    /// `font-variation-settings`: a number for [`tag_settings`]; 0: normal.
    pub variations: u32,
    /// `font-feature-settings`: a number for [`tag_settings`]; 0: normal.
    pub features: u32,
    /// `word-spacing` in px.
    pub word_spacing: f32,
    /// `line-clamp`: most lines shown; 0: all. Not inherited.
    pub line_clamp: u16,
    /// `placeholder-color`, `selection-color`, `selection-background-color`
    /// (alpha 0: not set).
    pub placeholder_color: u32,
    pub selection_color: u32,
    pub selection_background: u32,
    /// `caret-color`, used when [`TextRare::CARET`] is set (else the text
    /// color: `auto` and `currentcolor`). Transparent hides the caret.
    pub caret_color: u32,
    /// The `TextRare::NO_*`, `BALANCE`, `CARET`, `SCHEME_*` and `ACCENT`
    /// bits (`hyphens`, `text-wrap`, `font-variant-ligatures`,
    /// `color-scheme`, `accent-color`).
    pub flags: u8,
    /// `accent-color`, used when [`TextRare::ACCENT`] is set (else `auto`).
    pub accent_color: u32,
    /// `scrollbar-color` (the thumb, the track), used when
    /// [`TextRare::SCROLLBAR`] is set (else `auto`).
    pub scrollbar_thumb: u32,
    pub scrollbar_track: u32,
    /// `text-underline-offset`, used when [`TextRare::OFFSET`] is set (else
    /// `auto`): px, or a percentage of the font size with
    /// [`TextRare::OFFSET_PERCENT`].
    pub underline_offset: f32,
    /// `tab-size`, used when [`TextRare::TAB`] is set (else 8 spaces): a
    /// number of spaces, or px with [`TextRare::TAB_PX`].
    pub tab_size: f32,
    /// `font-stretch` as a percentage; 0 is `normal` (100%).
    pub stretch: f32,
    /// The `TextRare::OFFSET`, `OFFSET_PERCENT`, `THICKNESS_PERCENT`,
    /// `TAB` and `TAB_PX` bits.
    pub more: u8,
    /// The SVG paint values (`fill`, `stroke` ...): a handle of
    /// [`crate::svg_paint::SvgPaint::of`]; 0: none is set.
    pub svg: u32,
    /// The values of CSS Text 4 and Fonts 4 few nodes set, packed: see
    /// [`TextRare::PRETTY`] and the constants after it.
    pub text4: u32,
    /// `hyphenate-character`: the characters shown at the end of a line
    /// that breaks inside a word; `'\0'` ends the text. All `'\0'`: `auto`.
    pub hyphen: [char; 4],
    /// The OpenType features of the `font-variant-*` properties and the
    /// `font-synthesis-*` and `font-optical-sizing` switches, packed: see
    /// [`TextRare::DLIG`] and the constants after it.
    pub variants: u32,
}

impl TextRare {
    /// `hyphens: none`.
    pub const NO_HYPHENS: u8 = 1;
    /// `text-wrap: balance`.
    pub const BALANCE: u8 = 2;
    /// `font-variant-ligatures: none` (or `no-common-ligatures`).
    pub const NO_LIGATURES: u8 = 4;
    /// `caret-color` is a color of its own (`caret_color`).
    pub const CARET: u8 = 8;
    /// `color-scheme` names `light`.
    pub const SCHEME_LIGHT: u8 = 16;
    /// `color-scheme` names `dark`.
    pub const SCHEME_DARK: u8 = 32;
    /// `accent-color` is a color (`accent_color`), not `auto`.
    pub const ACCENT: u8 = 64;
    /// `scrollbar-color` is two colors, not `auto`.
    pub const SCROLLBAR: u8 = 128;

    // `more`:
    /// `text-underline-offset` is a length (`underline_offset`), not `auto`.
    pub const OFFSET: u8 = 1;
    /// `underline_offset` is a percentage of the font size.
    pub const OFFSET_PERCENT: u8 = 2;
    /// `decoration_thickness` is a percentage of the font size.
    pub const THICKNESS_PERCENT: u8 = 4;
    /// `tab-size` is set (`tab_size`).
    pub const TAB: u8 = 8;
    /// `tab_size` is px, not a number of spaces.
    pub const TAB_PX: u8 = 16;

    // `text4`:
    /// `text-wrap-style: pretty`.
    pub const PRETTY: u32 = 1;
    /// `text-align-last`, in the three bits from [`TextRare::ALIGN_LAST_SHIFT`]:
    /// 0 auto, 1 start, 2 end, 3 left, 4 right, 5 center, 6 justify.
    pub const ALIGN_LAST_SHIFT: u32 = 1;
    pub const ALIGN_LAST: u32 = 7 << 1;
    /// `hyphens: auto`.
    pub const HYPHENS_AUTO: u32 = 1 << 4;
    /// `line-break`, in the two bits from [`TextRare::LINE_BREAK_SHIFT`]:
    /// 0 auto and normal, 1 loose, 2 strict, 3 anywhere.
    pub const LINE_BREAK_SHIFT: u32 = 5;
    pub const LINE_BREAK: u32 = 3 << 5;
    /// `text-box-trim`: the space above the first line, below the last
    /// line. Not inherited.
    pub const TRIM_START: u32 = 1 << 7;
    pub const TRIM_END: u32 = 1 << 8;
    /// `text-box-edge` above, in the two bits from [`TextRare::EDGE_OVER_SHIFT`]:
    /// 0 text, 1 cap, 2 ex. Not inherited.
    pub const EDGE_OVER_SHIFT: u32 = 9;
    pub const EDGE_OVER: u32 = 3 << 9;
    /// `text-box-edge` below: alphabetic (else text). Not inherited.
    pub const EDGE_ALPHABETIC: u32 = 1 << 11;
    /// `vertical-align: top` on a span: the top of its line is at the
    /// top of the line it is on (see `rf_text::TextStyle::line_top`).
    /// Not inherited.
    pub const LINE_TOP: u32 = 1 << 14;
    /// `white-space` keeps the line breaks of the text (`pre`, `pre-wrap`,
    /// `pre-line`, `break-spaces`; `white-space-collapse: preserve`,
    /// `preserve-breaks`, `break-spaces`). Without it a line break that a
    /// page read as HTML has in its text shows as a space. Inherited.
    pub const KEEP_BREAKS: u32 = 1 << 15;
    /// The `text4` bits that are not inherited.
    pub const TEXT4_OWN: u32 = Self::TRIM_START | Self::TRIM_END | Self::EDGE_OVER | Self::EDGE_ALPHABETIC | Self::LINE_TOP;
    /// The node's language (`lang`) is not English: `hyphens: auto` does
    /// not hyphenate (there are only English patterns).
    pub const LANG_OTHER: u32 = 1 << 12;
    /// `overflow-wrap: anywhere`: as `break-word`, and the cuts count for
    /// the min-content width.
    pub const WRAP_ANYWHERE: u32 = 1 << 13;

    /// `text-align-last` by its number (see [`TextRare::ALIGN_LAST_SHIFT`]).
    pub fn align_last(&self) -> u8 {
        ((self.text4 & Self::ALIGN_LAST) >> Self::ALIGN_LAST_SHIFT) as u8
    }

    /// `line-break` by its number (see [`TextRare::LINE_BREAK_SHIFT`]).
    pub fn line_break(&self) -> u8 {
        ((self.text4 & Self::LINE_BREAK) >> Self::LINE_BREAK_SHIFT) as u8
    }

    // `variants`:
    /// `font-variant-ligatures`: discretionary, historical and contextual
    /// ligatures on (`dlig`, `hlig`, `calt`).
    pub const DLIG: u32 = 1;
    pub const HLIG: u32 = 1 << 1;
    pub const CALT: u32 = 1 << 2;
    pub const LIGATURE_BITS: u32 = 7;
    /// `font-variant-numeric`, besides `tabular-nums` (`TextStyle::TABULAR`):
    /// `lnum`, `onum`, `pnum`, `frac`, `afrc`, `ordn`, `zero`.
    pub const LNUM: u32 = 1 << 3;
    pub const ONUM: u32 = 1 << 4;
    pub const PNUM: u32 = 1 << 5;
    pub const FRAC: u32 = 1 << 6;
    pub const AFRC: u32 = 1 << 7;
    pub const ORDN: u32 = 1 << 8;
    pub const ZERO: u32 = 1 << 9;
    pub const NUMERIC_BITS: u32 = 0x7F << 3;
    /// `font-variant-east-asian`: the forms in the three bits from
    /// [`TextRare::EAST_ASIAN_SHIFT`] (1 jis78, 2 jis83, 3 jis90, 4 jis04,
    /// 5 simplified, 6 traditional), the width in the next two (1 full, 2
    /// proportional), then ruby.
    pub const EAST_ASIAN_SHIFT: u32 = 10;
    pub const RUBY: u32 = 1 << 15;
    pub const EAST_ASIAN_BITS: u32 = 0x3F << 10;
    /// `font-variant-alternates: historical-forms` (`hist`).
    pub const HIST: u32 = 1 << 16;
    /// `font-variant-position`: sub (`subs`), super (`sups`).
    pub const SUB: u32 = 1 << 17;
    pub const SUPER: u32 = 1 << 18;
    /// `font-synthesis-weight`, `-style` and `-small-caps: none`.
    pub const NO_SYNTH_WEIGHT: u32 = 1 << 19;
    pub const NO_SYNTH_STYLE: u32 = 1 << 20;
    pub const NO_SYNTH_CAPS: u32 = 1 << 21;
    /// `font-optical-sizing: none`.
    pub const NO_OPTICAL_SIZE: u32 = 1 << 22;

    /// The OpenType features the `font-variant-*` values of `variants` turn
    /// on (tags), in a fixed order.
    pub fn variant_features(&self) -> impl Iterator<Item = [u8; 4]> + '_ {
        const FLAGS: [(u32, [u8; 4]); 15] = [
            (TextRare::DLIG, *b"dlig"),
            (TextRare::HLIG, *b"hlig"),
            (TextRare::CALT, *b"calt"),
            (TextRare::LNUM, *b"lnum"),
            (TextRare::ONUM, *b"onum"),
            (TextRare::PNUM, *b"pnum"),
            (TextRare::FRAC, *b"frac"),
            (TextRare::AFRC, *b"afrc"),
            (TextRare::ORDN, *b"ordn"),
            (TextRare::ZERO, *b"zero"),
            (TextRare::RUBY, *b"ruby"),
            (TextRare::HIST, *b"hist"),
            (TextRare::SUB, *b"subs"),
            (TextRare::SUPER, *b"sups"),
            (0, [0; 4]),
        ];
        let v = self.variants;
        let forms = match (v >> Self::EAST_ASIAN_SHIFT) & 7 {
            1 => Some(*b"jp78"),
            2 => Some(*b"jp83"),
            3 => Some(*b"jp90"),
            4 => Some(*b"jp04"),
            5 => Some(*b"smpl"),
            6 => Some(*b"trad"),
            _ => None,
        };
        let width = match (v >> (Self::EAST_ASIAN_SHIFT + 3)) & 3 {
            1 => Some(*b"fwid"),
            2 => Some(*b"pwid"),
            _ => None,
        };
        FLAGS.into_iter().filter(move |(bit, _)| *bit != 0 && v & bit != 0).map(|(_, tag)| tag).chain(forms).chain(width)
    }

    /// `hyphenate-character` as text; `None`: `auto`.
    pub fn hyphen_text(&self) -> Option<String> {
        (self.hyphen[0] != '\0').then(|| self.hyphen.iter().take_while(|c| **c != '\0').collect())
    }

    /// `text-decoration-thickness` in px for text of `font_size`; `None`:
    /// `auto` (what the font says).
    pub fn thickness(&self, font_size: f32) -> Option<f32> {
        let t = self.decoration_thickness;
        if t <= 0.0 {
            return None;
        }
        Some(if self.more & Self::THICKNESS_PERCENT != 0 { t * font_size / 100.0 } else { t })
    }

    /// `text-underline-offset` in px for text of `font_size`; `None`: `auto`.
    pub fn underline_offset(&self, font_size: f32) -> Option<f32> {
        if self.more & Self::OFFSET == 0 {
            return None;
        }
        let o = self.underline_offset;
        Some(if self.more & Self::OFFSET_PERCENT != 0 { o * font_size / 100.0 } else { o })
    }

    /// `font-stretch` as a percentage (100 is normal).
    pub fn stretch(&self) -> f32 {
        if self.stretch > 0.0 { self.stretch } else { 100.0 }
    }

    /// The used color scheme is dark: `color-scheme` names only `dark`, or
    /// names both or none (`normal`) and the app's scheme is dark.
    pub fn dark(&self, app_dark: bool) -> bool {
        match (self.flags & Self::SCHEME_LIGHT != 0, self.flags & Self::SCHEME_DARK != 0) {
            (true, false) => false,
            (false, true) => true,
            _ => app_dark,
        }
    }

    /// `accent-color`; None: `auto`.
    pub fn accent(&self) -> Option<u32> {
        (self.flags & Self::ACCENT != 0).then_some(self.accent_color)
    }

    /// `scrollbar-color` (the thumb, the track); None: `auto`.
    pub fn scrollbar_color(&self) -> Option<(u32, u32)> {
        (self.flags & Self::SCROLLBAR != 0).then_some((self.scrollbar_thumb, self.scrollbar_track))
    }

    /// The caret color for text of the color `text`.
    pub fn caret(&self, text: u32) -> u32 {
        if self.flags & Self::CARET != 0 { self.caret_color } else { text }
    }
}

/// Every different list of `font-variation-settings` and
/// `font-feature-settings` in use (see `crate::intern`). A list is kept
/// while a [`TextRare`] holds it.
static TAG_LISTS: LazyLock<Table<TagSettings>> = LazyLock::new(|| Table::new("font axes and features", &TAG_BYTES, None));
static TAG_BYTES: Counter = Counter::new("styles/font axes and features");

/// Axis values or feature switches: (tag, value).
pub type TagSettings = Vec<([u8; 4], f32)>;

impl Interned for TagSettings {
    fn hash_key(&self) -> u64 {
        crate::intern::hash_bytes(self.iter().map(|(t, v)| (u32::from_le_bytes(*t) as u64) << 32 | v.to_bits() as u64))
    }
    fn heap_bytes(&self) -> usize {
        self.capacity() * size_of::<([u8; 4], f32)>()
    }
}

/// The list of [`TextRare::variations`] or [`TextRare::features`].
pub fn tag_settings(n: u32) -> TagSettings {
    TAG_LISTS.get(n).unwrap_or_default()
}

/// The number of a list for [`tag_settings`] (0 for an empty list).
fn tag_list_number(list: TagSettings) -> u32 {
    if list.is_empty() {
        return 0;
    }
    TAG_LISTS.intern(list)
}

/// Read CSS `font-variation-settings` (`"wght" 650, "wdth" 80`) or
/// `font-feature-settings` (`"liga" 0, "tnum"`; a tag alone is 1, `on` 1,
/// `off` 0). `normal` is an empty list; `None`: not a valid value.
pub fn parse_tag_settings(s: &str) -> Option<TagSettings> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("normal") {
        return Some(Vec::new());
    }
    s.split(',')
        .map(|item| {
            let item = item.trim();
            let q = item.chars().next().filter(|c| *c == '"' || *c == '\'')?;
            let end = item[1..].find(q)? + 1;
            let tag = &item.as_bytes()[1..end];
            if tag.len() != 4 || !tag.iter().all(|b| (0x20..0x7F).contains(b)) {
                return None;
            }
            let v = match item[end + 1..].trim().to_ascii_lowercase().as_str() {
                "" | "on" => 1.0,
                "off" => 0.0,
                n => n.parse::<f32>().ok().filter(|v| v.is_finite())?,
            };
            Some(([tag[0], tag[1], tag[2], tag[3]], v))
        })
        .collect()
}

/// Every different [`TextRare`] in use (a handful per app, and one per
/// frame of an animation of one of its values; see `crate::intern`). The
/// frame pins the ones its styles hold ([`TextStyle::pin`]).
static RARE: LazyLock<Table<TextRare>> = LazyLock::new(|| Table::new("rare text values", &RARE_BYTES, Some((pin_rare_lists, unpin_rare_lists))));
static RARE_BYTES: Counter = Counter::new("styles/rare text values");

impl Interned for TextRare {
    fn hash_key(&self) -> u64 {
        let r = self;
        crate::intern::hash_bytes([
            r.indent.to_bits() as u64 | (r.decoration_color as u64) << 32,
            r.decoration_thickness.to_bits() as u64 | (r.word_spacing.to_bits() as u64) << 32,
            r.variations as u64 | (r.features as u64) << 32,
            r.placeholder_color as u64 | (r.selection_color as u64) << 32,
            r.selection_background as u64 | (r.line_clamp as u64) << 32 | (r.flags as u64) << 48 | (r.more as u64) << 56,
            r.scrollbar_thumb as u64 | (r.scrollbar_track as u64) << 32,
            r.underline_offset.to_bits() as u64 | (r.tab_size.to_bits() as u64) << 32,
            r.stretch.to_bits() as u64 | (r.caret_color as u64) << 32,
            r.svg as u64,
            r.text4 as u64 | (r.hyphen[0] as u64) << 32,
            r.hyphen[1] as u64 | (r.hyphen[2] as u64) << 21 | (r.hyphen[3] as u64) << 42,
            r.variants as u64,
        ])
    }
}

/// A new [`TextRare`] keeps its lists of axes and features.
fn pin_rare_lists(r: &TextRare) {
    TAG_LISTS.pin(r.variations);
    TAG_LISTS.pin(r.features);
    crate::svg_paint::pin(r.svg);
}

/// A [`TextRare`] that goes lets go of its lists.
fn unpin_rare_lists(r: &TextRare) {
    TAG_LISTS.unpin(r.variations);
    TAG_LISTS.unpin(r.features);
    crate::svg_paint::unpin(r.svg);
}

/// The number of values each shared style table holds now: font axes and
/// features, rare text values, text shadows past the second (for tests
/// and tools).
pub fn shared_table_sizes() -> [usize; 3] {
    [TAG_LISTS.len(), RARE.len(), crate::deco::more_shadows_len()]
}

impl TextStyle {
    /// `line-height: normal` in `line_height`: the height the font asks for
    /// (its ascent, descent and line gap, each rounded to whole pixels).
    pub const LINE_HEIGHT_NORMAL: f32 = 0.0;
    /// What `line-height: normal` is where no font is at hand (the `lh`
    /// unit, `vertical-align` in percent): 1.2 times the font size, as the
    /// CSS spec suggests.
    pub const NORMAL_GUESS: f32 = 1.2;

    /// The line height in pixels; for `normal` the guess of 1.2.
    #[inline]
    pub fn line_px(&self) -> f32 {
        self.font_size * if self.line_height > 0.0 { self.line_height } else { Self::NORMAL_GUESS }
    }

    pub const ROOT: TextStyle = TextStyle {
        color: 0xFFE6_E6E6,
        font_size: 13.0,
        weight: 400,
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
        shadows: TextShadows::NONE,
        bits: 0,
        rise: 0.0,
        rare: 0,
    };

    /// The weight is 600 or more: the text is drawn bold.
    pub fn bold(&self) -> bool {
        self.weight >= 600
    }

    // `bits`:
    /// text-decoration-line (three bits).
    pub const UNDERLINE: u32 = 1;
    pub const OVERLINE: u32 = 2;
    pub const LINE_THROUGH: u32 = 4;
    pub const DECORATION: u32 = 7;
    /// text-decoration-style, in the three bits from [`TextStyle::DECORATION_STYLE_SHIFT`]:
    /// 0 solid, 1 double, 2 dotted, 3 dashed, 4 wavy.
    pub const DECORATION_STYLE_SHIFT: u32 = 3;
    /// text-transform, in the two bits from [`TextStyle::TRANSFORM_SHIFT`]:
    /// 0 none, 1 uppercase, 2 lowercase, 3 capitalize.
    pub const TRANSFORM_SHIFT: u32 = 6;
    pub const TRANSFORM: u32 = 3 << 6;
    /// word-break: break-all.
    pub const BREAK_ALL: u32 = 1 << 8;
    /// word-break: keep-all.
    pub const KEEP_ALL: u32 = 1 << 9;
    /// overflow-wrap: break-word or anywhere (a word that is too wide for
    /// the line is cut at its end). Not set (`normal`, as on the web): the
    /// line breaks only between words, a word too wide sticks out.
    pub const CUT_WORDS: u32 = 1 << 10;
    /// white-space: break-spaces.
    pub const BREAK_SPACES: u32 = 1 << 11;
    /// font-variant-numeric: tabular-nums.
    pub const TABULAR: u32 = 1 << 12;
    /// text-overflow: ellipsis. Not inherited.
    pub const ELLIPSIS: u32 = 1 << 13;
    /// `indent` is a percentage of the text's width.
    pub const INDENT_PERCENT: u32 = 1 << 14;
    /// `image-rendering: pixelated` or `crisp-edges`: pictures are scaled
    /// with the nearest pixel, not filtered.
    pub const PIXELATED: u32 = 1 << 15;
    /// `appearance: none`: the node's widget parts are not drawn (see
    /// `is_look_part`). Not inherited: only the children read it.
    pub const BARE: u32 = 1 << 16;
    /// font-variant-caps, in the three bits from [`TextStyle::CAPS_SHIFT`]:
    /// 0 normal, 1 small-caps, 2 all-small-caps, 3 petite-caps,
    /// 4 all-petite-caps, 5 unicase, 6 titling-caps.
    pub const CAPS_SHIFT: u32 = 17;
    pub const CAPS: u32 = 7 << 17;
    /// font-kerning: none.
    pub const NO_KERNING: u32 = 1 << 20;
    /// text-underline-position: under.
    pub const UNDERLINE_UNDER: u32 = 1 << 21;
    /// writing-mode, in the three bits from [`TextStyle::WRITING_SHIFT`]:
    /// 0 horizontal-tb, 1 vertical-rl, 2 vertical-lr, 3 sideways-rl,
    /// 4 sideways-lr.
    pub const WRITING_SHIFT: u32 = 22;
    pub const WRITING: u32 = 7 << 22;
    /// text-orientation, in the two bits from [`TextStyle::ORIENTATION_SHIFT`]:
    /// 0 mixed, 1 upright, 2 sideways.
    pub const ORIENTATION_SHIFT: u32 = 25;
    pub const ORIENTATION: u32 = 3 << 25;
    /// `field-sizing: content`: an input or textarea is as large as its
    /// text. Not inherited.
    pub const FIELD_CONTENT: u32 = 1 << 27;
    /// `box-decoration-break: clone`: every piece of a span broken across
    /// lines has its border and padding on both ends. Not inherited.
    pub const DECORATION_CLONE: u32 = 1 << 28;
    /// `text-decoration-skip-ink`: 0 auto, 1 none, 2 all.
    pub const SKIP_INK_SHIFT: u32 = 29;
    pub const SKIP_INK: u32 = 3 << 29;
    /// `white-space: pre` (or `white-space-collapse: preserve` or
    /// `preserve-spaces`): spaces at the end of a line that does not wrap
    /// take room, as in a browser, instead of hanging out of it.
    pub const PRE_SPACES: u32 = 1 << 31;
    /// The bits that change how text is laid out (the others only how it is drawn).
    pub const LAYOUT_BITS: u32 = Self::TRANSFORM | Self::BREAK_ALL | Self::KEEP_ALL | Self::CUT_WORDS | Self::BREAK_SPACES | Self::TABULAR | Self::ELLIPSIS | Self::INDENT_PERCENT | Self::CAPS | Self::NO_KERNING | Self::FIELD_CONTENT | Self::PRE_SPACES;

    /// font-variant-caps as its number (see [`TextStyle::CAPS_SHIFT`]).
    /// writing-mode as its number (see [`TextStyle::WRITING_SHIFT`]).
    pub fn writing_mode(&self) -> u8 {
        ((self.bits & Self::WRITING) >> Self::WRITING_SHIFT) as u8
    }

    /// The lines of text run from top to bottom (or, with `sideways-lr`,
    /// from bottom to top): the text is drawn turned by 90 degrees.
    pub fn vertical(&self) -> bool {
        self.bits & Self::WRITING != 0
    }

    /// writing-mode as the layout sees it.
    pub fn writing(&self) -> L::Writing {
        match self.writing_mode() {
            0 => L::Writing::HorizontalTb,
            1 | 3 => L::Writing::VerticalRl,
            _ => L::Writing::VerticalLr,
        }
    }

    /// The physical sides (0 top, 1 right, 2 bottom, 3 left) of the
    /// logical ones: inline start, inline end, block start, block end,
    /// as `writing-mode` and `direction` put them.
    pub fn logical_sides(&self) -> [usize; 4] {
        let [is, ie, bs, be] = match self.writing_mode() {
            0 => [3, 1, 0, 2],
            1 | 3 => [0, 2, 1, 3],
            2 => [0, 2, 3, 1],
            // sideways-lr: the text runs from the bottom up
            _ => [2, 0, 3, 1],
        };
        if self.rtl { [ie, is, bs, be] } else { [is, ie, bs, be] }
    }

    pub fn caps(&self) -> u8 {
        ((self.bits & Self::CAPS) >> Self::CAPS_SHIFT) as u8
    }

    /// text-decoration-style as its number (see [`TextStyle::DECORATION_STYLE_SHIFT`]).
    pub fn decoration_style(&self) -> u16 {
        ((self.bits >> Self::DECORATION_STYLE_SHIFT) & 7) as u16
    }

    fn set_bits(&mut self, mask: u32, value: u32) {
        self.bits = (self.bits & !mask) | (value & mask);
    }

    /// The indent and the decoration color and thickness.
    pub fn rare(&self) -> TextRare {
        if self.rare == 0 {
            return TextRare::default();
        }
        RARE.get(self.rare).unwrap_or_default()
    }

    /// The handles of shared tables the style holds: (rare values, more
    /// text shadows). Both 0 for nearly every style.
    pub fn handles(&self) -> (u32, u32) {
        (self.rare, self.shadows.more_handle())
    }

    /// Keep the shared values of these handles ([`TextStyle::handles`]):
    /// a style that stays (the style of a box) pins them, and unpins them
    /// when it goes. A value nothing pins is dropped some sweeps after
    /// its last use (see `crate::intern`).
    pub fn pin(handles: (u32, u32)) {
        RARE.pin(handles.0);
        crate::deco::pin_shadows(handles.1);
    }

    /// Let go of [`TextStyle::pin`].
    pub fn unpin(handles: (u32, u32)) {
        RARE.unpin(handles.0);
        crate::deco::unpin_shadows(handles.1);
    }

    /// `font-variation-settings` of the style.
    pub fn variations(&self) -> TagSettings {
        if self.rare == 0 { Vec::new() } else { tag_settings(self.rare().variations) }
    }

    /// Set `text-decoration-thickness` in px (an animation does); 0 is `auto`.
    pub fn set_thickness(&mut self, px: f32) {
        let px = if px.is_finite() { px.max(0.0) } else { 0.0 };
        if px != 0.0 || self.rare != 0 {
            self.set_rare(|r| {
                r.decoration_thickness = px;
                r.more &= !TextRare::THICKNESS_PERCENT;
            });
        }
    }

    /// Set `text-underline-offset` in px (an animation does); `None` is `auto`.
    pub fn set_underline_offset(&mut self, px: Option<f32>) {
        let px = px.filter(|v| v.is_finite());
        if px.is_some() || self.rare != 0 {
            self.set_rare(|r| {
                r.underline_offset = px.unwrap_or(0.0);
                r.more = (r.more & !(TextRare::OFFSET | TextRare::OFFSET_PERCENT)) | if px.is_some() { TextRare::OFFSET } else { 0 };
            });
        }
    }

    /// Set `font-stretch` as a percentage (an animation does); 100 is normal.
    pub fn set_stretch(&mut self, percent: f32) {
        let p = if percent.is_finite() && percent > 0.0 && percent != 100.0 { percent } else { 0.0 };
        if p != 0.0 || self.rare != 0 {
            self.set_rare(|r| r.stretch = p);
        }
    }

    /// Set `tab-size` (an animation does): `px` true for pixels, else a
    /// number of spaces.
    pub fn set_tab_size(&mut self, size: f32, px: bool) {
        let size = if size.is_finite() { size.max(0.0) } else { 8.0 };
        let default = size == 8.0 && !px;
        if !default || self.rare != 0 {
            self.set_rare(|r| {
                r.tab_size = if default { 0.0 } else { size };
                r.more = (r.more & !(TextRare::TAB | TextRare::TAB_PX)) | if default { 0 } else { TextRare::TAB | if px { TextRare::TAB_PX } else { 0 } };
            });
        }
    }

    /// Set `font-variation-settings` (an animation does).
    pub fn set_variations(&mut self, list: TagSettings) {
        let n = tag_list_number(list);
        if n != 0 || self.rare != 0 {
            self.set_rare(|r| r.variations = n);
        }
    }

    /// Change the rare values. (When the table is full of values in use,
    /// they are left out, with a warning.)
    /// The handle of the SVG paint values (`fill`, `stroke` ...; see
    /// [`crate::svg_paint`]); 0: none is set.
    pub fn svg_paint(&self) -> u32 {
        if self.rare == 0 { 0 } else { self.rare().svg }
    }

    /// Change the SVG paint values (an animation does).
    pub fn set_svg_paint(&mut self, change: impl FnOnce(&mut crate::svg_paint::SvgPaint)) {
        let mut p = crate::svg_paint::SvgPaint::of(self.svg_paint());
        change(&mut p);
        let h = p.handle();
        if h != 0 || self.rare != 0 {
            self.set_rare(|r| r.svg = h);
        }
    }

    fn set_rare(&mut self, change: impl FnOnce(&mut TextRare)) {
        let mut r = self.rare();
        change(&mut r);
        self.rare = if r == TextRare::default() { 0 } else { RARE.intern(r) };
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
    compute_layered_own(ctx, node, parent_text, sheet, env, warnings, &mut |_, _| {})
}

/// [`compute_layered`], and `own` is told of each value set on the node
/// itself whether it is a style property (false: it changed nothing, like
/// `text` or `class`). An engine can learn from it which set values a style
/// depends on, and share one style between nodes that differ only in others.
pub fn compute_layered_own(ctx: &Context, node: NodeId, parent_text: &TextStyle, sheet: &[(Atom, Value)], env: &LenEnv, warnings: &mut Vec<String>, own: &mut dyn FnMut(Atom, bool)) -> ComputedStyle {
    compute_layered_split(ctx, node, parent_text, sheet, sheet.len(), env, warnings, own)
}

/// [`compute_layered_own`] where `sheet[important..]` are the values of
/// `!important` declarations: they win over the values set on the node
/// itself (CSS: an `!important` rule beats the `style` attribute).
#[allow(clippy::too_many_arguments)]
pub fn compute_layered_split(ctx: &Context, node: NodeId, parent_text: &TextStyle, sheet: &[(Atom, Value)], important: usize, env: &LenEnv, warnings: &mut Vec<String>, own: &mut dyn FnMut(Atom, bool)) -> ComputedStyle {
    compute_typed(ctx, node, ctx.type_info(node), parent_text, sheet, important, env, warnings, own)
}

/// The style a node of type `ty` with nothing set on it would get from
/// `sheet` below a parent with `parent_text`, without a node in the tree.
/// A text measured on its own (`Ui::measure_text`) is styled with it.
pub fn compute_for_type(ctx: &Context, ty: crate::TypeId, parent_text: &TextStyle, sheet: &[(Atom, Value)], env: &LenEnv, warnings: &mut Vec<String>) -> ComputedStyle {
    compute_typed(ctx, NodeId::NULL, ctx.registry().get(ty), parent_text, sheet, sheet.len(), env, warnings, &mut |_, _| {})
}

/// The shorthands that are properties of their own, with longhands that
/// are properties too (`border-color` and `border-top-color`).
fn is_family_shorthand(name: Atom) -> bool {
    matches!(name, a::MARGIN | a::PADDING | a::GAP | a::OVERFLOW | a::BORDER_WIDTH | a::BORDER_STYLE | a::BORDER_COLOR | a::BORDER_RADIUS | a::SCROLL_PADDING | a::SCROLL_MARGIN | a::OVERSCROLL_BEHAVIOR)
}

/// The shorthand (see [`is_family_shorthand`]) whose longhand `name` is,
/// physical or logical: `border-top-color` and `border-inline-start-color`
/// are longhands of `border-color`. Made once from the built-in names.
fn family_shorthand(name: Atom) -> Option<Atom> {
    static TABLE: std::sync::OnceLock<Vec<(u32, Atom)>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        const SIDES: [&str; 20] = [
            "top", "right", "bottom", "left", "inline", "block", "inline-start", "inline-end", "block-start", "block-end", "x", "y", "top-left", "top-right", "bottom-right", "bottom-left", "start-start", "start-end", "end-start", "end-end",
        ];
        let find = |n: &str| crate::builtin::ATOMS.iter().position(|x| *x == n).map(|i| i as u32);
        let mut t = Vec::new();
        for (short, prefix, suffix) in [
            (a::MARGIN, "margin-", ""),
            (a::PADDING, "padding-", ""),
            (a::SCROLL_PADDING, "scroll-padding-", ""),
            (a::SCROLL_MARGIN, "scroll-margin-", ""),
            (a::OVERSCROLL_BEHAVIOR, "overscroll-behavior-", ""),
            (a::OVERFLOW, "overflow-", ""),
            (a::BORDER_WIDTH, "border-", "-width"),
            (a::BORDER_STYLE, "border-", "-style"),
            (a::BORDER_COLOR, "border-", "-color"),
            (a::BORDER_RADIUS, "border-", "-radius"),
        ] {
            for side in SIDES {
                if let Some(i) = find(&format!("{prefix}{side}{suffix}")) {
                    t.push((i, short));
                }
            }
        }
        for gap in ["row-gap", "column-gap"] {
            t.extend(find(gap).map(|i| (i, a::GAP)));
        }
        rf_util::sort::sort_by_key(&mut t, |p| p.0);
        t
    });
    table.binary_search_by_key(&name.0, |p| p.0).ok().map(|i| table[i].1)
}

#[allow(clippy::too_many_arguments)]
fn compute_typed(ctx: &Context, node: NodeId, info: Option<&std::sync::Arc<TypeInfo>>, parent_text: &TextStyle, sheet: &[(Atom, Value)], important: usize, env: &LenEnv, warnings: &mut Vec<String>, own: &mut dyn FnMut(Atom, bool)) -> ComputedStyle {
    let base = info.map(|t| t.style_base.get_or_init(|| StyleBase::new(ctx, t)));
    let mut late = Late::default();
    let mut cs = match base {
        Some(base) => {
            late = Late { transform: base.transform.as_ref(), origin: base.origin.as_ref(), own: &base.own, border_current: base.border_current, ..Late::default() };
            ComputedStyle { text: *parent_text, ..base.style.clone() }
        }
        None => blank(*parent_text),
    };
    cs.text.bidi = UnicodeBidi::Normal;
    cs.text.bits &= !(TextStyle::ELLIPSIS | TextStyle::BARE | TextStyle::FIELD_CONTENT | TextStyle::DECORATION_CLONE);
    cs.text.rise = 0.0;
    // (line-clamp and text-box are not inherited; the SVG paint values
    // that the parent set itself are inherited ones here)
    if cs.text.rare != 0 {
        let r = cs.text.rare();
        if r.line_clamp != 0 || r.text4 & TextRare::TEXT4_OWN != 0 {
            // (the anonymous text of the HTML preset is the block's own lines:
            // the clamp of the block counts them)
            let keep = r.line_clamp != 0 && info.is_some_and(|t| ctx.atom_name(t.name).is_some_and(|n| &*n == "anonymous-text"));
            cs.text.set_rare(|r| {
                if !keep {
                    r.line_clamp = 0;
                }
                r.text4 &= !TextRare::TEXT4_OWN;
            });
        }
        if r.svg != 0 {
            let mut p = crate::svg_paint::SvgPaint::of(r.svg);
            if p.own != 0 || p.set & crate::svg_paint::SvgPaint::SHAPES != 0 {
                // (the rules for the shapes of a picture are the svg node's alone)
                p.own = 0;
                p.set_shapes(&[]);
                let h = p.handle();
                cs.text.set_rare(|r| r.svg = h);
            }
        }
    }
    // A type that overrides an inherited property's default (like `b` for
    // font-weight) uses that default instead of the parent's value, the way a
    // browser's built-in stylesheet does.
    let inherited = base.map_or(&[][..], |b| &b.text);
    let set = ctx.node(node).map_or(&[][..], |n| &n.props);
    let (normal, over) = sheet.split_at(important.min(sheet.len()));
    // later values win: type defaults, then the sheet, then the node, then
    // the sheet's `!important` values
    let all = || inherited.iter().chain(normal).chain(set).chain(over);
    // The font size, the color scheme and the text color first: `em`
    // lengths, `light-dark()` and `currentColor` in the other values read
    // them. (The color and the accent color come after the scheme.)
    let is_root = env.rem.is_nan();
    let mut local = LenEnv::new(parent_text.font_size, if is_root { TextStyle::ROOT.font_size } else { env.rem }, env.viewport);
    local.container = env.container;
    local.css_env = env.css_env;
    local.rlh = env.rlh;
    local.font = env.font;
    local.scale = env.scale;
    // (`lh` in `line-height` is the parent's line height)
    local.lh = parent_text.line_px();
    let (mut color, mut accent, mut line_height) = (None, None, None);
    // (a value of `Null` in the sheet is CSS `inherit` for a text property)
    for (name, value) in all().filter(|(name, _)| matches!(*name, a::FONT_SIZE | a::COLOR | a::COLOR_SCHEME | a::ACCENT_COLOR | a::LINE_HEIGHT)) {
        match (*name, value) {
            (a::COLOR, _) => color = Some(value),
            (a::ACCENT_COLOR, _) => accent = Some(value),
            // (after the font size: `1.5em` is of the node's own)
            (a::LINE_HEIGHT, _) => line_height = Some(value),
            (_, Value::Null) => inherit_text(&mut cs.text, parent_text, *name),
            _ => {
                apply(ctx, &mut cs, &mut late, &local, *name, value);
            }
        }
    }
    // the side of `light-dark()`: the node's `color-scheme`, else the app's
    let rare = if cs.text.rare != 0 { Some(cs.text.rare()) } else { None };
    local.dark = rare.map_or(env.dark, |r| r.dark(env.dark));
    let mut cx = crate::color::ColorContext { current: cs.text.color, dark: local.dark, accent: rare.and_then(|r| r.accent()) };
    let mut read = 0;
    if let Some(value) = color {
        read |= crate::color::with_context(cx, || match value {
            Value::Null => inherit_text(&mut cs.text, parent_text, a::COLOR),
            _ => _ = apply(ctx, &mut cs, &mut late, &local, a::COLOR, value),
        })
        .1;
        cx.current = cs.text.color;
    }
    if let Some(value) = accent {
        read |= crate::color::with_context(cx, || apply(ctx, &mut cs, &mut late, &local, a::ACCENT_COLOR, value)).1;
        cx.accent = cs.text.rare().accent();
    }
    local.em = cs.text.font_size;
    match line_height {
        Some(Value::Null) => inherit_text(&mut cs.text, parent_text, a::LINE_HEIGHT),
        Some(value) => {
            apply(ctx, &mut cs, &mut late, &local, a::LINE_HEIGHT, value);
        }
        None => {}
    }
    local.lh = cs.text.line_px();
    if is_root {
        local.rem = cs.text.font_size;
        local.rlh = local.lh;
    }
    let first = inherited.len() + normal.len();
    let last = first + set.len();
    // a shorthand set on the node (the style attribute's `border-color`)
    // wins over the sheet's longhands of it (`border-top: 1px solid` gives
    // `border-top-color`), as on the web; not over `!important` ones
    let shorthands: Vec<Atom> = set.iter().map(|(n, _)| *n).filter(|&n| is_family_shorthand(n)).collect();
    // A checkbox or radio of a web page with `appearance: auto` leaves out
    // the page's border and padding, as Chromium's theme does; with
    // `appearance: none` the page's CSS draws it and they count.
    let themed = base.is_some_and(|b| b.check) && ctx.node(node).is_some_and(|n| !n.alias.is_none()) && all().rfind(|(name, _)| *name == a::APPEARANCE).is_none_or(|(_, v)| !matches!(v, Value::Atom(x) if *x == a::NONE));
    read |= crate::color::with_context(cx, || {
        for (i, (name, value)) in all().enumerate() {
            if !shorthands.is_empty() && (inherited.len()..first).contains(&i) && family_shorthand(*name).is_some_and(|s| shorthands.contains(&s)) {
                continue;
            }
            // (the values set on the node have no order of their own: of
            // them, a logical value wins over the physical one of its
            // side; a style attribute that needs the order goes through
            // the cascade)
            late.seq = if (first..last).contains(&i) { last as u32 } else { i as u32 + 1 };
            let used = match value {
                _ if matches!(*name, a::FONT_SIZE | a::COLOR | a::COLOR_SCHEME | a::ACCENT_COLOR | a::LINE_HEIGHT) => true,
                _ if themed && is_box_edge(*name) => true,
                // (a table element of the HTML preset is a grid: the page's
                // `display: table` keeps it one)
                Value::Atom(x) if *name == a::DISPLAY && (*x == a::TABLE || *x == a::INLINE_TABLE) && base.is_some_and(|b| b.table) => true,
                Value::Null => {
                    inherit_text(&mut cs.text, parent_text, *name);
                    true
                }
                _ => apply(ctx, &mut cs, &mut late, &local, *name, value),
            };
            if (first..last).contains(&i) {
                own(*name, used);
            }
        }
        // `appearance: none` on the widget above: its parts are not drawn,
        // but its label (the node's own CSS draws the widget)
        if parent_text.bits & TextStyle::BARE != 0 && is_look_part(ctx, node) {
            cs.layout.display = L::Display::None;
        }
        if base.is_some_and(|b| b.button) {
            button_box(&mut cs, all());
        } else if base.is_some_and(|b| b.style.layout.display == L::Display::Flex && b.control) || (base.is_some_and(|b| b.style.layout.display == L::Display::Flex) && ctx.node(node).is_some_and(|n| !n.alias.is_none())) {
            control_box(&mut cs, all());
        }
        // (a form control with `display: block` keeps its own width, as in
        // a browser: a text field is as wide as its size, not as the block)
        if base.is_some_and(|b| b.control) && block_display(all()) {
            cs.layout.fit_in_block = true;
        }
        finish(&mut cs, late, &local, parent_text.writing(), warnings);
        if base.is_some_and(|b| b.button) {
            themed_button(&mut cs);
        }
    })
    .1;
    if read & crate::color::READ_SCHEME != 0 {
        local.used.set(local.used.get() | LenEnv::SCHEME);
    }
    env.used.set(env.used.get() | local.used.get());
    cs
}

/// A part of a widget (see `rf-widgets`) that is a piece of its look: not
/// its text (a type made from `text`, like a select's chosen text) and not
/// a label (its type name ends with `-label`). As in browsers,
/// `appearance: none` takes away the decoration, not the content.
fn is_look_part(ctx: &Context, node: NodeId) -> bool {
    let Some(n) = ctx.node(node) else { return false };
    if n.host.is_null() || n.get_set(a::PART).is_none() {
        return false;
    }
    let reg = ctx.registry();
    if reg.find(a::TEXT).is_some_and(|text| reg.is_a(n.ty, text)) {
        return false;
    }
    ctx.type_info(node).and_then(|t| ctx.atom_name(t.name)).is_some_and(|name| !name.ends_with("-label"))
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
        a::FONT_WEIGHT => t.weight = parent.weight,
        a::FONT_STYLE => t.italic = parent.italic,
        a::FONT_FAMILY => t.family = parent.family,
        a::LINE_HEIGHT => t.line_height = parent.line_height,
        a::LETTER_SPACING => t.letter_spacing = parent.letter_spacing,
        a::TEXT_ALIGN => t.align = parent.align,
        a::VISIBILITY => t.hidden = parent.hidden,
        a::DIRECTION => t.rtl = parent.rtl,
        a::WRITING_MODE => t.bits = t.bits & !TextStyle::WRITING | parent.bits & TextStyle::WRITING,
        a::TEXT_ORIENTATION => t.bits = t.bits & !TextStyle::ORIENTATION | parent.bits & TextStyle::ORIENTATION,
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
    /// Effect property names (`filter`, ...) that this type declares for a
    /// use of its own (the `filter` text of a tree view): no effect then.
    own: Vec<Atom>,
    /// The type's `border-color` is `currentColor` (the CSS default): the
    /// node's own text color, known only when its style is computed.
    border_current: bool,
    /// The type is `button` or made from it (see [`button_box`]).
    button: bool,
    /// The type is a form control of HTML: a text field, or a widget
    /// (rf-widgets) that the HTML preset makes of an `input` or a `select`
    /// (see [`CONTROLS`]).
    control: bool,
    /// The type is `checkbox` or `radio` (rf-widgets), or made from one.
    check: bool,
    /// The type is `table` (the HTML preset makes it a grid): `display:
    /// table` and `inline-table` keep the display it has.
    table: bool,
}

/// A width of the border or a padding (a shorthand, a side, a logical side).
fn is_box_edge(name: Atom) -> bool {
    matches!(
        name,
        a::PADDING | a::PADDING_TOP | a::PADDING_RIGHT | a::PADDING_BOTTOM | a::PADDING_LEFT | a::PADDING_INLINE_START | a::PADDING_INLINE_END | a::PADDING_BLOCK_START | a::PADDING_BLOCK_END | a::BORDER_WIDTH
    ) || PHYSICAL_BORDERS[0].contains(&name)
        || LOGICAL_BORDERS[0].contains(&name)
}

/// The types of the form controls of HTML: with `display: block` their
/// `auto` width in a block is their own (fit-content), not the block's.
const CONTROLS: [&str; 11] = ["input", "select", "checkbox", "radio", "slider", "number-field", "date-picker", "time-picker", "color-picker", "combo-box", "file-input"];

/// Is the last `display` of `values` `block` or `flow-root`?
fn block_display<'a>(values: impl Iterator<Item = &'a (Atom, Value)>) -> bool {
    values.filter(|(name, _)| *name == a::DISPLAY).last().is_some_and(|(_, v)| matches!(v, Value::Atom(d) if *d == a::BLOCK || *d == a::FLOW_ROOT))
}

/// The border and the background of a button of the HTML preset
/// (`2px outset`), as Chromium's `ButtonBorder` and `ButtonFace`: in the
/// light color scheme, and in the dark one.
const UA_BUTTON_COLORS: [(u32, u32); 2] = [(0xFF76_7676, 0xFFEF_EFEF), (0xFF6B_6B6B, 0xFF6B_6B6B)];

/// A button that keeps the border and the background of the HTML preset
/// (`2px outset`, see `html.rs`) and has `appearance: auto` is drawn as
/// Chromium's theme draws it: a thin gray line at the edge of its border
/// box, the background inside. The border keeps its 2 px in the layout.
/// When the page sets a border or a background, the theme is gone, as in
/// Chromium, and the outset border shows.
fn themed_button(cs: &mut ComputedStyle) {
    let p = &cs.paint;
    let Some(d) = p.deco.as_deref() else { return };
    let plain = d.line == Line::Outset && d.sides == [Side::default(); 4] && d.layers.is_empty() && d.border_image.is_none();
    let colors = (p.border_color, p.background);
    if !plain || p.border_width != 2.0 || !UA_BUTTON_COLORS.contains(&colors) || p.gradient_to != 0 || cs.text.bits & TextStyle::BARE != 0 {
        return;
    }
    let (line, face) = colors;
    cs.paint.border_color = face;
    cs.paint.border_current = false;
    if let Some(d) = cs.paint.deco.as_deref_mut() {
        d.line = Line::Solid;
        // (a focus ring of the page or the skin is an outline: it wins)
        if d.outline.is_none() {
            d.outline = crate::deco::Outline { width: 1.0, offset: -1.0, color: line, line: Line::Solid };
        }
    }
}

/// A browser's button with its own display (`inline-block`, or `block`)
/// centers its content in a box of its own. With `display: flex` or
/// `grid` from the app it is a plain flex or grid container, whose
/// `justify-content` and `align-items` are `normal`. Here a button whose
/// display is not set, or is block, inline-block, inline or flow-root, is
/// a flex row that centers its content where `justify-content` and
/// `align-items` are not set. Any other display drops the type's own
/// `align-items`.
fn button_box<'a>(cs: &mut ComputedStyle, values: impl Iterator<Item = &'a (Atom, Value)>) {
    // (whatever its display, a button with an auto width is as wide as
    // its content in a block, as HTML says: `display: flex` or `block`
    // makes it a block-level box, not one as wide as the block)
    cs.layout.fit_in_block = true;
    let (mut display, mut justify, mut align, mut text_align) = (None, false, false, false);
    for (name, value) in values {
        match *name {
            a::DISPLAY => display = Some(atom(value.clone())),
            a::TEXT_ALIGN => text_align = true,
            a::JUSTIFY_CONTENT => justify = true,
            a::ALIGN_ITEMS => align = true,
            _ => {}
        }
    }
    let own = display.is_none_or(|x| x == a::BLOCK || x == a::INLINE_BLOCK || x == a::INLINE || x == a::FLOW_ROOT);
    if own {
        cs.inline = false;
        cs.layout.display = L::Display::Flex;
        // (a button with `display: block` is a block-level box: in a line
        // of text it stands on a line of its own, as wide as its content, and
        // with only boxes around it CSS takes it out of the line; that is
        // what a flex box set by the page does, see `items`)
        if display.is_some_and(|x| x == a::BLOCK || x == a::FLOW_ROOT) {
            cs.items = true;
        }
        // A browser puts the button's lines by its `text-align` (HTML
        // gives it `center`): a `text-align` set on the button (or in the
        // type's sheet) moves the content and the place of an absolute
        // child with no insets (`line_start`). Without one it is centred.
        // (`at_end`: the line is at the end of the row, None: centred)
        let rtl = cs.layout.rtl;
        let at_end = match cs.text.align {
            _ if !text_align => None,
            TextAlign::Center => None,
            TextAlign::Left => Some(rtl),
            TextAlign::Right => Some(!rtl),
            TextAlign::End => Some(true),
            TextAlign::Start | TextAlign::Justify => Some(false),
        };
        cs.layout.line_start = text_align.then(|| at_end.map_or(0.5, |end| (end != rtl) as u8 as f32));
        if !justify {
            cs.layout.justify_content = match at_end {
                None => L::JustifyContent::Center,
                Some(false) => L::JustifyContent::FlexStart,
                Some(true) => L::JustifyContent::FlexEnd,
            };
        }
        if !align {
            cs.layout.align_items = L::AlignItems::Center;
        }
    } else if !align {
        cs.layout.align_items = L::AlignItems::Stretch;
    }
}

/// A form control of a web page that a flex box of the engine shows (the
/// HTML preset makes `<input type="date">` a `date-picker`, see
/// `Node::alias`; a `select`): in a browser the page's `display` sets only how the
/// control sits among its neighbours, not how its insides are laid out.
/// So `block` and `flow-root` keep it a flex box, block-level; `inline`
/// and `inline-block` make it an inline flex box.
fn control_box<'a>(cs: &mut ComputedStyle, values: impl Iterator<Item = &'a (Atom, Value)>) {
    let Some(display) = values.filter(|(name, _)| *name == a::DISPLAY).last().map(|(_, v)| atom(v.clone())) else { return };
    if display == a::BLOCK || display == a::FLOW_ROOT {
        cs.layout.display = L::Display::Flex;
    } else if display == a::INLINE || display == a::INLINE_BLOCK {
        cs.inline = false;
        cs.inline_box = true;
        cs.layout.inline_level = true;
        cs.layout.display = L::Display::Flex;
    }
}

/// Set or clear [`TextRare::KEEP_BREAKS`] (only a change touches the
/// shared table of rare values).
fn keep_breaks(t: &mut TextStyle, keep: bool) {
    let has = t.rare != 0 && t.rare().text4 & TextRare::KEEP_BREAKS != 0;
    if has != keep {
        t.set_rare(|r| r.text4 ^= TextRare::KEEP_BREAKS);
    }
}

/// The decoration properties (see `deco.rs`).
fn is_deco(name: Atom) -> bool {
    matches!(
        name,
        a::BACKGROUND_IMAGE
            | a::BACKGROUND_SIZE
            | a::BACKGROUND_POSITION
            | a::BACKGROUND_REPEAT
            | a::BACKGROUND_CLIP
            | a::BACKGROUND_ORIGIN
            | a::BACKGROUND_ATTACHMENT
            | a::BACKGROUND_BLEND_MODE
            | a::BOX_SHADOW
            | a::BORDER_STYLE
            | a::BORDER_TOP_WIDTH
            | a::BORDER_RIGHT_WIDTH
            | a::BORDER_BOTTOM_WIDTH
            | a::BORDER_LEFT_WIDTH
            | a::BORDER_TOP_STYLE
            | a::BORDER_RIGHT_STYLE
            | a::BORDER_BOTTOM_STYLE
            | a::BORDER_LEFT_STYLE
            | a::BORDER_TOP_COLOR
            | a::BORDER_RIGHT_COLOR
            | a::BORDER_BOTTOM_COLOR
            | a::BORDER_LEFT_COLOR
            | a::BORDER_TOP_LEFT_RADIUS
            | a::BORDER_TOP_RIGHT_RADIUS
            | a::BORDER_BOTTOM_RIGHT_RADIUS
            | a::BORDER_BOTTOM_LEFT_RADIUS
            | a::OUTLINE_WIDTH
            | a::OUTLINE_STYLE
            | a::OUTLINE_COLOR
            | a::OUTLINE_OFFSET
            | a::BORDER_IMAGE_SOURCE
            | a::BORDER_IMAGE_SLICE
            | a::BORDER_IMAGE_WIDTH
            | a::BORDER_IMAGE_OUTSET
            | a::BORDER_IMAGE_REPEAT
    ) || is_logical_border(name)
}

/// The border properties that name a side by the text (`border-block-start-width`, ...).
fn is_logical_border(name: Atom) -> bool {
    LOGICAL_BORDERS.iter().any(|l| l.contains(&name))
}

/// The logical border longhands, each in the order inline start, inline
/// end, block start, block end; the corners start-start, start-end,
/// end-start, end-end (block side first).
const LOGICAL_BORDERS: [[Atom; 4]; 4] = [
    [a::BORDER_INLINE_START_WIDTH, a::BORDER_INLINE_END_WIDTH, a::BORDER_BLOCK_START_WIDTH, a::BORDER_BLOCK_END_WIDTH],
    [a::BORDER_INLINE_START_STYLE, a::BORDER_INLINE_END_STYLE, a::BORDER_BLOCK_START_STYLE, a::BORDER_BLOCK_END_STYLE],
    [a::BORDER_INLINE_START_COLOR, a::BORDER_INLINE_END_COLOR, a::BORDER_BLOCK_START_COLOR, a::BORDER_BLOCK_END_COLOR],
    [a::BORDER_START_START_RADIUS, a::BORDER_START_END_RADIUS, a::BORDER_END_START_RADIUS, a::BORDER_END_END_RADIUS],
];

/// The physical border properties, by side (top, right, bottom, left)
/// and by corner (top left, clockwise).
const PHYSICAL_BORDERS: [[Atom; 4]; 4] = [
    [a::BORDER_TOP_WIDTH, a::BORDER_RIGHT_WIDTH, a::BORDER_BOTTOM_WIDTH, a::BORDER_LEFT_WIDTH],
    [a::BORDER_TOP_STYLE, a::BORDER_RIGHT_STYLE, a::BORDER_BOTTOM_STYLE, a::BORDER_LEFT_STYLE],
    [a::BORDER_TOP_COLOR, a::BORDER_RIGHT_COLOR, a::BORDER_BOTTOM_COLOR, a::BORDER_LEFT_COLOR],
    [a::BORDER_TOP_LEFT_RADIUS, a::BORDER_TOP_RIGHT_RADIUS, a::BORDER_BOTTOM_RIGHT_RADIUS, a::BORDER_BOTTOM_LEFT_RADIUS],
];

/// The decoration values with the logical border properties put on the
/// physical sides `sides` names (see [`TextStyle::logical_sides`]). Of two
/// values for one side, the later one wins, as in the list.
#[cold]
fn physical_borders(set: Vec<(Atom, &Value)>, sides: [usize; 4]) -> Vec<(Atom, &Value)> {
    // the corner of a block side and an inline side
    let corner = |b: usize, i: usize| match (b.min(i), b.max(i)) {
        (0, 3) => 0,
        (0, 1) => 1,
        (1, 2) => 2,
        _ => 3,
    };
    let [is, ie, bs, be] = sides;
    let corners = [corner(bs, is), corner(bs, ie), corner(be, is), corner(be, ie)];
    let mut out: Vec<(Atom, &Value)> = Vec::with_capacity(set.len());
    for (name, value) in set {
        let name = LOGICAL_BORDERS
            .iter()
            .enumerate()
            .find_map(|(k, l)| l.iter().position(|n| *n == name).map(|j| PHYSICAL_BORDERS[k][if k == 3 { corners[j] } else { sides[j] }]))
            .unwrap_or(name);
        out.retain(|e| e.0 != name);
        out.push((name, value));
    }
    out
}

/// The effect properties (see `effects.rs`).
fn is_effect(name: Atom) -> bool {
    matches!(name, a::FILTER | a::BACKDROP_FILTER | a::MASK_IMAGE | a::MASK_SIZE | a::MASK_POSITION | a::MASK_REPEAT | a::MASK_CLIP | a::MASK_ORIGIN | a::MASK_COMPOSITE | a::MASK_MODE | a::MASK_BORDER_SOURCE | a::MASK_BORDER_SLICE | a::MASK_BORDER_WIDTH | a::MASK_BORDER_OUTSET | a::MASK_BORDER_REPEAT | a::MASK_BORDER_MODE | a::CLIP_PATH | a::WILL_CHANGE | a::MIX_BLEND_MODE | a::ISOLATION) || is_glass(name)
}

/// The properties of the glass material (see `effects::GlassStyle`).
fn is_glass(name: Atom) -> bool {
    matches!(name, a::MATERIAL | a::GLASS_REFRACTION | a::GLASS_EDGE | a::GLASS_DISPERSION | a::GLASS_HIGHLIGHT | a::GLASS_LIGHT_ANGLE | a::GLASS_LIGHT_ELEVATION | a::GLASS_PROFILE | a::GLASS_THICKNESS | a::GLASS_DEPTH | a::GLASS_SHADOW | a::GLASS_TINT | a::GLASS_ADAPT | a::GLASS_SHADE | a::GLASS_GLOW | a::GLASS_PRESENCE | a::GLASS_SPILL | a::GLASS_MERGE)
}

impl StyleBase {
    fn new(ctx: &Context, ty: &TypeInfo) -> StyleBase {
        let node_type = ctx.registry().node_type();
        let mut style = blank(TextStyle::ROOT);
        let mut late = Late::default();
        let mut text = Vec::new();
        let mut own = Vec::new();
        let mut border_current = false;
        for p in &ty.props {
            let declared = Some(p.declared_by) != node_type;
            match p.name {
                name if is_effect(name) && declared => own.push(name),
                a::COLOR | a::FONT_SIZE | a::FONT_WEIGHT | a::FONT_STYLE | a::FONT_FAMILY | a::LINE_HEIGHT | a::LETTER_SPACING | a::TEXT_ALIGN | a::DIRECTION | a::WHITE_SPACE | a::FONT_SMOOTH | a::TEXT_RENDERING | a::VISIBILITY
                | a::TEXT_DECORATION_LINE | a::TEXT_DECORATION_STYLE | a::TEXT_DECORATION_COLOR | a::TEXT_DECORATION_THICKNESS | a::TEXT_TRANSFORM | a::WORD_BREAK | a::OVERFLOW_WRAP | a::TEXT_INDENT | a::FONT_VARIANT_NUMERIC | a::FONT_VARIATION_SETTINGS | a::FONT_FEATURE_SETTINGS
                | a::WORD_SPACING | a::LINE_CLAMP | a::HYPHENS | a::TEXT_WRAP | a::FONT_VARIANT_LIGATURES
                | a::FONT_VARIANT_EAST_ASIAN | a::FONT_VARIANT_ALTERNATES | a::FONT_VARIANT_POSITION | a::FONT_SYNTHESIS_WEIGHT | a::FONT_SYNTHESIS_STYLE | a::FONT_SYNTHESIS_SMALL_CAPS | a::FONT_OPTICAL_SIZING
                | a::WHITE_SPACE_COLLAPSE | a::TEXT_WRAP_MODE | a::TEXT_WRAP_STYLE | a::TEXT_ALIGN_LAST | a::HYPHENATE_CHARACTER | a::LINE_BREAK | a::TEXT_BOX_TRIM | a::TEXT_BOX_EDGE
                | a::PLACEHOLDER_COLOR | a::SELECTION_COLOR | a::SELECTION_BACKGROUND_COLOR | a::CARET_COLOR | a::IMAGE_RENDERING | a::SCROLLBAR_COLOR
                | a::WRITING_MODE | a::TEXT_ORIENTATION => {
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
                a::SCROLL_PADDING_TOP | a::SCROLL_PADDING_RIGHT | a::SCROLL_PADDING_BOTTOM | a::SCROLL_PADDING_LEFT | a::SCROLL_MARGIN_TOP | a::SCROLL_MARGIN_RIGHT | a::SCROLL_MARGIN_BOTTOM | a::SCROLL_MARGIN_LEFT | a::OVERSCROLL_BEHAVIOR_X | a::OVERSCROLL_BEHAVIOR_Y => {}
                a::TRANSFORM | a::TRANSFORM_ORIGIN | a::PERSPECTIVE | a::PERSPECTIVE_ORIGIN | a::TRANSFORM_STYLE | a::BACKFACE_VISIBILITY | a::TRANSLATE | a::ROTATE | a::SCALE if !declared => {}
                a::OFFSET_PATH | a::OFFSET_DISTANCE | a::OFFSET_ROTATE | a::OFFSET_ANCHOR | a::OFFSET_POSITION if !declared => {}
                // set only where declared: an image without them uses its `fit`
                a::OBJECT_FIT | a::OBJECT_POSITION if !declared => {}
                // no gradient (the blank style has none): the default color,
                // transparent, would be a gradient to transparent
                a::BACKGROUND_GRADIENT_TO if !declared => {}
                a::BORDER_COLOR if p.default == Value::Atom(a::CURRENTCOLOR) => border_current = true,
                _ => {
                    apply(ctx, &mut style, &mut late, &LenEnv::default(), p.name, &p.default);
                }
            }
        }
        // (every node is `relative` by default: only a declared value positions it)
        style.positioned = false;
        style.items = false;
        style.block = false;
        let reg = ctx.registry();
        let button = reg.find(a::BUTTON).is_some_and(|b| reg.is_a(ty.id, b));
        let control = CONTROLS.iter().any(|c| ctx.lookup_atom(c).and_then(|c| reg.find(c)).is_some_and(|c| reg.is_a(ty.id, c)));
        let check = [a::CHECKBOX, a::RADIO].iter().any(|&c| reg.find(c).is_some_and(|c| reg.is_a(ty.id, c)));
        // a slider's thumb moves in its content box, as a browser's range
        // input keeps it inside the padding (its parts are absolute); so do
        // the step arrows of a number input of a page
        style.layout.abs_in_content = ["slider", "number-field"].iter().any(|t| ctx.lookup_atom(t).and_then(|s| reg.find(s)).is_some_and(|s| reg.is_a(ty.id, s)));
        let table = reg.find(a::TABLE).is_some_and(|t| reg.is_a(ty.id, t));
        StyleBase { style, text, transform: late.transform.cloned(), origin: late.origin.cloned(), own, border_current, button, control, check, table }
    }
}

/// Values that are read at the end, when the others are known.
#[derive(Default)]
struct Late<'v> {
    /// `border-color` is still the type's `currentColor`: no value of the
    /// sheet or the node set it.
    border_current: bool,
    transform: Option<&'v Value>,
    /// Only matters with a transform.
    origin: Option<&'v Value>,
    /// The logical margins, paddings, insets and sizes that are set
    /// (nearly no node has one). Which side they are is known when the
    /// direction and the writing mode are.
    logical: Option<Box<Logical>>,
    /// The place in the cascade of the value that is applied (see
    /// [`Logical`]).
    seq: u32,
    /// The 3D properties that are set (`perspective`, `transform-style`,
    /// ...): nearly no node has one. The list and the origin are read at
    /// the end.
    space: Option<Box<NodeTransform>>,
    /// Warnings of `space` values that could not be read.
    space_warnings: Vec<String>,
    /// The effect properties that are set (`filter`, `clip-path`, ...).
    effects: Option<Vec<(Atom, &'v Value)>>,
    /// The decoration properties that are set (`box-shadow`, `outline-width`, ...).
    deco: Option<Vec<(Atom, &'v Value)>>,
    /// `text-shadow`, when the node or the sheet sets it.
    text_shadow: Option<&'v Value>,
    /// `border-radius` as a percentage (of each side of the box).
    radius: Option<crate::effects::Len>,
    /// See `StyleBase::own`.
    own: &'v [Atom],
    /// `scroll-padding-inline-start`, `-end`, `scroll-margin-inline-start`,
    /// `-end` (px), where set (nearly never).
    scroll_logical: Option<Box<[Option<f32>; 4]>>,
    /// `overflow-x` and `overflow-y`, where set after `overflow`.
    overflow: (Option<L::Overflow>, Option<L::Overflow>),
    /// The overflow kinds of `overflow`, `overflow-x` and `overflow-y` (see `overflow_kind`).
    overflow_kinds: (Option<u8>, Option<u8>, Option<u8>),
    clip_margin: Option<&'v Value>,
    /// A column gap was declared (else it is 1em between columns).
    gap_set: bool,
    /// A row gap was declared (else a subgrid uses its parent's).
    row_gap_set: bool,
    /// `column-rule-width` (default 3), `-style` (default `none`: no
    /// line), `-color` (default: the text color).
    rule: (Option<f32>, Option<Line>, Option<u32>),
    /// `grid-row-start`, `grid-row-end`, `grid-column-start` and
    /// `grid-column-end`, where set: they win over `grid-row` and
    /// `grid-column`.
    lines: [Option<L::GridLine>; 4],
    /// The anchor positioning values, where one is set (nearly never).
    anchor: Option<Box<AnchorLate<'v>>>,
}

/// The anchor positioning values of a style while it is made. Some of
/// them depend on the direction, which is known at the end.
#[derive(Default)]
struct AnchorLate<'v> {
    style: AnchorStyle,
    /// `inset-inline-start` and `-end` with anchor functions.
    inset_inline: [Option<Arc<AnchorExpr>>; 2],
    /// `margin-inline-start` and `-end` with `anchor-size()`.
    margin_inline: [Option<Arc<AnchorExpr>>; 2],
    /// `position-area` and `position-try-fallbacks`, as written.
    area: Option<&'v str>,
    tries: Option<&'v str>,
}

/// Note a length that may hold anchor functions, for the slot `slot` of
/// the anchor values (a later value without them clears the slot).
fn anchored<'v>(late: &mut Late<'v>, value: &Value, env: &LenEnv, slot: for<'a> fn(&'a mut AnchorLate<'v>) -> &'a mut Option<Arc<AnchorExpr>>) {
    let e = match value {
        Value::Length(l) => crate::math::anchor_expr(l, env),
        _ => None,
    };
    if e.is_some() || late.anchor.is_some() {
        *slot(late.anchor.get_or_insert_default()) = e.map(Arc::new);
    }
}

/// The logical properties of the box, where set. A logical value and a
/// physical one of the same side (`padding-block-start` and `padding-top`
/// in horizontal-tb) are one group: the later one in the cascade wins
/// (CSS Logical 1, section 4). The side is known only at the end, so each
/// value keeps its place in the cascade (`Late::seq`), and the physical
/// values set after a logical one keep theirs.
#[derive(Default)]
struct Logical {
    /// margin, padding, inset: inline start, inline end, block start,
    /// block end, with the place in the cascade.
    sides: [[Option<(L::Dimension, u32)>; 4]; 3],
    /// inline-size, block-size, min-inline-size, min-block-size,
    /// max-inline-size, max-block-size.
    sizes: [Option<(L::Dimension, u32)>; 6],
    /// The place of the last physical value of margin, padding, inset by
    /// side (top, right, bottom, left), when it came after a logical value.
    physical: [[u32; 4]; 3],
    /// The same for width, height, min-width, min-height, max-width,
    /// max-height.
    physical_sizes: [u32; 6],
}

impl Logical {
    /// Note a logical value at place `seq`.
    fn set(&mut self, name: Atom, d: L::Dimension, seq: u32) {
        let v = Some((d, seq));
        match name {
            a::MARGIN_INLINE_START => self.sides[0][0] = v,
            a::MARGIN_INLINE_END => self.sides[0][1] = v,
            a::MARGIN_BLOCK_START => self.sides[0][2] = v,
            a::MARGIN_BLOCK_END => self.sides[0][3] = v,
            a::PADDING_INLINE_START => self.sides[1][0] = v,
            a::PADDING_INLINE_END => self.sides[1][1] = v,
            a::PADDING_BLOCK_START => self.sides[1][2] = v,
            a::PADDING_BLOCK_END => self.sides[1][3] = v,
            a::INSET_INLINE_START => self.sides[2][0] = v,
            a::INSET_INLINE_END => self.sides[2][1] = v,
            a::INSET_BLOCK_START => self.sides[2][2] = v,
            a::INSET_BLOCK_END => self.sides[2][3] = v,
            a::INLINE_SIZE => self.sizes[0] = v,
            a::BLOCK_SIZE => self.sizes[1] = v,
            a::MIN_INLINE_SIZE => self.sizes[2] = v,
            a::MIN_BLOCK_SIZE => self.sizes[3] = v,
            a::MAX_INLINE_SIZE => self.sizes[4] = v,
            _ => self.sizes[5] = v,
        }
    }

    /// Note a physical value at place `seq`, when `name` is one of a
    /// logical group.
    fn physical(&mut self, name: Atom, seq: u32) {
        // (k: margin, padding, inset or the sizes; j: the side or the size, 4: all sides)
        let (k, j) = match name {
            a::MARGIN => (0, 4),
            a::MARGIN_TOP => (0, 0),
            a::MARGIN_RIGHT => (0, 1),
            a::MARGIN_BOTTOM => (0, 2),
            a::MARGIN_LEFT => (0, 3),
            a::PADDING => (1, 4),
            a::PADDING_TOP => (1, 0),
            a::PADDING_RIGHT => (1, 1),
            a::PADDING_BOTTOM => (1, 2),
            a::PADDING_LEFT => (1, 3),
            a::TOP => (2, 0),
            a::RIGHT => (2, 1),
            a::BOTTOM => (2, 2),
            a::LEFT => (2, 3),
            a::WIDTH => (3, 0),
            a::HEIGHT => (3, 1),
            a::MIN_WIDTH => (3, 2),
            a::MIN_HEIGHT => (3, 3),
            a::MAX_WIDTH => (3, 4),
            a::MAX_HEIGHT => (3, 5),
            _ => return,
        };
        match (k, j) {
            (3, j) => self.physical_sizes[j] = seq,
            (k, 4) => self.physical[k] = [seq; 4],
            (k, j) => self.physical[k][j] = seq,
        }
    }

    /// Put the values on the physical sides `sides` names (see
    /// [`TextStyle::logical_sides`]); `vertical`: the inline size is the
    /// height. A physical value set later keeps its side.
    fn apply(&self, s: &mut L::Style, sides: [usize; 4], vertical: bool) {
        for (k, edges) in [&mut s.margin, &mut s.padding, &mut s.inset].into_iter().enumerate() {
            for (j, v) in self.sides[k].iter().enumerate() {
                let Some((d, seq)) = *v else { continue };
                let side = sides[j];
                if self.physical[k][side] > seq {
                    continue;
                }
                // (padding has no auto)
                let d = if k == 1 { no_auto(d) } else { d };
                match side {
                    0 => edges.top = d,
                    1 => edges.right = d,
                    2 => edges.bottom = d,
                    _ => edges.left = d,
                }
            }
        }
        for (j, v) in self.sizes.iter().enumerate() {
            let Some((d, seq)) = *v else { continue };
            // (even: an inline size, which is the width in horizontal-tb)
            let width = (j % 2 == 0) != vertical;
            if self.physical_sizes[j / 2 * 2 + !width as usize] > seq {
                continue;
            }
            let size = match j / 2 {
                0 => &mut s.size,
                1 => &mut s.min_size,
                _ => &mut s.max_size,
            };
            if width {
                size.width = d;
            } else {
                size.height = d;
            }
        }
    }
}

/// `anchor-center` in `justify-self` (bit 1) or `align-self` (bit 2).
fn anchor_center(late: &mut Late, bit: u8, on: bool) {
    if on || late.anchor.is_some() {
        let a = &mut late.anchor.get_or_insert_default().style;
        a.center = if on { a.center | bit } else { a.center & !bit };
    }
}

/// A style with nothing declared.
fn blank(text: TextStyle) -> ComputedStyle {
    let paint = PaintStyle { background: 0, gradient_to: 0, border_width: 0.0, border_color: 0, border_current: false, border_radius: 0.0, opacity: 1.0, clip: false, window_material: rf_util::Material::None, deco: None, transform: None, effects: None, object: None };
    ComputedStyle { layout: L::Style::default(), paint, text, vertical_align: VerticalAlign::Baseline, scroll: ScrollStyle::default(), z_index: None, sticky: false, inline: false, list_item: false, contents_box: false, items: false, inline_box: false, block: false, positioned: false, column_rule: None, content_visibility: ContentVisibility::Visible, anchor: None }
}

/// The alignment of a `safe-*` or `unsafe-*` value of `align-self` or
/// `justify-self`, and its bits (`rf_layout::Style::SAFE`, `UNSAFE`).
fn safety_of(x: Atom) -> (Atom, u8) {
    match x {
        x if x == a::SAFE_FLEX_START => (a::FLEX_START, L::Style::SAFE),
        x if x == a::SAFE_FLEX_END => (a::FLEX_END, L::Style::SAFE),
        x if x == a::SAFE_CENTER => (a::CENTER, L::Style::SAFE),
        x if x == a::UNSAFE_FLEX_START => (a::FLEX_START, L::Style::UNSAFE),
        x if x == a::UNSAFE_FLEX_END => (a::FLEX_END, L::Style::UNSAFE),
        x if x == a::UNSAFE_CENTER => (a::CENTER, L::Style::UNSAFE),
        x => (x, 0),
    }
}

/// Apply one declared value (already of the property's kind) to a style.
/// Properties that are not style properties do nothing.
/// Apply one value. False when `name` is no style property (it changes nothing).
fn apply<'v>(ctx: &Context, cs: &mut ComputedStyle, late: &mut Late<'v>, env: &LenEnv, name: Atom, value: &'v Value) -> bool {
    // (a logical value was set before: a physical one of its side may win)
    if let Some(l) = &mut late.logical {
        l.physical(name, late.seq);
    }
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
        x if x == a::SELF_START => L::AlignSelf::SelfStart,
        x if x == a::SELF_END => L::AlignSelf::SelfEnd,
        x if x == a::LEFT => L::AlignSelf::Left,
        x if x == a::RIGHT => L::AlignSelf::Right,
        x if x == a::LAST_BASELINE => L::AlignSelf::LastBaseline,
        _ => L::AlignSelf::Auto,
    };
    match name {
        a::DISPLAY => {
            let x = atom(v());
            cs.inline = x == a::INLINE;
            cs.list_item = x == a::LIST_ITEM;
            cs.contents_box = x == a::CONTENTS_BOX;
            cs.items = x == a::FLEX || x == a::INLINE_FLEX || x == a::GRID || x == a::INLINE_GRID;
            cs.inline_box = x == a::INLINE_BLOCK || x == a::INLINE_FLEX || x == a::INLINE_GRID || x == a::INLINE_TABLE;
            cs.block = x == a::BLOCK || x == a::FLOW_ROOT || x == a::LIST_ITEM || x == a::TABLE;
            let s = &mut cs.layout;
            // (no table layout: `table` on one element is the box of a
            // table with one cell, a flow root as wide as its content in a
            // block, CSS 2 17.5.2; `inline-table` is that box in a line)
            s.flow_root = x == a::FLOW_ROOT || x == a::TABLE || x == a::INLINE_TABLE;
            s.fit_in_block = x == a::TABLE;
            s.inline_level = cs.inline_box;
            s.display = match x {
                x if x == a::NONE => L::Display::None,
                // inline flow is the text node's job; inside, these are blocks
                x if x == a::BLOCK || x == a::INLINE || x == a::INLINE_BLOCK || x == a::FLOW_ROOT || x == a::LIST_ITEM || x == a::TABLE || x == a::INLINE_TABLE => L::Display::Block,
                x if x == a::GRID || x == a::INLINE_GRID => L::Display::Grid,
                x if x == a::CONTENTS || x == a::CONTENTS_BOX => L::Display::Contents,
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
            cs.positioned = x != a::STATIC;
        }
        a::Z_INDEX => cs.z_index = text().trim().parse().ok().or_else(|| crate::types::math_number(text()).map(|n| n.round() as i32)),
        a::VISIBILITY => cs.text.hidden = atom(v()) != a::VISIBLE,
        a::TOP => {
            s.inset.top = len(value, env);
            anchored(late, value, env, |a| &mut a.style.inset[0]);
        }
        a::RIGHT => {
            s.inset.right = len(value, env);
            anchored(late, value, env, |a| &mut a.style.inset[1]);
        }
        a::BOTTOM => {
            s.inset.bottom = len(value, env);
            anchored(late, value, env, |a| &mut a.style.inset[2]);
        }
        a::LEFT => {
            s.inset.left = len(value, env);
            anchored(late, value, env, |a| &mut a.style.inset[3]);
        }
        a::WIDTH => {
            s.size.width = len(value, env);
            anchored(late, value, env, |a| &mut a.style.size[0]);
        }
        a::HEIGHT => {
            s.size.height = len(value, env);
            anchored(late, value, env, |a| &mut a.style.size[1]);
        }
        a::MIN_WIDTH => {
            s.min_size.width = len(value, env);
            anchored(late, value, env, |a| &mut a.style.size[2]);
        }
        a::MIN_HEIGHT => {
            s.min_size.height = len(value, env);
            anchored(late, value, env, |a| &mut a.style.size[3]);
        }
        a::MAX_WIDTH => {
            s.max_size.width = len(value, env);
            anchored(late, value, env, |a| &mut a.style.size[4]);
        }
        a::MAX_HEIGHT => {
            s.max_size.height = len(value, env);
            anchored(late, value, env, |a| &mut a.style.size[5]);
        }
        a::ANCHOR_NAME | a::ANCHOR_SCOPE => {
            let names = anchoring::parse_names(text(), name == a::ANCHOR_SCOPE).unwrap_or_default();
            if !names.is_empty() || late.anchor.is_some() {
                let a = &mut late.anchor.get_or_insert_default().style;
                if name == a::ANCHOR_NAME {
                    a.names = names;
                } else {
                    a.scope = names;
                }
            }
        }
        a::POSITION_ANCHOR => {
            let p = PositionAnchor::parse(text()).unwrap_or_default();
            if p != PositionAnchor::Auto || late.anchor.is_some() {
                late.anchor.get_or_insert_default().style.default = p;
            }
        }
        a::POSITION_AREA | a::POSITION_TRY_FALLBACKS => {
            let t = value.as_str().filter(|t| !t.trim().eq_ignore_ascii_case("none"));
            if t.is_some() || late.anchor.is_some() {
                let a = late.anchor.get_or_insert_default();
                if name == a::POSITION_AREA {
                    a.area = t;
                } else {
                    a.tries = t;
                }
            }
        }
        a::POSITION_TRY_ORDER => {
            let order = match atom(v()) {
                a::MOST_WIDTH | a::MOST_INLINE_SIZE => TryOrder::MostWidth,
                a::MOST_HEIGHT | a::MOST_BLOCK_SIZE => TryOrder::MostHeight,
                _ => TryOrder::Normal,
            };
            if order != TryOrder::Normal || late.anchor.is_some() {
                late.anchor.get_or_insert_default().style.order = order;
            }
        }
        a::POSITION_VISIBILITY => {
            let bits = anchoring::parse_visibility(text()).unwrap_or(0);
            if bits != 0 || late.anchor.is_some() {
                late.anchor.get_or_insert_default().style.visibility = bits;
            }
        }
        a::FLEX_GROW => s.flex_grow = f(v(), 0.0),
        a::FLEX_SHRINK => s.flex_shrink = f(v(), 1.0),
        a::FLEX_BASIS => s.flex_basis = len(value, env),
        a::MARGIN => s.margin = px(edges(v())),
        a::PADDING => s.padding = px(edges(v())),
        a::MARGIN_TOP => {
            s.margin.top = len(value, env);
            anchored(late, value, env, |a| &mut a.style.margin[0]);
        }
        a::MARGIN_RIGHT => {
            s.margin.right = len(value, env);
            anchored(late, value, env, |a| &mut a.style.margin[1]);
        }
        a::MARGIN_BOTTOM => {
            s.margin.bottom = len(value, env);
            anchored(late, value, env, |a| &mut a.style.margin[2]);
        }
        a::MARGIN_LEFT => {
            s.margin.left = len(value, env);
            anchored(late, value, env, |a| &mut a.style.margin[3]);
        }
        // (padding has no auto)
        a::PADDING_TOP => s.padding.top = no_auto(len(value, env)),
        a::PADDING_RIGHT => s.padding.right = no_auto(len(value, env)),
        a::PADDING_BOTTOM => s.padding.bottom = no_auto(len(value, env)),
        a::PADDING_LEFT => s.padding.left = no_auto(len(value, env)),
        a::ROW_GAP => {
            let gap = num(value, env).unwrap_or(0.0);
            // (negative: `normal`)
            late.row_gap_set = gap >= 0.0;
            s.gap.height = gap.max(0.0);
        }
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
        a::BREAK_BEFORE | a::BREAK_AFTER => {
            let b = match atom(v()) {
                a::COLUMN | a::ALWAYS | a::ALL => L::Break::Column,
                a::AVOID | a::AVOID_COLUMN | a::AVOID_PAGE => L::Break::Avoid,
                _ => L::Break::Auto,
            };
            if name == a::BREAK_BEFORE {
                s.break_before = b;
            } else {
                s.break_after = b;
            }
        }
        // (`container-type` and `contain` each have their own bits of
        // `contain`, so one does not undo the other)
        a::CONTAINER_TYPE => {
            s.contain = s.contain & !(0x03 | CONTAIN_QUERY)
                | match atom(v()) {
                    a::INLINE_SIZE => 0x01 | CONTAIN_QUERY,
                    a::SIZE => 0x03 | CONTAIN_QUERY,
                    // (a query container with no size bits: scroll-state)
                    a::SCROLL_STATE => CONTAIN_QUERY,
                    _ => 0,
                }
        }
        a::CONTAIN => s.contain = s.contain & !(0x30 | L::Style::CONTAIN_LAYOUT | CONTAIN_PAINT) | contain_bits(text()),
        a::CONTAIN_INTRINSIC_SIZE => {
            let (size, auto) = contain_intrinsic_size(text(), env);
            s.contain_size = size;
            s.contain = s.contain & !CONTAIN_REMEMBER | if auto { CONTAIN_REMEMBER } else { 0 };
        }
        a::CONTENT_VISIBILITY => {
            cs.content_visibility = match atom(v()) {
                a::AUTO => ContentVisibility::Auto,
                a::HIDDEN => ContentVisibility::Hidden,
                _ => ContentVisibility::Visible,
            }
        }
        a::COLUMN_RULE_WIDTH => late.rule.0 = num(value, env),
        a::COLUMN_RULE_STYLE => late.rule.1 = ctx.atom_name(atom(v())).and_then(|n| Line::parse(&n)),
        a::COLUMN_RULE_COLOR => late.rule.2 = Some(color(value, current)),
        a::MARGIN_INLINE_START
        | a::MARGIN_INLINE_END
        | a::MARGIN_BLOCK_START
        | a::MARGIN_BLOCK_END
        | a::PADDING_INLINE_START
        | a::PADDING_INLINE_END
        | a::PADDING_BLOCK_START
        | a::PADDING_BLOCK_END
        | a::INSET_INLINE_START
        | a::INSET_INLINE_END
        | a::INSET_BLOCK_START
        | a::INSET_BLOCK_END
        | a::INLINE_SIZE
        | a::BLOCK_SIZE
        | a::MIN_INLINE_SIZE
        | a::MIN_BLOCK_SIZE
        | a::MAX_INLINE_SIZE
        | a::MAX_BLOCK_SIZE => late.logical.get_or_insert_default().set(name, len(value, env), late.seq),
        a::WRITING_MODE => {
            let m = match atom(v()) {
                a::VERTICAL_RL => 1,
                a::VERTICAL_LR => 2,
                a::SIDEWAYS_RL => 3,
                a::SIDEWAYS_LR => 4,
                _ => 0,
            };
            cs.text.bits = cs.text.bits & !TextStyle::WRITING | m << TextStyle::WRITING_SHIFT;
        }
        a::TEXT_ORIENTATION => {
            let o = match atom(v()) {
                a::UPRIGHT => 1,
                a::SIDEWAYS => 2,
                _ => 0,
            };
            cs.text.bits = cs.text.bits & !TextStyle::ORIENTATION | o << TextStyle::ORIENTATION_SHIFT;
        }
        a::BORDER_WIDTH => {
            let bw = num(value, env).unwrap_or(0.0).max(0.0);
            s.border = L::Edges::all(bw);
            cs.paint.border_width = bw;
        }
        a::GAP => {
            let gap = num(value, env).unwrap_or(0.0);
            late.gap_set = gap >= 0.0;
            late.row_gap_set = gap >= 0.0;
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
                x if x == a::FLEX_START => L::JustifyContent::FlexStart,
                _ => L::JustifyContent::Normal,
            }
        }
        a::ALIGN_ITEMS => s.align_items = items(atom(v())),
        a::ALIGN_SELF => {
            let (x, safety) = safety_of(atom(v()));
            s.align_self = own(x);
            s.self_safety = (s.self_safety & 3) | safety << 2;
            anchor_center(late, 2, x == a::ANCHOR_CENTER);
        }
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
        a::GRID_TEMPLATE_COLUMNS | a::GRID_TEMPLATE_ROWS => {
            let k = (name == a::GRID_TEMPLATE_ROWS) as usize;
            let prop = if k == 0 { "grid-template-columns" } else { "grid-template-rows" };
            let list = L::parse_track_list_with(text(), &|t| track_len(t, env)).unwrap_or_else(|e| {
                late.space_warnings.push(format!("{prop}: {e}"));
                L::TrackList::default()
            });
            late.space_warnings.extend(list.problems.iter().map(|e| format!("{prop}: {e}")));
            let g = s.grid_mut();
            if k == 0 { g.columns = list.tracks } else { g.rows = list.tracks }
            if !list.names.is_empty() || list.auto.is_some() || list.subgrid || g.extra.is_some() {
                let e = g.extra_mut();
                e.names[k] = list.names;
                e.auto[k] = list.auto;
                let bit = 1 << k;
                e.subgrid = e.subgrid & !bit | if list.subgrid { bit } else { 0 };
            }
        }
        a::GRID_TEMPLATE_AREAS => match L::parse_areas(text()) {
            Ok(areas) => {
                let g = s.grid_mut();
                if !areas.areas.is_empty() || g.extra.is_some() {
                    g.extra_mut().areas = areas;
                }
            }
            Err(e) => late.space_warnings.push(e),
        },
        a::GRID_AUTO_COLUMNS | a::GRID_AUTO_ROWS => {
            let size = L::parse_track_with(text(), &|t| track_len(t, env)).unwrap_or_else(|e| {
                late.space_warnings.push(format!("{}: {e}", if name == a::GRID_AUTO_COLUMNS { "grid-auto-columns" } else { "grid-auto-rows" }));
                L::TrackSize::Auto
            });
            if name == a::GRID_AUTO_COLUMNS { s.grid_mut().auto_columns = size } else { s.grid_mut().auto_rows = size }
        }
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
        a::GRID_COLUMN | a::GRID_ROW => {
            let p = L::parse_placement(&crate::types::whole_numbers(text())).unwrap_or_else(|e| {
                late.space_warnings.push(format!("{}: {e}", if name == a::GRID_COLUMN { "grid-column" } else { "grid-row" }));
                L::GridPlacement::AUTO
            });
            if name == a::GRID_COLUMN { s.grid_column = p } else { s.grid_row = p }
        }
        a::GRID_ROW_START | a::GRID_ROW_END | a::GRID_COLUMN_START | a::GRID_COLUMN_END if !text().trim().is_empty() => {
            let k = [a::GRID_ROW_START, a::GRID_ROW_END, a::GRID_COLUMN_START, a::GRID_COLUMN_END].iter().position(|x| *x == name).unwrap_or(0);
            // (one line: a placement without a `/`)
            let line = L::parse_placement(&crate::types::whole_numbers(text())).ok().filter(|_| !text().contains('/')).map(|p| p.start);
            late.lines[k] = Some(line.unwrap_or(L::GridLine::Auto));
        }
        a::JUSTIFY_SELF => {
            let (x, safety) = safety_of(atom(v()));
            s.justify_self = own(x);
            s.self_safety = (s.self_safety & !3) | safety;
            anchor_center(late, 1, x == a::ANCHOR_CENTER);
        }
        a::OVERFLOW => {
            s.overflow = overflow(atom(v()));
            late.overflow = (None, None);
            late.overflow_kinds = (Some(overflow_kind(atom(v()))), None, None);
        }
        a::OVERFLOW_X => {
            late.overflow.0 = Some(overflow(atom(v())));
            late.overflow_kinds.1 = Some(overflow_kind(atom(v())));
        }
        a::OVERFLOW_Y => {
            late.overflow.1 = Some(overflow(atom(v())));
            late.overflow_kinds.2 = Some(overflow_kind(atom(v())));
        }
        a::OVERFLOW_CLIP_MARGIN => late.clip_margin = Some(value),
        a::FIELD_SIZING => cs.text.set_bits(TextStyle::FIELD_CONTENT, if atom(v()) == a::CONTENT { TextStyle::FIELD_CONTENT } else { 0 }),
        a::INTERPOLATE_SIZE => {}
        a::BOX_DECORATION_BREAK => cs.text.set_bits(TextStyle::DECORATION_CLONE, if atom(v()) == a::CLONE { TextStyle::DECORATION_CLONE } else { 0 }),
        a::TRANSFORM => late.transform = Some(value),
        a::OBJECT_FIT | a::OBJECT_POSITION => object_property(cs, late, name, value),
        a::IMAGE_RENDERING => {
            let near = matches!(value, Value::Atom(x) if *x == a::PIXELATED || *x == a::CRISP_EDGES);
            cs.text.set_bits(TextStyle::PIXELATED, if near { TextStyle::PIXELATED } else { 0 });
        }
        a::TRANSFORM_ORIGIN => late.origin = Some(value),
        a::PERSPECTIVE | a::PERSPECTIVE_ORIGIN | a::TRANSFORM_STYLE | a::BACKFACE_VISIBILITY | a::TRANSLATE | a::ROTATE | a::SCALE | a::TRANSFORM_BOX => space_property(late, name, value),
        a::OFFSET_PATH | a::OFFSET_DISTANCE | a::OFFSET_ROTATE | a::OFFSET_ANCHOR | a::OFFSET_POSITION => space_property(late, name, value),
        // effects: text values, read in `finish` (nearly never set)
        name if is_effect(name) => {
            if late.own.contains(&name) {
                return true;
            }
            let set = match value {
                Value::String(text) => !text.is_empty(),
                // (`normal` blend, `auto` isolation, `none` material: the defaults)
                Value::Atom(x) => *x != a::NORMAL && *x != a::AUTO && *x != a::NONE,
                _ => false,
            };
            if set || late.effects.is_some() {
                let e = late.effects.get_or_insert_default();
                // (a later value that is empty takes an earlier one back)
                e.retain(|(n, _)| *n != name);
                if set {
                    e.push((name, value));
                }
            }
        }
        // decorations: read in `finish` (nearly never set)
        name if is_deco(name) => {
            let set = match value {
                Value::String(text) => !text.is_empty(),
                Value::Atom(x) => match name {
                    a::OUTLINE_STYLE => *x != a::NONE,
                    a::BORDER_STYLE => *x != a::SOLID,
                    _ => *x != a::AUTO,
                },
                Value::Length(l) => l.unit != LengthUnit::Auto,
                Value::Float(x) => *x != 0.0,
                Value::Color(c) => *c != 0,
                _ => false,
            };
            if set || late.deco.is_some() {
                let d = late.deco.get_or_insert_default();
                d.retain(|(n, _)| *n != name);
                if set {
                    d.push((name, value));
                }
            }
        }
        a::TEXT_SHADOW => late.text_shadow = Some(value),
        a::BACKGROUND_COLOR => cs.paint.background = color(value, current),
        a::BACKGROUND_GRADIENT_TO => {
            cs.paint.gradient_to = match color(value, current) {
                // a transparent end is still a gradient (0 is none)
                0 if matches!(value, Value::Color(_) | Value::String(_) | Value::Atom(a::CURRENTCOLOR)) => GRADIENT_TO_CLEAR,
                c => c,
            }
        }
        a::BORDER_COLOR => {
            cs.paint.border_color = color(value, current);
            late.border_current = false;
        }
        a::BORDER_RADIUS => match value {
            // a percentage of the box: a radius per corner, worked out when the size is known
            Value::Length(l) if matches!(l.unit, LengthUnit::Percent | LengthUnit::Calc) => {
                cs.paint.border_radius = 0.0;
                let (percent, px) = dimension(*l).linear().unwrap_or((0.0, 0.0));
                late.radius = Some(crate::effects::Len { px, percent, expr: 0 });
            }
            _ => {
                cs.paint.border_radius = num(value, env).unwrap_or(0.0).max(0.0);
                late.radius = None;
            }
        },
        a::OPACITY => cs.paint.opacity = num_or_percent(value, env, 1.0).unwrap_or(1.0).clamp(0.0, 1.0),
        a::WINDOW_MATERIAL => cs.paint.window_material = window_material(value),
        // (`currentColor` here is the parent's color: the value so far)
        a::COLOR => cs.text.color = color(value, current),
        // (`em` and a percentage are of the parent's font size: `env.em` here)
        a::FONT_SIZE => {
            if let Some(size) = num_or_percent(value, env, env.em) {
                cs.text.font_size = size.max(1.0);
            }
        }
        a::FONT_WEIGHT => cs.text.weight = match value {
            Value::Int(n) => (*n).clamp(1, 1000) as u16,
            _ => font_weight(atom(v())),
        },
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
            // `normal` is the number -1 (see `coerce_prop`)
            if let Some(h) = h {
                cs.text.line_height = if h == -1.0 { TextStyle::LINE_HEIGHT_NORMAL } else { h.max(0.1) };
            }
        }
        a::TEXT_ALIGN => {
            cs.text.align = match atom(v()) {
                x if x == a::CENTER => TextAlign::Center,
                x if x == a::END => TextAlign::End,
                x if x == a::LEFT => TextAlign::Left,
                x if x == a::RIGHT => TextAlign::Right,
                x if x == a::JUSTIFY => TextAlign::Justify,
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
        // (the shorthand of white-space-collapse and text-wrap-mode, set
        // as a property of its own)
        a::WHITE_SPACE => {
            let x = atom(v());
            cs.text.nowrap = matches!(x, a::NOWRAP | a::PRE);
            cs.text.set_bits(TextStyle::BREAK_SPACES, if x == a::BREAK_SPACES { TextStyle::BREAK_SPACES } else { 0 });
            cs.text.set_bits(TextStyle::PRE_SPACES, if x == a::PRE { TextStyle::PRE_SPACES } else { 0 });
            keep_breaks(&mut cs.text, matches!(x, a::PRE | a::PRE_WRAP | a::PRE_LINE | a::BREAK_SPACES));
        }
        a::WHITE_SPACE_COLLAPSE => {
            let x = atom(v());
            cs.text.set_bits(TextStyle::BREAK_SPACES, if x == a::BREAK_SPACES { TextStyle::BREAK_SPACES } else { 0 });
            cs.text.set_bits(TextStyle::PRE_SPACES, if matches!(x, a::PRESERVE | a::PRESERVE_SPACES) { TextStyle::PRE_SPACES } else { 0 });
            keep_breaks(&mut cs.text, matches!(x, a::PRESERVE | a::PRESERVE_BREAKS | a::BREAK_SPACES));
        }
        a::TEXT_WRAP_MODE => cs.text.nowrap = atom(v()) == a::NOWRAP,
        a::TEXT_WRAP_STYLE => {
            let x = atom(v());
            set_wrap_style(cs, x == a::BALANCE, x == a::PRETTY);
        }
        a::TEXT_ALIGN_LAST => {
            let n = match atom(v()) {
                a::START => 1,
                a::END => 2,
                a::LEFT => 3,
                a::RIGHT => 4,
                a::CENTER => 5,
                a::JUSTIFY => 6,
                // (the value of the parent: what the text has now)
                a::MATCH_PARENT => return true,
                _ => 0,
            };
            set_text4(cs, TextRare::ALIGN_LAST, n << TextRare::ALIGN_LAST_SHIFT);
        }
        a::LINE_BREAK => {
            let n = match atom(v()) {
                a::LOOSE => 1,
                a::STRICT => 2,
                a::ANYWHERE => 3,
                _ => 0,
            };
            set_text4(cs, TextRare::LINE_BREAK, n << TextRare::LINE_BREAK_SHIFT);
        }
        a::TEXT_BOX_TRIM => {
            let n = match atom(v()) {
                a::TRIM_START => TextRare::TRIM_START,
                a::TRIM_END => TextRare::TRIM_END,
                a::TRIM_BOTH => TextRare::TRIM_START | TextRare::TRIM_END,
                _ => 0,
            };
            set_text4(cs, TextRare::TRIM_START | TextRare::TRIM_END, n);
        }
        a::TEXT_BOX_EDGE => match text_box_edge(text()) {
            Some(bits) => set_text4(cs, TextRare::EDGE_OVER | TextRare::EDGE_ALPHABETIC, bits),
            None => late.space_warnings.push(format!("text-box-edge: '{}' is not auto or one or two of text, cap, ex, alphabetic", text())),
        },
        a::HYPHENATE_CHARACTER => match hyphenate_character(text()) {
            Some(chars) => {
                if chars[0] != '\0' || cs.text.rare != 0 {
                    cs.text.set_rare(|r| r.hyphen = chars);
                }
            }
            None => late.space_warnings.push(format!("hyphenate-character: '{}' is not auto or a quoted text of one to four characters", text())),
        },
        // (inherited like a text property; empty: the language above)
        a::LANG => {
            let lang = text().trim();
            if !lang.is_empty() {
                let english = lang.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("en")) && lang.as_bytes().get(2).is_none_or(|b| *b == b'-');
                set_text4(cs, TextRare::LANG_OTHER, if english { 0 } else { TextRare::LANG_OTHER });
            }
            return !lang.is_empty();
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
        // (a percentage is of the font size, and stays one: a child with
        // another font size gets another thickness)
        a::TEXT_DECORATION_THICKNESS => {
            let (t, percent) = match value {
                Value::Length(Length { unit: LengthUnit::Percent, value, .. }) => (*value, true),
                v => (num(v, env).unwrap_or(0.0), false),
            };
            let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
            if t != 0.0 || cs.text.rare != 0 {
                cs.text.set_rare(|r| {
                    r.decoration_thickness = t;
                    r.more = (r.more & !TextRare::THICKNESS_PERCENT) | if percent && t != 0.0 { TextRare::THICKNESS_PERCENT } else { 0 };
                });
            }
        }
        a::TEXT_UNDERLINE_OFFSET => {
            let (o, percent) = match value {
                Value::Length(Length { unit: LengthUnit::Auto, .. }) => (None, false),
                Value::Length(Length { unit: LengthUnit::Percent, value, .. }) => (Some(*value), true),
                v => (num(v, env), false),
            };
            let o = o.filter(|v| v.is_finite());
            if o.is_some() || cs.text.rare != 0 {
                cs.text.set_rare(|r| {
                    r.underline_offset = o.unwrap_or(0.0);
                    let bits = match (o, percent) {
                        (None, _) => 0,
                        (Some(_), false) => TextRare::OFFSET,
                        (Some(_), true) => TextRare::OFFSET | TextRare::OFFSET_PERCENT,
                    };
                    r.more = (r.more & !(TextRare::OFFSET | TextRare::OFFSET_PERCENT)) | bits;
                });
            }
        }
        a::FILL
        | a::STROKE
        | a::STROKE_WIDTH
        | a::STROKE_LINECAP
        | a::STROKE_LINEJOIN
        | a::STROKE_MITERLIMIT
        | a::STROKE_DASHARRAY
        | a::STROKE_DASHOFFSET
        | a::STROKE_OPACITY
        | a::FILL_OPACITY
        | a::FILL_RULE
        | a::PAINT_ORDER => {
            let Some(prop) = ctx.atom_name(name) else { return false };
            // (the text as written: a number, a keyword or a color may come typed)
            let written = match value {
                Value::String(s) => s.to_string(),
                Value::Int(i) => i.to_string(),
                Value::Float(f) => f.to_string(),
                Value::Length(l) => l.to_string(),
                Value::Color(c) => format!("#{:06x}{:02x}", c & 0xff_ffff, c >> 24),
                Value::Atom(x) => ctx.atom_name(*x).map(|n| n.to_string()).unwrap_or_default(),
                _ => String::new(),
            };
            let mut p = crate::svg_paint::SvgPaint::of(cs.text.svg_paint());
            if !crate::color::with_current(current, || p.apply(&prop, &written, env)) {
                return false;
            }
            let h = p.handle();
            if h != 0 || cs.text.rare != 0 {
                cs.text.set_rare(|r| r.svg = h);
            }
        }
        a::TEXT_DECORATION_SKIP_INK => {
            let n = match atom(v()) {
                a::NONE => 1,
                a::ALL => 2,
                _ => 0,
            };
            cs.text.set_bits(TextStyle::SKIP_INK, n << TextStyle::SKIP_INK_SHIFT);
        }
        a::TEXT_UNDERLINE_POSITION => {
            let under = text().split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case("under"));
            cs.text.set_bits(TextStyle::UNDERLINE_UNDER, if under { TextStyle::UNDERLINE_UNDER } else { 0 });
        }
        // a number of spaces, or a length
        a::TAB_SIZE => {
            let size = match value {
                Value::Int(n) => Some((*n as f32, false)),
                Value::Float(n) => Some((*n as f32, false)),
                Value::Length(l) => l.resolve_px(env).map(|px| (px, true)),
                v => {
                    let t = v.as_str().unwrap_or_default().trim();
                    match t.parse::<f32>() {
                        Ok(n) => Some((n, false)),
                        Err(_) => Length::parse(t).and_then(|l| l.resolve_px(env)).map(|px| (px, true)),
                    }
                }
            };
            match size.filter(|(n, _)| n.is_finite() && *n >= 0.0) {
                Some((n, px)) => cs.text.set_tab_size(n, px),
                None => late.space_warnings.push(format!("tab-size: '{}' is not a number of 0 or more or a length", text())),
            }
        }
        a::FONT_VARIANT_CAPS => {
            let caps = match atom(v()) {
                a::SMALL_CAPS => 1,
                a::ALL_SMALL_CAPS => 2,
                a::PETITE_CAPS => 3,
                a::ALL_PETITE_CAPS => 4,
                a::UNICASE => 5,
                a::TITLING_CAPS => 6,
                _ => 0,
            };
            cs.text.set_bits(TextStyle::CAPS, caps << TextStyle::CAPS_SHIFT);
        }
        a::FONT_KERNING => cs.text.set_bits(TextStyle::NO_KERNING, if atom(v()) == a::NONE { TextStyle::NO_KERNING } else { 0 }),
        a::FONT_STRETCH => match rf_util::text::font_stretch(text()) {
            Some(p) => cs.text.set_stretch(p),
            None => late.space_warnings.push(format!("font-stretch: '{}' is not a keyword like condensed or a percentage", text())),
        },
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
        a::OVERFLOW_WRAP => {
            let wrap = atom(v());
            cs.text.set_bits(TextStyle::CUT_WORDS, if wrap == a::BREAK_WORD || wrap == a::ANYWHERE { TextStyle::CUT_WORDS } else { 0 });
            set_text4(cs, TextRare::WRAP_ANYWHERE, if wrap == a::ANYWHERE { TextRare::WRAP_ANYWHERE } else { 0 });
        }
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
        a::FONT_VARIATION_SETTINGS | a::FONT_FEATURE_SETTINGS => match parse_tag_settings(text()) {
            Some(list) => {
                let n = tag_list_number(list);
                if n != 0 || cs.text.rare != 0 {
                    if name == a::FONT_VARIATION_SETTINGS {
                        cs.text.set_rare(|r| r.variations = n);
                    } else {
                        cs.text.set_rare(|r| r.features = n);
                    }
                }
            }
            None => late.space_warnings.push(format!("{}: '{}' is not a list like '\"wght\" 650, \"wdth\" 80'", if name == a::FONT_VARIATION_SETTINGS { "font-variation-settings" } else { "font-feature-settings" }, text())),
        },
        a::PLACEHOLDER_COLOR | a::SELECTION_COLOR | a::SELECTION_BACKGROUND_COLOR => {
            let c = color(value, current);
            if c != 0 || cs.text.rare != 0 {
                cs.text.set_rare(|r| match name {
                    a::PLACEHOLDER_COLOR => r.placeholder_color = c,
                    a::SELECTION_COLOR => r.selection_color = c,
                    _ => r.selection_background = c,
                });
            }
        }
        a::COLOR_SCHEME => {
            let mut bits = 0;
            for word in text().split_ascii_whitespace() {
                bits |= match word {
                    "light" => TextRare::SCHEME_LIGHT,
                    "dark" => TextRare::SCHEME_DARK,
                    _ => 0,
                };
            }
            if bits != 0 || cs.text.rare != 0 {
                cs.text.set_rare(|r| r.flags = r.flags & !(TextRare::SCHEME_LIGHT | TextRare::SCHEME_DARK) | bits);
            }
        }
        a::ACCENT_COLOR => {
            let own = match text().trim() {
                t if t.eq_ignore_ascii_case("auto") || t.is_empty() => None,
                t if t.eq_ignore_ascii_case("currentcolor") => Some(current),
                t => crate::color::with_current(current, || crate::value::parse_color(t)),
            };
            if own.is_some() || cs.text.rare != 0 {
                cs.text.set_rare(|r| {
                    r.accent_color = own.unwrap_or(0);
                    r.flags = if own.is_some() { r.flags | TextRare::ACCENT } else { r.flags & !TextRare::ACCENT };
                });
            }
        }
        a::APPEARANCE => cs.text.set_bits(TextStyle::BARE, if atom(v()) == a::NONE { TextStyle::BARE } else { 0 }),
        // `auto` and `currentColor` follow the text color when the caret is drawn
        a::CARET_COLOR => {
            let own = match value {
                Value::Color(c) => Some(*c),
                _ => None,
            };
            if own.is_some() || cs.text.rare != 0 {
                cs.text.set_rare(|r| {
                    r.caret_color = own.unwrap_or(0);
                    r.flags = if own.is_some() { r.flags | TextRare::CARET } else { r.flags & !TextRare::CARET };
                });
            }
        }
        a::WORD_SPACING => {
            let px = num(value, env).filter(|v| v.is_finite()).unwrap_or(0.0);
            if px != 0.0 || cs.text.rare != 0 {
                cs.text.set_rare(|r| r.word_spacing = px);
            }
        }
        a::LINE_CLAMP => {
            let t = text().trim();
            let n = match t {
                "" | "none" => Some(0),
                _ => t.parse::<u16>().ok().or_else(|| crate::types::math_number(t).map(|n| n.round().clamp(0.0, u16::MAX as f64) as u16)).filter(|n| *n > 0),
            };
            match n {
                Some(n) => {
                    if n != 0 || cs.text.rare != 0 {
                        cs.text.set_rare(|r| r.line_clamp = n);
                    }
                }
                None => late.space_warnings.push(format!("line-clamp: '{t}' is not none or a whole number above 0")),
            }
        }
        // (text-wrap: the shorthand of text-wrap-mode and text-wrap-style,
        // set as a property of its own)
        a::TEXT_WRAP => {
            let x = atom(v());
            cs.text.nowrap = x == a::NOWRAP;
            set_wrap_style(cs, x == a::BALANCE, x == a::PRETTY);
        }
        a::FONT_VARIANT_EAST_ASIAN | a::FONT_VARIANT_ALTERNATES | a::FONT_VARIANT_POSITION => {
            let (mask, bits) = match name {
                a::FONT_VARIANT_EAST_ASIAN => (TextRare::EAST_ASIAN_BITS, east_asian_bits(text())),
                a::FONT_VARIANT_ALTERNATES => (TextRare::HIST, if text().split_ascii_whitespace().any(|w| w == "historical-forms") { TextRare::HIST } else { 0 }),
                _ => (TextRare::SUB | TextRare::SUPER, match atom(v()) {
                    a::SUB => TextRare::SUB,
                    a::SUPER => TextRare::SUPER,
                    _ => 0,
                }),
            };
            set_variants(cs, mask, bits);
        }
        a::FONT_SYNTHESIS_WEIGHT | a::FONT_SYNTHESIS_STYLE | a::FONT_SYNTHESIS_SMALL_CAPS | a::FONT_OPTICAL_SIZING => {
            let bit = match name {
                a::FONT_SYNTHESIS_WEIGHT => TextRare::NO_SYNTH_WEIGHT,
                a::FONT_SYNTHESIS_STYLE => TextRare::NO_SYNTH_STYLE,
                a::FONT_SYNTHESIS_SMALL_CAPS => TextRare::NO_SYNTH_CAPS,
                _ => TextRare::NO_OPTICAL_SIZE,
            };
            set_variants(cs, bit, if atom(v()) == a::NONE { bit } else { 0 });
        }
        a::HYPHENS | a::FONT_VARIANT_LIGATURES => {
            if name == a::HYPHENS {
                set_text4(cs, TextRare::HYPHENS_AUTO, if atom(v()) == a::AUTO { TextRare::HYPHENS_AUTO } else { 0 });
            } else {
                let mut bits = 0;
                for w in text().split_ascii_whitespace() {
                    bits |= match w {
                        "discretionary-ligatures" => TextRare::DLIG,
                        "historical-ligatures" => TextRare::HLIG,
                        "contextual" => TextRare::CALT,
                        _ => 0,
                    };
                }
                set_variants(cs, TextRare::LIGATURE_BITS, bits);
            }
            let (bit, on) = match name {
                a::HYPHENS => (TextRare::NO_HYPHENS, atom(v()) == a::NONE),
                _ => (TextRare::NO_LIGATURES, text().split_whitespace().any(|w| w == "none" || w == "no-common-ligatures")),
            };
            if on || (cs.text.rare != 0 && cs.text.rare().flags & bit != 0) {
                cs.text.set_rare(|r| r.flags = if on { r.flags | bit } else { r.flags & !bit });
            }
        }
        a::FONT_VARIANT_NUMERIC => {
            let on = text().split_ascii_whitespace().any(|w| w == "tabular-nums");
            cs.text.set_bits(TextStyle::TABULAR, if on { TextStyle::TABULAR } else { 0 });
            let mut bits = 0;
            for w in text().split_ascii_whitespace() {
                bits |= match w {
                    "lining-nums" => TextRare::LNUM,
                    "oldstyle-nums" => TextRare::ONUM,
                    "proportional-nums" => TextRare::PNUM,
                    "diagonal-fractions" => TextRare::FRAC,
                    "stacked-fractions" => TextRare::AFRC,
                    "ordinal" => TextRare::ORDN,
                    "slashed-zero" => TextRare::ZERO,
                    _ => 0,
                };
            }
            set_variants(cs, TextRare::NUMERIC_BITS, bits);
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
        a::OVERSCROLL_BEHAVIOR | a::OVERSCROLL_BEHAVIOR_X | a::OVERSCROLL_BEHAVIOR_Y => {
            let o = match atom(v()) {
                x if x == a::CONTAIN => Overscroll::Contain,
                x if x == a::NONE => Overscroll::None,
                _ => Overscroll::Auto,
            };
            match name {
                a::OVERSCROLL_BEHAVIOR_X => cs.scroll.overscroll[0] = o,
                a::OVERSCROLL_BEHAVIOR_Y => cs.scroll.overscroll[1] = o,
                _ => cs.scroll.overscroll = [o; 2],
            }
        }
        a::SCROLL_SNAP_STOP => cs.scroll.snap_stop = atom(v()) == a::ALWAYS,
        a::SCROLLBAR_WIDTH => {
            cs.scroll.bar_width = match atom(v()) {
                x if x == a::THIN => BarWidth::Thin,
                x if x == a::NONE => BarWidth::None,
                _ => BarWidth::Auto,
            }
        }
        a::SCROLLBAR_COLOR => {
            let t = text().trim();
            let colors = match t {
                "" | "auto" => None,
                _ => crate::color::with_current(current, || {
                    let mut parts = split_spaces(t).into_iter().map(crate::value::parse_color);
                    match (parts.next(), parts.next(), parts.next()) {
                        (Some(Some(thumb)), Some(Some(track)), None) => Some((thumb, track)),
                        _ => None,
                    }
                }),
            };
            if colors.is_none() && !matches!(t, "" | "auto") {
                late.space_warnings.push(format!("scrollbar-color: '{t}' is not auto or two colors (the thumb, then the track)"));
            }
            if colors.is_some() || cs.text.rare != 0 {
                cs.text.set_rare(|r| {
                    (r.scrollbar_thumb, r.scrollbar_track) = colors.unwrap_or((0, 0));
                    r.flags = if colors.is_some() { r.flags | TextRare::SCROLLBAR } else { r.flags & !TextRare::SCROLLBAR };
                });
            }
        }
        a::SCROLL_MARGIN => {
            let m = edges(v());
            cs.scroll.set_margin(m);
        }
        a::SCROLL_MARGIN_TOP | a::SCROLL_MARGIN_RIGHT | a::SCROLL_MARGIN_BOTTOM | a::SCROLL_MARGIN_LEFT => {
            let px = num(value, env).filter(|v| v.is_finite()).unwrap_or(0.0);
            let mut m = cs.scroll.margin();
            m[match name {
                a::SCROLL_MARGIN_TOP => 0,
                a::SCROLL_MARGIN_RIGHT => 1,
                a::SCROLL_MARGIN_BOTTOM => 2,
                _ => 3,
            }] = px;
            cs.scroll.set_margin(m);
        }
        a::SCROLL_PADDING_TOP | a::SCROLL_PADDING_RIGHT | a::SCROLL_PADDING_BOTTOM | a::SCROLL_PADDING_LEFT => {
            let px = num(value, env).filter(|v| v.is_finite()).unwrap_or(0.0).max(0.0);
            cs.scroll.padding[match name {
                a::SCROLL_PADDING_TOP => 0,
                a::SCROLL_PADDING_RIGHT => 1,
                a::SCROLL_PADDING_BOTTOM => 2,
                _ => 3,
            }] = px;
        }
        a::SCROLL_PADDING_INLINE_START | a::SCROLL_PADDING_INLINE_END | a::SCROLL_MARGIN_INLINE_START | a::SCROLL_MARGIN_INLINE_END => {
            // (auto: not set; the side is known when the direction is)
            let px = match len(value, env) {
                L::Dimension::Px(p) if p.is_finite() => Some(p),
                _ => None,
            };
            if px.is_some() || late.scroll_logical.is_some() {
                let l = late.scroll_logical.get_or_insert_default();
                l[match name {
                    a::SCROLL_PADDING_INLINE_START => 0,
                    a::SCROLL_PADDING_INLINE_END => 1,
                    a::SCROLL_MARGIN_INLINE_START => 2,
                    _ => 3,
                }] = px;
            }
        }
        // a value that cannot be read counts as none
        a::SCROLL_SNAP_TYPE => (cs.scroll.snap_x, cs.scroll.snap_y, cs.scroll.snap_mandatory) = ScrollStyle::parse_snap_type(text()).unwrap_or_default(),
        a::SCROLL_SNAP_ALIGN => cs.scroll.snap_align = ScrollStyle::parse_snap_align(text()).unwrap_or_default(),
        a::SCROLL_PADDING => cs.scroll.padding = edges(v()).map(|e| e.max(0.0)),
        a::SCROLL_DRAG => cs.scroll.mouse_drag = atom(v()) == a::MOUSE,
        a::SCROLLBAR_GUTTER => cs.scroll.gutter = Gutter::parse(text()).unwrap_or_default(),
        a::TOUCH_ACTION => cs.scroll.touch = TouchAction::parse(text()).unwrap_or_default(),
        _ => return false,
    }
    true
}

/// The anchor values of a style, with the logical sides made physical.
fn finish_anchor(late: AnchorLate, rtl: bool) -> Option<Arc<AnchorStyle>> {
    let mut a = late.style;
    let (start, end) = if rtl { (1, 3) } else { (3, 1) };
    for (side, e) in [(start, &late.inset_inline[0]), (end, &late.inset_inline[1])] {
        if e.is_some() {
            a.inset[side] = e.clone();
        }
    }
    for (side, e) in [(start, &late.margin_inline[0]), (end, &late.margin_inline[1])] {
        if e.is_some() {
            a.margin[side] = e.clone();
        }
    }
    a.area = late.area.and_then(|t| PositionArea::parse(t, rtl)).flatten();
    a.tries = late.tries.and_then(|t| TryOption::parse_list(t, rtl)).unwrap_or_default();
    (!a.is_default()).then(|| Arc::new(a))
}

/// What depends on several values: grid properties count on a grid only,
/// the box clips when it does not show its overflow, and the transform.
fn finish(cs: &mut ComputedStyle, mut late: Late, env: &LenEnv, parent: L::Writing, warnings: &mut Vec<String>) {
    warnings.append(&mut late.space_warnings);
    // (CSS: the border color is `currentColor` until a rule sets one)
    if late.border_current {
        cs.paint.border_color = cs.text.color;
    }
    cs.paint.border_current = late.border_current;
    // how far a span with this style is raised on its line (or whether it
    // hangs from the top of the line)
    cs.text.rise = cs.vertical_align.raise(cs.text.font_size, cs.text.line_px());
    if cs.vertical_align == VerticalAlign::Top {
        cs.text.set_rare(|r| r.text4 |= TextRare::LINE_TOP);
    }
    let s = &mut cs.layout;
    // the layout mirrors with the text direction, and the logical sides
    // become real ones
    // (sideways-lr: the text runs from the bottom up, so the turned
    // frame's inline axis runs backwards)
    s.rtl = cs.text.rtl != (cs.text.writing_mode() == 4);
    s.writing = cs.text.writing();
    let sides = cs.text.logical_sides();
    if let Some(logical) = &late.logical {
        logical.apply(s, sides, cs.text.vertical());
    }
    if let Some(a) = late.anchor.take() {
        cs.anchor = finish_anchor(*a, s.rtl);
        // (placed after the layout: see `rf_layout::Style::placed_later`)
        cs.layout.placed_later = cs.anchor.as_ref().is_some_and(|a| a.places());
    }
    let s = &mut cs.layout;
    if let Some(l) = &late.scroll_logical {
        // [start, end] become the physical sides
        let sides = [sides[0], sides[1]];
        for (i, side) in sides.into_iter().enumerate() {
            if let Some(px) = l[i] {
                cs.scroll.padding[side] = px.max(0.0);
            }
        }
        let mut m = cs.scroll.margin();
        for (i, side) in sides.into_iter().enumerate() {
            if let Some(px) = l[2 + i] {
                m[side] = px;
            }
        }
        cs.scroll.set_margin(m);
    }
    let lines = late.lines;
    for (side, line) in [&mut s.grid_row.start, &mut s.grid_row.end, &mut s.grid_column.start, &mut s.grid_column.end].into_iter().zip(lines) {
        if let Some(line) = line {
            *side = line;
        }
    }
    if s.display != L::Display::Grid {
        s.grid = None;
    } else if let Some(e) = s.grid.as_deref_mut().and_then(|g| g.extra.as_deref_mut())
        && e.subgrid != 0
    {
        // a subgrid uses its parent's gaps, unless it has its own
        e.own_gap = late.gap_set as u8 | (late.row_gap_set as u8) << 1;
    } else if s.grid.as_deref() == Some(&L::GridTemplate::DEFAULT) {
        // (all at their defaults: the same as none, so styles compare equal)
        s.grid = None;
    }
    // (the mode before one axis of its own: what the other axis has)
    let both = s.overflow;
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
    // what each axis does (CSS: visible or clip next to a scrolling axis
    // is auto or hidden)
    cs.scroll.axes = 0;
    cs.scroll.clip_margin = 0.0;
    if let (whole, kx, ky) = late.overflow_kinds
        && (whole.is_some() || kx.is_some() || ky.is_some())
    {
        let base = whole.unwrap_or(match both {
            L::Overflow::Visible => 0,
            L::Overflow::Hidden => 2,
            L::Overflow::Scroll => 3,
        });
        let (mut x, mut y) = (kx.unwrap_or(base), ky.unwrap_or(base));
        if (x <= 1) != (y <= 1) {
            let fix = |k: u8| match k {
                0 => 3,
                1 => 2,
                k => k,
            };
            (x, y) = (fix(x), fix(y));
        }
        s.overflow = match x.max(y) {
            0 => L::Overflow::Visible,
            3 => L::Overflow::Scroll,
            _ => L::Overflow::Hidden,
        };
        let sc = &mut cs.scroll;
        if s.overflow == L::Overflow::Scroll {
            sc.axes |= if x == 2 { ScrollStyle::FIXED_X } else { 0 } | if y == 2 { ScrollStyle::FIXED_Y } else { 0 };
        }
        if x == 1 && y == 1 {
            sc.axes |= ScrollStyle::CLIPPED;
        }
        let margin = late.clip_margin.and_then(Value::as_str).map_or(0.0, |v| clip_margin(v, s, env));
        // one axis clips, or a clip reaches out: the paint clips by itself
        if (x == 1 && y == 0) || (x == 0 && y == 1) || (x == 1 && y == 1 && margin > 0.0) {
            sc.axes |= if x == 1 { ScrollStyle::CLIP_X } else { 0 } | if y == 1 { ScrollStyle::CLIP_Y } else { 0 };
            sc.clip_margin = margin;
            s.overflow = if x == 1 && y == 1 { L::Overflow::Hidden } else { L::Overflow::Visible };
        }
    }
    // `content-visibility: auto` and `hidden` contain the layout and the paint
    let skips = cs.content_visibility != ContentVisibility::Visible;
    if skips {
        s.contain |= L::Style::CONTAIN_LAYOUT;
    }
    cs.paint.clip = (s.overflow != L::Overflow::Visible && cs.scroll.axes & (ScrollStyle::CLIP_X | ScrollStyle::CLIP_Y) == 0) || s.contain & CONTAIN_PAINT != 0 || skips;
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
        if let Some(line) = late.rule.1.filter(|l| *l != Line::None)
            && width > 0.0
        {
            cs.column_rule = Some(Box::new(ColumnRule { width, color: late.rule.2.unwrap_or(cs.text.color), line }));
        }
    }
    // nearly no node has a transform; the origin only matters with one
    let list: TransformList = parsed(late.transform.cloned(), TransformList::parse, warnings);
    let mut transform = late.space.map_or_else(NodeTransform::default, |s| *s);
    transform.list = list;
    if !transform.is_none() {
        transform.origin = transform_origin(late.origin.cloned(), warnings);
        cs.paint.transform = Some(Box::new(transform));
    }
    cs.paint.effects = late.effects.and_then(|set| effects(&set, warnings));
    if let Some(set) = late.deco {
        let set = if set.iter().any(|(n, _)| is_logical_border(*n)) { physical_borders(set, sides) } else { set };
        cs.paint.deco = deco(&set, env, warnings);
        fold_sides(&mut cs.paint);
        cs.sync_border();
    }
    // border-radius: 50%: the corners without a radius of their own
    if let Some(r) = late.radius {
        let d = cs.paint.deco_mut();
        for c in d.corners.iter_mut().filter(|c| c.is_none()) {
            *c = Some([r, r]);
        }
    }
    // the widths of the lines in whole device pixels (as the layout and the paint use them)
    if cs.snap_line_widths(env.scale) {
        env.used.set(env.used.get() | LenEnv::LINES);
    }
    if let Some(value) = late.text_shadow {
        match TextShadows::parse_env(value.as_str().unwrap_or_default(), cs.text.color, env) {
            Ok(shadows) => cs.text.shadows = shadows,
            Err(w) => warnings.push(w),
        }
    }
    // `display: contents`: the node has no box (`contents-box` keeps the
    // one around its children)
    if cs.layout.display == L::Display::Contents {
        no_box(cs);
    }
    // the styles the layout reads in a vertical writing mode
    cs.layout.orient(parent);
}

/// What `display: contents` leaves of a style: no padding, border,
/// margin, size, position or overflow (the layout gives the node the box
/// around its children), and, unless it is `contents-box`, nothing of a
/// box is drawn: no background, border, shadow, outline, opacity,
/// transform, effects or stacking.
#[cold]
fn no_box(cs: &mut ComputedStyle) {
    let s = &mut cs.layout;
    let zero = L::Edges::all(L::Dimension::Px(0.0));
    (s.margin, s.padding, s.border) = (zero, zero, L::Edges::all(0.0));
    s.size = L::Size { width: L::Dimension::Auto, height: L::Dimension::Auto };
    (s.min_size, s.max_size) = (s.size, s.size);
    (s.position, s.inset) = (L::Position::Relative, L::Edges::all(L::Dimension::Auto));
    (s.aspect_ratio, s.content_box, s.flow_root) = (None, false, false);
    s.overflow = L::Overflow::Visible;
    s.contain &= !L::Style::CONTAIN_LAYOUT;
    s.contain &= !(L::Style::CONTAIN_WIDTH | L::Style::CONTAIN_HEIGHT | CONTAIN_PAINT);
    cs.content_visibility = ContentVisibility::Visible;
    (cs.sticky, cs.paint.clip) = (false, false);
    if cs.contents_box {
        return;
    }
    let p = &mut cs.paint;
    (p.background, p.gradient_to, p.border_width, p.border_color, p.border_current, p.border_radius) = (0, 0, 0.0, 0, false, 0.0);
    (p.opacity, p.deco, p.transform, p.effects) = (1.0, None, None, None);
    cs.z_index = None;
}

/// CSS `font-weight` from its enum value: `normal`, `bold` or 100 to 900.
fn font_weight(x: Atom) -> u16 {
    match x {
        a::BOLD => 700,
        // the nine numbers follow each other in the atom table
        x if (a::_100.0..=a::_100.0 + 8).contains(&x.0) => 100 * (x.0 - a::_100.0 + 1) as u16,
        _ => 400,
    }
}

/// A border part that all four sides set to one value (the longhands that
/// a sheet's rule index made from `border-color: red`) is the part for all
/// sides again. Else the same style would look different (`border_color`
/// stays 0, and the node takes the slower path of decorated boxes) only
/// because some other rule of the sheet sets one side.
fn fold_sides(ps: &mut PaintStyle) {
    let Some(d) = ps.deco.as_mut() else { return };
    let same = |v: [Option<u32>; 4]| v[0].filter(|_| v.iter().all(|x| *x == v[0]));
    if let Some(c) = same(d.sides.map(|s| s.color)) {
        ps.border_color = c;
        ps.border_current = false;
        d.sides.iter_mut().for_each(|s| s.color = None);
    }
    if let Some(w) = same(d.sides.map(|s| s.width.map(f32::to_bits))) {
        ps.border_width = f32::from_bits(w);
        d.sides.iter_mut().for_each(|s| s.width = None);
    }
    let line = d.sides[0].line;
    if line.is_some() && d.sides.iter().all(|s| s.line == line) {
        d.line = line.unwrap_or_default();
        d.sides.iter_mut().for_each(|s| s.line = None);
    }
    if d.is_none() {
        ps.deco = None;
    }
}

/// The decorations from the property values that are set. A value that
/// cannot be read counts as not set and gives a warning.
#[cold]
fn deco(set: &[(Atom, &Value)], env: &LenEnv, warnings: &mut Vec<String>) -> Option<Box<BoxDeco>> {
    let mut d = BoxDeco::default();
    let text = |name: Atom| set.iter().find(|(n, _)| *n == name).and_then(|(_, v)| v.as_str()).unwrap_or_default();
    match crate::deco::parse_layers(text(a::BACKGROUND_IMAGE), text(a::BACKGROUND_SIZE), text(a::BACKGROUND_POSITION), text(a::BACKGROUND_REPEAT)) {
        Ok(layers) => d.layers = layers,
        Err(w) => warnings.push(w),
    }
    // where each layer is painted and measured from (comma lists that repeat)
    let boxes = |name: Atom, text_ok: bool, what: &str, warnings: &mut Vec<String>| match crate::deco::BgBox::parse_list(text(name), text_ok) {
        Some(l) => l,
        None => {
            warnings.push(format!("{what}: '{}' is not a list of border-box, padding-box, content-box{}", text(name), if text_ok { " or text" } else { "" }));
            Vec::new()
        }
    };
    let clips = boxes(a::BACKGROUND_CLIP, true, "background-clip", warnings);
    let origins = boxes(a::BACKGROUND_ORIGIN, false, "background-origin", warnings);
    for (i, l) in d.layers.iter_mut().enumerate() {
        if !clips.is_empty() {
            l.clip = clips[i % clips.len()];
        }
        if !origins.is_empty() {
            l.origin = origins[i % origins.len()];
        }
    }
    if !clips.is_empty() {
        d.color_clip = clips[(d.layers.len().max(1) - 1) % clips.len()];
    }
    // how each layer moves and blends (comma lists that repeat)
    if !d.layers.is_empty() {
        let list = |name: Atom| -> Vec<String> { let t = text(name).trim(); if t.is_empty() { Vec::new() } else { crate::effects::split_top(t, ',').into_iter().map(|w| w.to_ascii_lowercase()).collect() } };
        let attach = list(a::BACKGROUND_ATTACHMENT);
        if !attach.is_empty() {
            match attach.iter().map(|w| crate::deco::Attach::parse(w)).collect::<Option<Vec<_>>>() {
                Some(v) if v.iter().any(|a| *a != crate::deco::Attach::Scroll) => d.attach = (0..d.layers.len()).map(|i| v[i % v.len()]).collect(),
                Some(_) => {}
                None => warnings.push(format!("background-attachment: '{}' is not a list of scroll, fixed and local", text(a::BACKGROUND_ATTACHMENT))),
            }
        }
        let blends = list(a::BACKGROUND_BLEND_MODE);
        if !blends.is_empty() {
            match blends.iter().map(|w| crate::effects::Blend::parse(w)).collect::<Option<Vec<_>>>() {
                Some(v) if v.iter().any(|b| *b != crate::effects::Blend::Normal) => d.blends = (0..d.layers.len()).map(|i| v[i % v.len()]).collect(),
                Some(_) => {}
                None => warnings.push(format!("background-blend-mode: '{}' is not a list of blend modes", text(a::BACKGROUND_BLEND_MODE))),
            }
        }
    }
    let source = text(a::BORDER_IMAGE_SOURCE);
    if !source.is_empty() {
        match crate::border_image::BorderImage::parse("border-image", source, text(a::BORDER_IMAGE_SLICE), text(a::BORDER_IMAGE_WIDTH), text(a::BORDER_IMAGE_OUTSET), text(a::BORDER_IMAGE_REPEAT), "") {
            Ok(b) => d.border_image = b.map(Box::new),
            Err(w) => warnings.push(w),
        }
    }
    let line = |x: Atom| match x {
        a::NONE | a::HIDDEN => Line::None,
        a::DASHED => Line::Dashed,
        a::DOTTED => Line::Dotted,
        a::DOUBLE => Line::Double,
        a::GROOVE => Line::Groove,
        a::RIDGE => Line::Ridge,
        a::INSET => Line::Inset,
        a::OUTSET => Line::Outset,
        _ => Line::Solid,
    };
    for (name, value) in set {
        // 0 to 3: the side (top, right, bottom, left) or the corner (from the top left, clockwise)
        let place = |names: [Atom; 4]| names.iter().position(|n| n == name);
        let string = value.as_str().unwrap_or_default();
        match (*name, *value) {
            (a::BOX_SHADOW, _) => match crate::deco::Shadow::parse_list_env(string, env) {
                Ok(list) => d.shadows = list,
                Err(w) => warnings.push(w),
            },
            (a::BORDER_STYLE, Value::Atom(x)) => d.line = line(*x),
            (a::OUTLINE_STYLE, Value::Atom(x)) => d.outline.line = line(*x),
            (a::OUTLINE_WIDTH, v) => d.outline.width = v.as_f32().unwrap_or(0.0).max(0.0),
            (a::OUTLINE_OFFSET, v) => d.outline.offset = v.as_f32().unwrap_or(0.0),
            (a::OUTLINE_COLOR, Value::Color(c)) => d.outline.color = *c,
            (_, Value::Length(l)) => {
                if let (Some(i), L::Dimension::Px(w)) = (place([a::BORDER_TOP_WIDTH, a::BORDER_RIGHT_WIDTH, a::BORDER_BOTTOM_WIDTH, a::BORDER_LEFT_WIDTH]), dimension(*l)) {
                    d.sides[i].width = Some(w.max(0.0));
                }
            }
            (_, Value::Atom(x)) => {
                if let Some(i) = place([a::BORDER_TOP_STYLE, a::BORDER_RIGHT_STYLE, a::BORDER_BOTTOM_STYLE, a::BORDER_LEFT_STYLE]) {
                    d.sides[i].line = Some(line(*x));
                }
            }
            (_, Value::String(_)) => {
                if let Some(i) = place([a::BORDER_TOP_COLOR, a::BORDER_RIGHT_COLOR, a::BORDER_BOTTOM_COLOR, a::BORDER_LEFT_COLOR]) {
                    match crate::value::parse_color_or_current(string) {
                        Some(c) => d.sides[i].color = Some(c),
                        None => warnings.push(format!("'{string}' is not a color")),
                    }
                } else if let Some(i) = place([a::BORDER_TOP_LEFT_RADIUS, a::BORDER_TOP_RIGHT_RADIUS, a::BORDER_BOTTOM_RIGHT_RADIUS, a::BORDER_BOTTOM_LEFT_RADIUS]) {
                    match crate::deco::parse_corner_len(string) {
                        Some(c) => d.corners[i] = Some(c),
                        None => warnings.push(format!("'{string}' is not a corner radius (one or two lengths or percentages)")),
                    }
                }
            }
            _ => {}
        }
    }
    (!d.is_none()).then(|| Box::new(d))
}

/// One of the 3D properties (`perspective`, `perspective-origin`,
/// `transform-style`, `backface-visibility`) or of the single transforms
/// (`translate`, `rotate`, `scale`). Kept out of `apply`: nearly no node
/// sets one.
#[cold]
fn space_property(late: &mut Late, name: Atom, value: &Value) {
    let text = value.as_str().unwrap_or_default().trim();
    let space = late.space.get_or_insert_default();
    match name {
        a::PERSPECTIVE => match parse_perspective(text) {
            Ok(d) => space.perspective = d,
            Err(e) => late.space_warnings.push(e),
        },
        a::PERSPECTIVE_ORIGIN => match TransformOrigin::parse_as("perspective-origin", text, false) {
            Ok(o) => space.perspective_origin = o,
            Err(e) => late.space_warnings.push(e),
        },
        a::TRANSFORM_STYLE => space.preserve_3d = matches!(value, Value::Atom(x) if *x == a::PRESERVE_3D),
        a::BACKFACE_VISIBILITY => space.backface_hidden = matches!(value, Value::Atom(x) if *x == a::HIDDEN),
        a::TRANSFORM_BOX => space.content_box = matches!(value, Value::Atom(x) if *x == a::CONTENT_BOX || *x == a::FILL_BOX),
        a::TRANSLATE | a::ROTATE | a::SCALE => {
            let which = match name {
                a::TRANSLATE => Single::Translate,
                a::ROTATE => Single::Rotate,
                _ => Single::Scale,
            };
            match which.parse(text) {
                Ok(f) => space.single[which as usize] = f,
                Err(e) => late.space_warnings.push(e),
            }
        }
        #[cfg(not(feature = "motion-path"))]
        a::OFFSET_PATH | a::OFFSET_DISTANCE | a::OFFSET_ROTATE | a::OFFSET_ANCHOR | a::OFFSET_POSITION if !text.is_empty() => {
            late.space_warnings.push(format!("offset-path: '{text}': motion paths need the motion-path feature of renderfi"));
        }
        #[cfg(feature = "motion-path")]
        a::OFFSET_PATH | a::OFFSET_DISTANCE | a::OFFSET_ROTATE | a::OFFSET_ANCHOR | a::OFFSET_POSITION => {
            use crate::offset;
            // (an empty value is the default)
            if text.is_empty() {
                return;
            }
            let o = space.offset.get_or_insert_default();
            let r = match name {
                a::OFFSET_PATH => offset::Path::parse(text).map(|p| (o.path, o.coord) = p.map_or((None, offset::CoordBox::Border), |(p, b)| (Some(p), b))),
                a::OFFSET_DISTANCE => crate::effects::Len::parse(text).map(|d| o.distance = d).ok_or_else(|| format!("offset-distance: '{text}' is not a length or a percentage")),
                a::OFFSET_ROTATE => offset::Rotate::parse(text).map(|r| o.rotate = r),
                a::OFFSET_ANCHOR => offset::parse_anchor(text).map(|p| o.anchor = p),
                _ => offset::Position::parse(text).map(|p| o.position = p),
            };
            if let Err(e) = r {
                late.space_warnings.push(e);
            }
        }
        _ => {}
    }
}

/// `object-fit` or `object-position`. Kept out of `apply`: nearly no
/// node sets one.
#[cold]
fn object_property(cs: &mut ComputedStyle, late: &mut Late, name: Atom, value: &Value) {
    let o = cs.paint.object.get_or_insert_with(|| Box::new(ObjectPlace::DEFAULT));
    if name == a::OBJECT_FIT {
        o.fit = match value {
            Value::Atom(x) => Some(match *x {
                a::CONTAIN => ObjectFit::Contain,
                a::COVER => ObjectFit::Cover,
                a::NONE => ObjectFit::None,
                a::SCALE_DOWN => ObjectFit::ScaleDown,
                _ => ObjectFit::Fill,
            }),
            _ => None,
        };
    } else {
        let text = value.as_str().unwrap_or_default().trim().to_ascii_lowercase();
        if text.is_empty() {
            o.position = ObjectPlace::DEFAULT.position;
        } else {
            match crate::deco::parse_position(&text) {
                Some((x, y)) => o.position = [x, y],
                None => late.space_warnings.push(format!("object-position: '{text}' is not one or two of left, center, right, top, bottom, a length or a percentage")),
            }
        }
    }
    if **o == ObjectPlace::DEFAULT {
        cs.paint.object = None;
    }
}

/// CSS `window-material` from its enum value.
#[cold]
fn window_material(value: &Value) -> rf_util::Material {
    use rf_util::Material as M;
    match value {
        Value::Atom(x) if *x == a::BLUR => M::Blur,
        Value::Atom(x) if *x == a::MICA => M::Mica,
        Value::Atom(x) if *x == a::ACRYLIC => M::Acrylic,
        Value::Atom(x) if *x == a::VIBRANCY => M::Vibrancy,
        _ => M::None,
    }
}

/// CSS `perspective`: `none` (0) or a length in px.
pub fn parse_perspective(text: &str) -> Result<f32, String> {
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return Ok(0.0);
    }
    px_percent(text).filter(|(px, percent)| *percent == 0.0 && *px >= 0.0).map(|(px, _)| px).ok_or_else(|| format!("perspective: '{text}' is not none or a length"))
}

/// The effects from the property values that are set. A value that cannot
/// be read counts as not set and gives a warning.
fn effects(set: &[(Atom, &Value)], warnings: &mut Vec<String>) -> Option<Box<NodeEffects>> {
    let mut e = NodeEffects::default();
    for (name, value) in set {
        let text = value.as_str().unwrap_or_default();
        let mut read = |r: Result<(), String>| {
            if let Err(w) = r {
                warnings.push(w);
            }
        };
        match *name {
            // (without the feature the glass is not in the program)
            name if !cfg!(feature = "liquid-glass") && is_glass(name) => {
                if name == a::MATERIAL && matches!(value, Value::Atom(x) if *x == a::LIQUID_GLASS) {
                    read(Err("material: liquid-glass needs the renderfi feature 'liquid-glass', which this build leaves out".into()));
                }
            }
            a::FILTER => read(FilterList::parse_as("filter", text).map(|l| e.filter = l)),
            a::BACKDROP_FILTER => read(FilterList::parse_as("backdrop-filter", text).map(|l| e.backdrop = l)),
            a::CLIP_PATH => read(ClipPath::parse(text).map(|c| e.clip_path = c)),
            a::WILL_CHANGE => {
                e.will_change = NodeEffects::parse_will_change(text);
                e.will_change_block = NodeEffects::will_change_makes_block(text);
            }
            a::MIX_BLEND_MODE => {
                if let Value::Atom(x) = value {
                    e.blend = blend_of(*x);
                }
            }
            a::ISOLATION => e.isolate = matches!(value, Value::Atom(x) if *x == a::ISOLATE),
            a::MATERIAL => e.glass_mut().on = matches!(value, Value::Atom(x) if *x == a::LIQUID_GLASS),
            a::GLASS_REFRACTION => read(e.glass_mut().set("glass-refraction", text)),
            a::GLASS_EDGE => read(e.glass_mut().set("glass-edge", text)),
            a::GLASS_DISPERSION => read(e.glass_mut().set("glass-dispersion", text)),
            a::GLASS_HIGHLIGHT => read(e.glass_mut().set("glass-highlight", text)),
            a::GLASS_LIGHT_ANGLE => read(e.glass_mut().set("glass-light-angle", text)),
            a::GLASS_LIGHT_ELEVATION => read(e.glass_mut().set("glass-light-elevation", text)),
            a::GLASS_PROFILE => read(e.glass_mut().set("glass-profile", text)),
            a::GLASS_THICKNESS => read(e.glass_mut().set("glass-thickness", text)),
            a::GLASS_DEPTH => read(e.glass_mut().set("glass-depth", text)),
            a::GLASS_SHADOW => read(e.glass_mut().set("glass-shadow", text)),
            a::GLASS_TINT => read(e.glass_mut().set("glass-tint", text)),
            a::GLASS_ADAPT => read(e.glass_mut().set("glass-adapt", text)),
            a::GLASS_SHADE => read(e.glass_mut().set("glass-shade", text)),
            a::GLASS_GLOW => read(e.glass_mut().set("glass-glow", text)),
            a::GLASS_PRESENCE => read(e.glass_mut().set("glass-presence", text)),
            a::GLASS_SPILL => read(e.glass_mut().set("glass-spill", text)),
            a::GLASS_MERGE => read(e.glass_mut().set("glass-merge", text)),
            _ => {}
        }
    }
    // the mask layers: the image list says how many there are (a place
    // without a mask image is nothing)
    let text = |name: Atom| set.iter().find(|(n, _)| *n == name).and_then(|(_, v)| v.as_str()).unwrap_or_default();
    let image = text(a::MASK_IMAGE);
    if !image.is_empty() {
        match crate::effects::parse_masks(image, text(a::MASK_SIZE), text(a::MASK_POSITION), text(a::MASK_REPEAT), text(a::MASK_CLIP), text(a::MASK_ORIGIN), text(a::MASK_COMPOSITE), text(a::MASK_MODE)) {
            Ok(masks) => e.masks = masks,
            Err(w) => warnings.push(w),
        }
    }
    let source = text(a::MASK_BORDER_SOURCE);
    if !source.is_empty() {
        match crate::border_image::BorderImage::parse("mask-border", source, text(a::MASK_BORDER_SLICE), text(a::MASK_BORDER_WIDTH), text(a::MASK_BORDER_OUTSET), text(a::MASK_BORDER_REPEAT), text(a::MASK_BORDER_MODE)) {
            Ok(b) => e.mask_border = b.map(Box::new),
            Err(w) => warnings.push(w),
        }
    }
    (!e.is_none()).then(|| Box::new(e))
}

fn blend_of(x: Atom) -> Blend {
    match x {
        a::MULTIPLY => Blend::Multiply,
        a::SCREEN => Blend::Screen,
        a::OVERLAY => Blend::Overlay,
        a::DARKEN => Blend::Darken,
        a::LIGHTEN => Blend::Lighten,
        a::COLOR_DODGE => Blend::ColorDodge,
        a::COLOR_BURN => Blend::ColorBurn,
        a::HARD_LIGHT => Blend::HardLight,
        a::SOFT_LIGHT => Blend::SoftLight,
        a::DIFFERENCE => Blend::Difference,
        a::EXCLUSION => Blend::Exclusion,
        a::HUE => Blend::Hue,
        a::SATURATION => Blend::Saturation,
        a::COLOR => Blend::Color,
        a::LUMINOSITY => Blend::Luminosity,
        a::PLUS_LIGHTER => Blend::PlusLighter,
        _ => Blend::Normal,
    }
}
