//! Style resolution: reflected properties -> computed layout + paint style.
//! Inherited properties (color, font-*) fall back to the parent's computed value.

use crate::builtin::atoms as a;
use crate::context::Context;
use crate::tree::NodeId;
use crate::value::{Length, LengthUnit, Value};
use rf_layout as L;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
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

/// `vertical-align`: where a box inside a text node sits on its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Middle,
    Top,
    Bottom,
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
    /// white-space: nowrap or pre (one line per hard line break)
    pub nowrap: bool,
    pub smooth: FontSmooth,
    pub rendering: TextRendering,
}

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
    /// Bottom color of a vertical gradient (0 alpha = none).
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
}

fn len(v: Value) -> L::Dimension {
    match v {
        Value::Length(l) => dimension(l),
        _ => L::Dimension::Auto,
    }
}

/// A reflected length as a layout dimension.
pub fn dimension(l: Length) -> L::Dimension {
    match l.unit {
        LengthUnit::Px => L::Dimension::Px(l.value),
        LengthUnit::Percent => L::Dimension::Percent(l.value),
        LengthUnit::Calc => L::Dimension::Calc(l.value, l.offset),
        LengthUnit::Auto => L::Dimension::Auto,
    }
}

fn f(v: Value, d: f32) -> f32 {
    v.as_f32().unwrap_or(d)
}

fn color(v: Value) -> u32 {
    match v {
        Value::Color(c) => c,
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
        nowrap: false,
        smooth: FontSmooth::Auto,
        rendering: TextRendering::Auto,
    };
}

/// Compute the style of `node` given its parent's text style.
pub fn compute(ctx: &Context, node: NodeId, parent_text: &TextStyle) -> ComputedStyle {
    compute_layered(ctx, node, parent_text, &|_| None, &mut Vec::new())
}

