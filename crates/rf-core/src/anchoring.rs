//! CSS anchor positioning (CSS Anchor Positioning 1): the computed values
//! of `anchor-name`, `anchor-scope`, `position-anchor`, `position-area`,
//! `position-try-fallbacks`, `position-try-order`, `position-visibility`,
//! `anchor-center`, and the lengths that hold `anchor()` or
//! `anchor-size()`.
//!
//! A style keeps these values in [`AnchorStyle`] (most nodes have none).
//! The lengths with anchor functions are `auto` for the layout: the engine
//! places an anchored node after the layout, when the boxes of its
//! anchors are known (renderfi: `anchor_pos.rs`).

use crate::math::LenEnv;
use crate::value::Length;
use rf_layout::{DimExpr, Dimension, MathFn};
use std::sync::Arc;

/// The number a dashed name (`--menu`) is kept as. `None`: not a dashed
/// name. Never 0 (0 means "the default anchor" in [`AnchorFn::name`]).
pub fn name_of(s: &str) -> Option<u32> {
    let s = s.trim();
    let ok = s.len() > 2 && s.starts_with("--") && s.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
    ok.then(|| rf_layout::name_hash(s).max(1))
}

/// A side of the anchor box in `anchor()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnchorSide {
    Top,
    Right,
    Bottom,
    Left,
    /// The start of the axis of the property (left, or right in right to
    /// left; top for the block axis), of the containing block's direction.
    Start,
    End,
    /// Like `Start` and `End`, by the positioned node's own direction.
    SelfStart,
    SelfEnd,
    Center,
    /// The side of the anchor on the side of the property (`top:
    /// anchor(inside)` is the anchor's top).
    Inside,
    /// The other side (`top: anchor(outside)` is the anchor's bottom).
    Outside,
    /// This far from the start side, in percent of the anchor's size.
    Percent(f32),
}

/// A side keyword of `anchor()` (lowercase), or a percentage.
pub(crate) fn side_word(word: &str) -> Option<AnchorSide> {
    {
        Some(match word {
            "top" => AnchorSide::Top,
            "right" => AnchorSide::Right,
            "bottom" => AnchorSide::Bottom,
            "left" => AnchorSide::Left,
            "start" => AnchorSide::Start,
            "end" => AnchorSide::End,
            "self-start" => AnchorSide::SelfStart,
            "self-end" => AnchorSide::SelfEnd,
            "center" => AnchorSide::Center,
            "inside" => AnchorSide::Inside,
            "outside" => AnchorSide::Outside,
            w => AnchorSide::Percent(w.strip_suffix('%')?.trim().parse().ok().filter(|v: &f32| v.is_finite())?),
        })
    }
}

/// A size of the anchor box in `anchor-size()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorSize {
    /// None given: the size in the axis of the property.
    Auto,
    Width,
    Height,
    /// The size in the block axis (the height).
    Block,
    /// The size in the inline axis (the width).
    Inline,
    SelfBlock,
    SelfInline,
}

/// A size keyword of `anchor-size()` (lowercase).
pub(crate) fn size_word(word: &str) -> Option<AnchorSize> {
    {
        Some(match word {
            "width" => AnchorSize::Width,
            "height" => AnchorSize::Height,
            "block" => AnchorSize::Block,
            "inline" => AnchorSize::Inline,
            "self-block" => AnchorSize::SelfBlock,
            "self-inline" => AnchorSize::SelfInline,
            _ => return None,
        })
    }
}

impl AnchorSize {
    /// Is it a height (`Some(true)`), a width, or the property's axis (`None`)?
    pub fn vertical(self) -> Option<bool> {
        match self {
            AnchorSize::Auto => None,
            AnchorSize::Height | AnchorSize::Block | AnchorSize::SelfBlock => Some(true),
            AnchorSize::Width | AnchorSize::Inline | AnchorSize::SelfInline => Some(false),
        }
    }
}

/// What an anchor function asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnchorWhat {
    /// `anchor()`: a place on a side.
    Side(AnchorSide),
    /// `anchor-size()`: a size.
    Size(AnchorSize),
}

/// One `anchor()` or `anchor-size()`.
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorFn {
    /// The anchor's name ([`name_of`]); 0: the default anchor.
    pub name: u32,
    pub what: AnchorWhat,
    /// The length after the comma: used when the function does not resolve.
    pub fallback: Option<AnchorExpr>,
}

