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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FontFamily {
    #[default]
    Sans,
    Mono,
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
    pub family: FontFamily,
    pub line_height: f32,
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
        // split on spaces outside parentheses: rgba(0, 0, 0, 0.4) stays whole
        let (mut depth, mut start) = (0, 0);
        let mut tokens = Vec::new();
        for (i, ch) in s.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                ' ' | '\t' if depth == 0 => {
                    tokens.push(&s[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        tokens.push(&s[start..]);
        for t in tokens.into_iter().map(str::trim).filter(|t| !t.is_empty()) {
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
        family: FontFamily::Sans,
        line_height: 1.25,
        align: TextAlign::Start,
        nowrap: false,
        smooth: FontSmooth::Auto,
        rendering: TextRendering::Auto,
    };
}

/// Compute the style of `node` given its parent's text style.
pub fn compute(ctx: &Context, node: NodeId, parent_text: &TextStyle) -> ComputedStyle {
    compute_layered(ctx, node, parent_text, &|_| None)
}

/// Like [`compute`], with a stylesheet layer. A value comes from, in order:
/// the node itself (set from code or inline `style`), then `sheet` (the CSS
/// cascade, values already converted to the property's kind), then the
/// parent (inherited properties only), then the type default.
pub fn compute_layered(
    ctx: &Context,
    node: NodeId,
    parent_text: &TextStyle,
    sheet: &dyn Fn(crate::atom::Atom) -> Option<Value>,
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

    let paint = PaintStyle {
        background: color(g(a::BACKGROUND_COLOR)),
        gradient_to: color(g(a::BACKGROUND_GRADIENT_TO)),
        border_width: bw,
        border_color: color(g(a::BORDER_COLOR)),
        border_radius: f(g(a::BORDER_RADIUS), 0.0).max(0.0),
        opacity: f(g(a::OPACITY), 1.0).clamp(0.0, 1.0),
        clip: s.overflow != L::Overflow::Visible,
        shadow: g(a::BOX_SHADOW).as_str().and_then(Shadow::parse),
    };

    let text = TextStyle {
        color: set(a::COLOR).map(color).unwrap_or(parent_text.color),
        font_size: set(a::FONT_SIZE).and_then(|v| v.as_f32()).map(|v| v.max(1.0)).unwrap_or(parent_text.font_size),
        bold: set(a::FONT_WEIGHT).map(|v| atom(v) == a::BOLD).unwrap_or(parent_text.bold),
        family: set(a::FONT_FAMILY)
            .map(|v| if atom(v) == a::MONO { FontFamily::Mono } else { FontFamily::Sans })
            .unwrap_or(parent_text.family),
        line_height: set(a::LINE_HEIGHT).and_then(|v| v.as_f32()).map(|v| v.max(0.1)).unwrap_or(parent_text.line_height),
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