/// Like [`compute`], with a stylesheet layer. A value comes from, in order:
/// the node itself (set from code or inline `style`), then `sheet` (the CSS
/// cascade, values already converted to the property's kind), then the
/// parent (inherited properties only), then the type default.
/// Values that cannot be used (an unsupported `transform`) are skipped and
/// reported in `warnings`.
pub fn compute_layered(
    ctx: &Context,
    node: NodeId,
    parent_text: &TextStyle,
    sheet: &dyn Fn(crate::atom::Atom) -> Option<Value>,
    warnings: &mut Vec<String>,
) -> ComputedStyle {
    // A type that overrides an inherited property's default (like `b` for
    // font-weight) uses that default instead of the parent's value, the way a
    // browser's built-in stylesheet does.
    let set = |p| ctx.get_set(node, p).cloned().or_else(|| sheet(p)).or_else(|| ctx.type_default(node, p));
    let g = |p| set(p).unwrap_or_else(|| ctx.get(node, p).unwrap_or(Value::Null));

    let mut s = L::Style {
        display: match atom(g(a::DISPLAY)) {
            x if x == a::NONE => L::Display::None,
            // inline flow is the text node's job; inside, these are blocks
            x if x == a::BLOCK || x == a::INLINE || x == a::INLINE_BLOCK => L::Display::Block,
            x if x == a::GRID => L::Display::Grid,
            _ => L::Display::Flex,
        },
        position: if atom(g(a::POSITION)) == a::ABSOLUTE { L::Position::Absolute } else { L::Position::Relative },
        inset: L::Edges { top: len(g(a::TOP)), right: len(g(a::RIGHT)), bottom: len(g(a::BOTTOM)), left: len(g(a::LEFT)) },
        size: L::Size { width: len(g(a::WIDTH)), height: len(g(a::HEIGHT)) },
        min_size: L::Size { width: len(g(a::MIN_WIDTH)), height: len(g(a::MIN_HEIGHT)) },
        max_size: L::Size { width: len(g(a::MAX_WIDTH)), height: len(g(a::MAX_HEIGHT)) },
        flex_grow: f(g(a::FLEX_GROW), 0.0),
        flex_shrink: f(g(a::FLEX_SHRINK), 1.0),
        flex_basis: len(g(a::FLEX_BASIS)),
        ..L::Style::default()
    };
    let m = edges(g(a::MARGIN));
    s.margin = L::Edges { top: L::Dimension::Px(m[0]), right: L::Dimension::Px(m[1]), bottom: L::Dimension::Px(m[2]), left: L::Dimension::Px(m[3]) };
    let p = edges(g(a::PADDING));
    s.padding = L::Edges { top: L::Dimension::Px(p[0]), right: L::Dimension::Px(p[1]), bottom: L::Dimension::Px(p[2]), left: L::Dimension::Px(p[3]) };
    let bw = f(g(a::BORDER_WIDTH), 0.0).max(0.0);
    s.border = L::Edges::all(bw);
    let gap = f(g(a::GAP), 0.0).max(0.0);
    s.gap = L::Size { width: gap, height: gap };

    s.flex_direction = match atom(g(a::FLEX_DIRECTION)) {
        x if x == a::COLUMN => L::FlexDirection::Column,
        x if x == a::ROW_REVERSE => L::FlexDirection::RowReverse,
        x if x == a::COLUMN_REVERSE => L::FlexDirection::ColumnReverse,
        _ => L::FlexDirection::Row,
    };
    s.flex_wrap = if atom(g(a::FLEX_WRAP)) == a::WRAP { L::FlexWrap::Wrap } else { L::FlexWrap::NoWrap };
    s.justify_content = match atom(g(a::JUSTIFY_CONTENT)) {
        x if x == a::FLEX_END => L::JustifyContent::FlexEnd,
        x if x == a::CENTER => L::JustifyContent::Center,
        x if x == a::SPACE_BETWEEN => L::JustifyContent::SpaceBetween,
        x if x == a::SPACE_AROUND => L::JustifyContent::SpaceAround,
        x if x == a::SPACE_EVENLY => L::JustifyContent::SpaceEvenly,
        _ => L::JustifyContent::FlexStart,
    };
    s.align_items = match atom(g(a::ALIGN_ITEMS)) {
        x if x == a::FLEX_START => L::AlignItems::FlexStart,
        x if x == a::FLEX_END => L::AlignItems::FlexEnd,
        x if x == a::CENTER => L::AlignItems::Center,
        _ => L::AlignItems::Stretch,
    };
    s.align_self = match atom(g(a::ALIGN_SELF)) {
        x if x == a::FLEX_START => L::AlignSelf::FlexStart,
        x if x == a::FLEX_END => L::AlignSelf::FlexEnd,
        x if x == a::CENTER => L::AlignSelf::Center,
        x if x == a::STRETCH => L::AlignSelf::Stretch,
        _ => L::AlignSelf::Auto,
    };
    s.align_content = match atom(g(a::ALIGN_CONTENT)) {
        x if x == a::FLEX_START => L::AlignContent::FlexStart,
        x if x == a::FLEX_END => L::AlignContent::FlexEnd,
        x if x == a::CENTER => L::AlignContent::Center,
        x if x == a::SPACE_BETWEEN => L::AlignContent::SpaceBetween,
        x if x == a::SPACE_AROUND => L::AlignContent::SpaceAround,
        _ => L::AlignContent::Stretch,
    };
    // grid: track lists and placements are CSS strings parsed by rf-layout
    // (an invalid value falls back to the default, like an invalid CSS declaration)
    let text = |v: Value| v.as_str().map(str::to_string).unwrap_or_default();
    if s.display == L::Display::Grid {
        s.grid_template_columns = L::parse_tracks(&text(g(a::GRID_TEMPLATE_COLUMNS))).unwrap_or_default();
        s.grid_template_rows = L::parse_tracks(&text(g(a::GRID_TEMPLATE_ROWS))).unwrap_or_default();
        s.grid_auto_columns = L::parse_track(&text(g(a::GRID_AUTO_COLUMNS))).unwrap_or_default();
        s.grid_auto_rows = L::parse_track(&text(g(a::GRID_AUTO_ROWS))).unwrap_or_default();
        s.grid_auto_flow = match atom(g(a::GRID_AUTO_FLOW)) {
            x if x == a::COLUMN => L::GridAutoFlow::Column,
            x if x == a::ROW_DENSE => L::GridAutoFlow::RowDense,
            x if x == a::COLUMN_DENSE => L::GridAutoFlow::ColumnDense,
            _ => L::GridAutoFlow::Row,
        };
        s.justify_items = match atom(g(a::JUSTIFY_ITEMS)) {
            x if x == a::FLEX_START => L::AlignItems::FlexStart,
            x if x == a::FLEX_END => L::AlignItems::FlexEnd,
            x if x == a::CENTER => L::AlignItems::Center,
            _ => L::AlignItems::Stretch,
        };
    }
    // placement is read on every node: its parent may be a grid
    if ctx.get_set(node, a::GRID_COLUMN).is_some() || sheet(a::GRID_COLUMN).is_some() {
        s.grid_column = L::parse_placement(&text(g(a::GRID_COLUMN))).unwrap_or(L::GridPlacement::AUTO);
    }
    if ctx.get_set(node, a::GRID_ROW).is_some() || sheet(a::GRID_ROW).is_some() {
        s.grid_row = L::parse_placement(&text(g(a::GRID_ROW))).unwrap_or(L::GridPlacement::AUTO);
    }
    s.justify_self = match atom(g(a::JUSTIFY_SELF)) {
        x if x == a::FLEX_START => L::AlignSelf::FlexStart,
        x if x == a::FLEX_END => L::AlignSelf::FlexEnd,
        x if x == a::CENTER => L::AlignSelf::Center,
        x if x == a::STRETCH => L::AlignSelf::Stretch,
        _ => L::AlignSelf::Auto,
    };
    let overflow = atom(g(a::OVERFLOW));
    s.overflow = match overflow {
        x if x == a::HIDDEN => L::Overflow::Hidden,
        x if x == a::SCROLL => L::Overflow::Scroll,
        _ => L::Overflow::Visible,
    };

    // `set`, not `g`: nearly no node has a transform, so look as little as
    // possible. The origin only matters with a transform.
    let list: TransformList = parsed(set(a::TRANSFORM), TransformList::parse, warnings);
    let transform = (!list.is_none()).then(|| Box::new(NodeTransform { list, origin: transform_origin(set(a::TRANSFORM_ORIGIN), warnings) }));

    let paint = PaintStyle {
        background: color(g(a::BACKGROUND_COLOR)),
        gradient_to: color(g(a::BACKGROUND_GRADIENT_TO)),
        border_width: bw,
        border_color: color(g(a::BORDER_COLOR)),
        border_radius: f(g(a::BORDER_RADIUS), 0.0).max(0.0),
        opacity: f(g(a::OPACITY), 1.0).clamp(0.0, 1.0),
        clip: s.overflow != L::Overflow::Visible,
        shadow: g(a::BOX_SHADOW).as_str().and_then(Shadow::parse),
        transform,
    };

    let text = TextStyle {
        color: set(a::COLOR).map(color).unwrap_or(parent_text.color),
        font_size: set(a::FONT_SIZE).and_then(|v| v.as_f32()).map(|v| v.max(1.0)).unwrap_or(parent_text.font_size),
        bold: set(a::FONT_WEIGHT).map(|v| atom(v) == a::BOLD).unwrap_or(parent_text.bold),
        italic: set(a::FONT_STYLE).map(|v| atom(v) != a::NORMAL).unwrap_or(parent_text.italic),
        family: set(a::FONT_FAMILY)
            .map(|v| match v.as_str().map(str::trim) {
                Some("mono") => FontFamily::MONO,
                Some("sans") | Some("") | None => FontFamily::SANS,
                Some(list) => FontFamily(ctx.intern(list)),
            })
            .unwrap_or(parent_text.family),
        line_height: set(a::LINE_HEIGHT).and_then(|v| v.as_f32()).map(|v| v.max(0.1)).unwrap_or(parent_text.line_height),
        letter_spacing: set(a::LETTER_SPACING).and_then(|v| v.as_f32()).filter(|v| v.is_finite()).unwrap_or(parent_text.letter_spacing),
        align: set(a::TEXT_ALIGN)
            .map(|v| match atom(v) {
                x if x == a::CENTER => TextAlign::Center,
                x if x == a::END => TextAlign::End,
                _ => TextAlign::Start,
            })
            .unwrap_or(parent_text.align),
        nowrap: set(a::WHITE_SPACE).map(|v| matches!(atom(v), a::NOWRAP | a::PRE)).unwrap_or(parent_text.nowrap),
        smooth: set(a::FONT_SMOOTH)
            .map(|v| match atom(v) {
                x if x == a::SUBPIXEL => FontSmooth::Subpixel,
                x if x == a::GRAYSCALE => FontSmooth::Grayscale,
                x if x == a::NONE => FontSmooth::None,
                _ => FontSmooth::Auto,
            })
            .unwrap_or(parent_text.smooth),
        rendering: set(a::TEXT_RENDERING)
            .map(|v| match atom(v) {
                x if x == a::OPTIMIZELEGIBILITY => TextRendering::OptimizeLegibility,
                x if x == a::GEOMETRICPRECISION => TextRendering::GeometricPrecision,
                x if x == a::OPTIMIZESPEED => TextRendering::OptimizeSpeed,
                _ => TextRendering::Auto,
            })
            .unwrap_or(parent_text.rendering),
    };

    let vertical_align = match atom(g(a::VERTICAL_ALIGN)) {
        x if x == a::MIDDLE => VerticalAlign::Middle,
        x if x == a::TOP => VerticalAlign::Top,
        x if x == a::BOTTOM => VerticalAlign::Bottom,
        _ => VerticalAlign::Baseline,
    };

    ComputedStyle { layout: s, paint, text, vertical_align }
}