/// A length that holds anchor functions, over percent and px.
#[derive(Clone, Debug, PartialEq)]
pub enum AnchorExpr {
    /// A part without anchor functions.
    Dim(DimExpr),
    Anchor(Box<AnchorFn>),
    Sum(Vec<AnchorExpr>),
    Scale(f32, Box<AnchorExpr>),
    Min(Vec<AnchorExpr>),
    Max(Vec<AnchorExpr>),
    /// `clamp(min, value, max)`
    Clamp(Box<[AnchorExpr; 3]>),
    Fn(MathFn, Vec<AnchorExpr>),
}

impl AnchorExpr {
    /// The length in px when 100% is `base`. `anchor` gives the value of
    /// one anchor function, or `None` when it does not resolve (no such
    /// anchor, a side of the other axis): then its fallback is used.
    /// `None`: a function did not resolve and has no fallback (CSS: the
    /// property is invalid, it is `auto`).
    pub fn eval(&self, base: f32, anchor: &mut dyn FnMut(&AnchorFn) -> Option<f32>) -> Option<f32> {
        let all = |list: &[AnchorExpr], anchor: &mut dyn FnMut(&AnchorFn) -> Option<f32>| list.iter().map(|e| e.eval(base, anchor)).collect::<Option<Vec<f32>>>();
        Some(match self {
            AnchorExpr::Dim(d) => d.eval(base),
            AnchorExpr::Anchor(f) => match anchor(f) {
                Some(v) => v,
                None => f.fallback.as_ref()?.eval(base, anchor)?,
            },
            AnchorExpr::Sum(list) => all(list, anchor)?.into_iter().sum(),
            AnchorExpr::Scale(k, e) => k * e.eval(base, anchor)?,
            AnchorExpr::Min(list) => all(list, anchor)?.into_iter().reduce(f32::min)?,
            AnchorExpr::Max(list) => all(list, anchor)?.into_iter().reduce(f32::max)?,
            AnchorExpr::Clamp(c) => c[1].eval(base, anchor)?.min(c[2].eval(base, anchor)?).max(c[0].eval(base, anchor)?),
            AnchorExpr::Fn(f, args) => f.apply(&all(args, anchor)?),
        })
    }
}

/// A length of a positioned node: a plain one, or one with anchor functions.
#[derive(Clone, Debug, PartialEq)]
pub enum AnchorLen {
    Dim(Dimension),
    Expr(Arc<AnchorExpr>),
}

impl AnchorLen {
    /// A CSS length (`12px`, `anchor(--a top)`, `calc(anchor(bottom) + 4px)`).
    pub fn parse(s: &str, env: &LenEnv) -> Option<AnchorLen> {
        let l = Length::parse(s)?;
        Some(match crate::math::anchor_expr(&l, env) {
            Some(e) => AnchorLen::Expr(Arc::new(e)),
            None => AnchorLen::Dim(l.resolve(env)),
        })
    }
}

/// `position-anchor`: the default anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PositionAnchor {
    /// The implicit anchor (the `anchor` attribute).
    #[default]
    Auto,
    None,
    /// An anchor name ([`name_of`]).
    Name(u32),
}

impl PositionAnchor {
    pub fn parse(s: &str) -> Option<PositionAnchor> {
        match s.trim() {
            "auto" => Some(PositionAnchor::Auto),
            "none" => Some(PositionAnchor::None),
            s => name_of(s).map(PositionAnchor::Name),
        }
    }
}

/// `position-area`: the cells of the 3 by 3 grid around the default
/// anchor that the box takes, per physical axis: the first and the last
/// track, 0 (before the anchor: left, top), 1 (the anchor's own) or 2
/// (after it). The logical keywords are made physical with the direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionArea {
    pub x: (u8, u8),
    pub y: (u8, u8),
}

/// The axis a `position-area` keyword is about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AreaAxis {
    X,
    Y,
    /// The inline axis (x, mirrored in right to left).
    Inline,
    /// Either axis (`start`, `center`, `span-all`): the other keyword
    /// says which, else both.
    Either,
}

/// The tracks of one keyword, from the start of its axis.
fn area_keyword(word: &str) -> Option<(AreaAxis, (u8, u8))> {
    let (span, rest) = match word.strip_prefix("span-") {
        Some(r) if r != "all" => (true, r),
        _ => (false, word),
    };
    let start = |axis| Some((axis, if span { (0, 1) } else { (0, 0) }));
    let end = |axis| Some((axis, if span { (1, 2) } else { (2, 2) }));
    use AreaAxis::*;
    match rest {
        "center" if !span => Some((Either, (1, 1))),
        "span-all" => Some((Either, (0, 2))),
        "left" | "x-start" | "x-self-start" => start(X),
        "right" | "x-end" | "x-self-end" => end(X),
        "top" | "y-start" | "y-self-start" | "block-start" | "self-block-start" => start(Y),
        "bottom" | "y-end" | "y-self-end" | "block-end" | "self-block-end" => end(Y),
        "inline-start" | "self-inline-start" => start(Inline),
        "inline-end" | "self-inline-end" => end(Inline),
        "start" | "self-start" => start(Either),
        "end" | "self-end" => end(Either),
        _ => None,
    }
}

fn mirror((a, b): (u8, u8)) -> (u8, u8) {
    (2 - b, 2 - a)
}

impl PositionArea {
    /// One or two keywords. `Some(None)`: `none`. `None`: it cannot be read.
    /// `rtl`: the inline axis runs from right to left.
    pub fn parse(s: &str, rtl: bool) -> Option<Option<PositionArea>> {
        let s = s.trim().to_ascii_lowercase();
        if s == "none" {
            return Some(None);
        }
        let words: Vec<&str> = s.split_ascii_whitespace().collect();
        let parts: Vec<(AreaAxis, (u8, u8))> = words.iter().map(|w| area_keyword(w)).collect::<Option<_>>()?;
        let inline = |t: (u8, u8)| if rtl { mirror(t) } else { t };
        let (mut x, mut y) = (None, None);
        match parts[..] {
            [(AreaAxis::Either, t)] => (x, y) = (Some(inline(t)), Some(t)),
            [(axis, t)] => match axis {
                AreaAxis::Y => y = Some(t),
                _ => x = Some(if axis == AreaAxis::Inline { inline(t) } else { t }),
            },
            // (two that fit either axis: the block axis first)
            [(AreaAxis::Either, a), (AreaAxis::Either, b)] => (y, x) = (Some(a), Some(inline(b))),
            [a, b] => {
                for (axis, t) in [a, b] {
                    match axis {
                        AreaAxis::X | AreaAxis::Inline if x.is_none() => x = Some(if axis == AreaAxis::Inline { inline(t) } else { t }),
                        AreaAxis::Y if y.is_none() => y = Some(t),
                        AreaAxis::Either => {}
                        _ => return None,
                    }
                }
                // the keyword that fits either axis takes the one left
                for (axis, t) in [a, b] {
                    if axis == AreaAxis::Either {
                        match (x, y) {
                            (None, _) => x = Some(inline(t)),
                            (_, None) => y = Some(t),
                            _ => return None,
                        }
                    }
                }
            }
            _ => return None,
        }
        // one keyword of one axis: the other axis takes all three tracks
        Some(Some(PositionArea { x: x.unwrap_or((0, 2)), y: y.unwrap_or((0, 2)) }))
    }

    /// `flip-inline`: left and right swap.
    pub fn flip_x(self) -> PositionArea {
        PositionArea { x: mirror(self.x), ..self }
    }

    /// `flip-block`: top and bottom swap.
    pub fn flip_y(self) -> PositionArea {
        PositionArea { y: mirror(self.y), ..self }
    }

    /// `flip-start`: the axes swap (top with left, bottom with right).
    pub fn swap(self) -> PositionArea {
        PositionArea { x: self.y, y: self.x }
    }
}

/// The self-alignment of a positioned node in one axis (`justify-self`,
/// `align-self`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelfAlign {
    /// `normal` (`auto`): stretch with two insets, else toward the inset
    /// that is set; with `position-area` toward the anchor.
    #[default]
    Normal,
    Start,
    End,
    Center,
    Stretch,
    /// Centered on the default anchor.
    AnchorCenter,
}

impl SelfAlign {
    /// The alignment of the layout's value (`anchor_center`: the CSS value
    /// is `anchor-center`, which the layout does not know).
    pub fn of(a: rf_layout::AlignSelf, anchor_center: bool) -> SelfAlign {
        use rf_layout::AlignSelf as A;
        match a {
            _ if anchor_center => SelfAlign::AnchorCenter,
            A::Auto | A::LastBaseline => SelfAlign::Normal,
            A::FlexStart | A::Baseline | A::SelfStart | A::Left => SelfAlign::Start,
            A::FlexEnd | A::SelfEnd | A::Right => SelfAlign::End,
            A::Center => SelfAlign::Center,
            A::Stretch => SelfAlign::Stretch,
        }
    }

    /// A CSS value of `align-self` or `justify-self` (the web's or renderfi's names).
    fn parse(s: &str) -> Option<SelfAlign> {
        Some(match s.trim() {
            "auto" | "normal" => SelfAlign::Normal,
            "start" | "self-start" | "flex-start" | "left" | "top" | "baseline" | "first baseline" => SelfAlign::Start,
            "end" | "self-end" | "flex-end" | "right" | "bottom" | "last baseline" => SelfAlign::End,
            "center" => SelfAlign::Center,
            "stretch" => SelfAlign::Stretch,
            "anchor-center" => SelfAlign::AnchorCenter,
            _ => return None,
        })
    }

    /// Start and end swap.
    pub fn flip(self) -> SelfAlign {
        match self {
            SelfAlign::Start => SelfAlign::End,
            SelfAlign::End => SelfAlign::Start,
            a => a,
        }
    }
}

/// `flip-block` of `position-try-fallbacks`: top and bottom swap.
pub const FLIP_BLOCK: u8 = 1;
/// `flip-inline`: left and right swap.
pub const FLIP_INLINE: u8 = 2;
/// `flip-start`: the block start (top) swaps with the inline start (left),
/// and the end sides with each other; widths swap with heights.
pub const FLIP_START: u8 = 4;

/// One entry of `position-try-fallbacks`.
#[derive(Clone, Debug, PartialEq)]
pub struct TryOption {
    /// The flips (bits [`FLIP_BLOCK`], [`FLIP_INLINE`], [`FLIP_START`]),
    /// applied after the rule.
    pub flips: u8,
    /// The name of an `@position-try` rule (with its `--`). The engine
    /// reads its values ([`TryPlace::read`]); without such a rule the
    /// entry is left out.
    pub rule: Option<Arc<str>>,
    /// A `position-area` value in the list.
    pub area: Option<PositionArea>,
}

impl TryOption {
    /// `position-try-fallbacks`: `none` (an empty list) or a comma list.
    /// `None`: it cannot be read.
    pub fn parse_list(s: &str, rtl: bool) -> Option<Vec<TryOption>> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("none") || s.is_empty() {
            return Some(Vec::new());
        }
        s.split(',')
            .map(|part| {
                let part = part.trim();
                let mut opt = TryOption { flips: 0, rule: None, area: None };
                let mut other = false;
                for w in part.split_ascii_whitespace() {
                    match w.to_ascii_lowercase().as_str() {
                        "flip-block" if opt.flips & FLIP_BLOCK == 0 => opt.flips |= FLIP_BLOCK,
                        "flip-inline" if opt.flips & FLIP_INLINE == 0 => opt.flips |= FLIP_INLINE,
                        "flip-start" if opt.flips & FLIP_START == 0 => opt.flips |= FLIP_START,
                        _ if name_of(w).is_some() && opt.rule.is_none() => opt.rule = Some(w.into()),
                        _ => other = true,
                    }
                }
                if other {
                    // a `position-area` value, alone
                    if opt.flips != 0 || opt.rule.is_some() {
                        return None;
                    }
                    opt.area = Some(PositionArea::parse(part, rtl)??);
                }
                Some(opt)
            })
            .collect()
    }
}

/// `position-try-order`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TryOrder {
    /// As written.
    #[default]
    Normal,
    /// The place with the widest containing block first (also `most-inline-size`).
    MostWidth,
    /// The place with the tallest containing block first (also `most-block-size`).
    MostHeight,
}

/// `position-visibility: anchors-visible`.
pub const VISIBLE_ANCHORS: u8 = 1;
/// `position-visibility: no-overflow`.
pub const VISIBLE_NO_OVERFLOW: u8 = 2;

/// `position-visibility` as bits. `None`: it cannot be read.
pub fn parse_visibility(s: &str) -> Option<u8> {
    let mut bits = 0;
    for w in s.split_ascii_whitespace() {
        bits |= match w.to_ascii_lowercase().as_str() {
            "always" => 0,
            "anchors-visible" => VISIBLE_ANCHORS,
            "no-overflow" => VISIBLE_NO_OVERFLOW,
            // (the third value of the spec, not in browsers: as anchors-visible)
            "anchors-valid" => VISIBLE_ANCHORS,
            _ => return None,
        };
    }
    Some(bits)
}

/// The names of `anchor-name` or `anchor-scope`. `None`: it cannot be read.
/// `none` is an empty list; `all` (`anchor-scope` only) is `Some([0])`.
pub fn parse_names(s: &str, all: bool) -> Option<Box<[u32]>> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("none") || s.is_empty() {
        return Some(Box::new([]));
    }
    if all && s.eq_ignore_ascii_case("all") {
        return Some(Box::new([0]));
    }
    s.split(',').map(name_of).collect()
}

/// The values of one `@position-try` rule: the insets, margins, sizes,
/// self-alignment, `position-anchor` and `position-area` it sets (`None`:
/// it does not set that one: the node's own value holds).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TryPlace {
    /// top, right, bottom, left
    pub inset: [Option<AnchorLen>; 4],
    /// top, right, bottom, left
    pub margin: [Option<AnchorLen>; 4],
    /// width, height, min-width, min-height, max-width, max-height
    pub size: [Option<AnchorLen>; 6],
    pub justify: Option<SelfAlign>,
    pub align: Option<SelfAlign>,
    pub anchor: Option<PositionAnchor>,
    pub area: Option<Option<PositionArea>>,
}

impl TryPlace {
    /// Read the declarations of a rule (longhands, as the CSS parser gives
    /// them). Values that cannot be read are left out.
    pub fn read<'a>(decls: impl Iterator<Item = (&'a str, &'a str)>, env: &LenEnv, rtl: bool) -> TryPlace {
        let mut p = TryPlace::default();
        let (start, end) = if rtl { (1, 3) } else { (3, 1) };
        for (name, value) in decls {
            let len = || AnchorLen::parse(value, env);
            match name {
                "top" => p.inset[0] = len(),
                "right" => p.inset[1] = len(),
                "bottom" => p.inset[2] = len(),
                "left" => p.inset[3] = len(),
                "inset-inline-start" => p.inset[start] = len(),
                "inset-inline-end" => p.inset[end] = len(),
                "margin-top" => p.margin[0] = len(),
                "margin-right" => p.margin[1] = len(),
                "margin-bottom" => p.margin[2] = len(),
                "margin-left" => p.margin[3] = len(),
                "margin-inline-start" => p.margin[start] = len(),
                "margin-inline-end" => p.margin[end] = len(),
                "width" => p.size[0] = len(),
                "height" => p.size[1] = len(),
                "min-width" => p.size[2] = len(),
                "min-height" => p.size[3] = len(),
                "max-width" => p.size[4] = len(),
                "max-height" => p.size[5] = len(),
                "justify-self" => p.justify = SelfAlign::parse(value),
                "align-self" => p.align = SelfAlign::parse(value),
                "position-anchor" => p.anchor = PositionAnchor::parse(value),
                "position-area" => p.area = PositionArea::parse(value, rtl),
                _ => {}
            }
        }
        p
    }
}

/// The anchor values of a node's style ([`crate::style::ComputedStyle::anchor`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnchorStyle {
    /// `anchor-name` ([`name_of`]).
    pub names: Box<[u32]>,
    /// `anchor-scope`: empty for `none`, `[0]` for `all`.
    pub scope: Box<[u32]>,
    /// `position-anchor`.
    pub default: PositionAnchor,
    /// The insets (top, right, bottom, left) that hold anchor functions.
    /// The layout style has `auto` there.
    pub inset: [Option<Arc<AnchorExpr>>; 4],
    /// The margins (top, right, bottom, left) that hold `anchor-size()`.
    pub margin: [Option<Arc<AnchorExpr>>; 4],
    /// width, height, min-width, min-height, max-width, max-height that
    /// hold `anchor-size()`.
    pub size: [Option<Arc<AnchorExpr>>; 6],
    /// `anchor-center`: bit 1 for `justify-self`, bit 2 for `align-self`.
    pub center: u8,
    /// `position-area`.
    pub area: Option<PositionArea>,
    /// `position-try-fallbacks`.
    pub tries: Vec<TryOption>,
    pub order: TryOrder,
    /// `position-visibility` ([`VISIBLE_ANCHORS`], [`VISIBLE_NO_OVERFLOW`]).
    pub visibility: u8,
}

impl AnchorStyle {
    /// Does an anchor place the node (when it is absolutely or fixed
    /// positioned)? Anchor functions, `position-area`, `anchor-center`,
    /// fallbacks or `position-visibility`.
    pub fn places(&self) -> bool {
        self.inset.iter().chain(&self.margin).chain(&self.size).any(Option::is_some) || self.center != 0 || self.area.is_some() || !self.tries.is_empty() || self.visibility != 0
    }

    /// Is it all at its defaults (the same as no anchor style)?
    pub fn is_default(&self) -> bool {
        *self == AnchorStyle::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(s: &str) -> PositionArea {
        PositionArea::parse(s, false).unwrap().unwrap()
    }

    #[test]
    fn position_area_keywords_take_their_axes() {
        assert_eq!(area("top"), PositionArea { x: (0, 2), y: (0, 0) });
        assert_eq!(area("left"), PositionArea { x: (0, 0), y: (0, 2) });
        assert_eq!(area("bottom span-right"), PositionArea { x: (1, 2), y: (2, 2) });
        assert_eq!(area("span-left top"), PositionArea { x: (0, 1), y: (0, 0) });
        assert_eq!(area("center"), PositionArea { x: (1, 1), y: (1, 1) });
        assert_eq!(area("start end"), PositionArea { x: (2, 2), y: (0, 0) });
        assert_eq!(area("span-all bottom"), PositionArea { x: (0, 2), y: (2, 2) });
        assert_eq!(area("block-end inline-start"), PositionArea { x: (0, 0), y: (2, 2) });
        assert_eq!(area("center right"), PositionArea { x: (2, 2), y: (1, 1) });
        assert_eq!(PositionArea::parse("inline-start", true).unwrap().unwrap().x, (2, 2));
        assert_eq!(PositionArea::parse("none", false), Some(None));
        assert_eq!(PositionArea::parse("left right", false), None);
        assert_eq!(PositionArea::parse("middle", false), None);
        assert_eq!(area("top").flip_y(), area("bottom"));
        assert_eq!(area("left top").swap(), area("left top"));
        assert_eq!(area("right top").swap(), area("left bottom"));
    }

    #[test]
    fn fallbacks_read_flips_rules_and_areas() {
        let l = TryOption::parse_list("flip-block, flip-inline flip-block, --wide, --wide flip-start, bottom span-left", false).unwrap();
        assert_eq!(l.len(), 5);
        assert_eq!(l[0].flips, FLIP_BLOCK);
        assert_eq!(l[1].flips, FLIP_BLOCK | FLIP_INLINE);
        assert_eq!(l[2].rule.as_deref(), Some("--wide"));
        assert_eq!((l[3].rule.as_deref(), l[3].flips), (Some("--wide"), FLIP_START));
        assert_eq!(l[4].area, Some(area("bottom span-left")));
        assert_eq!(TryOption::parse_list("none", false), Some(Vec::new()));
        assert_eq!(TryOption::parse_list("flip-sideways", false), None);
        assert_eq!(TryOption::parse_list("flip-block top", false), None);
    }

    #[test]
    fn names_and_visibility() {
        assert_eq!(parse_names("--a, --b", false).unwrap().len(), 2);
        assert_eq!(parse_names("none", false).unwrap().len(), 0);
        assert_eq!(parse_names("all", true).as_deref(), Some(&[0][..]));
        assert_eq!(parse_names("a", false), None);
        assert_eq!(parse_visibility("anchors-visible no-overflow"), Some(VISIBLE_ANCHORS | VISIBLE_NO_OVERFLOW));
        assert_eq!(parse_visibility("sometimes"), None);
        assert_eq!(PositionAnchor::parse("--a"), Some(PositionAnchor::Name(name_of("--a").unwrap())));
    }
}
