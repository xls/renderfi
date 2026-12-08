//! Private layout implementation behind [`crate::compute_layout`].
//!
//! Structure:
//! - [`Ctx::compute`] sizes (and in `Mode::Layout` also lays out) one node
//!   under a set of constraints. Results are cached per node and exact
//!   constraints in a [`LayoutCache`] (`algo/cache.rs`): every node is
//!   measured a bounded number of times regardless of nesting depth, and a
//!   cache kept between calls makes the next layout visit only what changed.
//! - Leaves (no children) are sized through [`LayoutTree::measure`].
//! - Containers run one layout mode: flexbox ([`Ctx::flex`] in this file,
//!   modelled on CSS Flexbox Level 1 section 9), block flow (`algo/block.rs`)
//!   or grid (`algo/grid.rs`).
//! - The parts all modes share live in this file: the box model ([`Frame`],
//!   [`box_edges`], [`node_sizes`], [`margins`]), min/max clamping, the
//!   measure cache, alignment helpers, absolute positioning and the
//!   content-size bookkeeping ([`Extent`], [`Ctx::finish`]).
//!
//! Sizing model: `size`, `min_size`, `max_size` and `flex_basis` refer to the
//! **border box** (`box-sizing: border-box`, as in Yoga/Taffy/React Native).

mod block;
mod cache;
mod grid;
mod multicol;

pub use cache::{LayoutCache, LayoutCounters};

use crate::{
    AlignContent, AlignItems, AlignSelf, AvailableSpace, Break, Dimension, Display, Edges, FlexDirection, FlexWrap, Fragment,
    JustifyContent, Layout, LayoutTree, Overflow, Position, Rect, Size, Style, Writing,
};
use AvailableSpace::{Definite, MaxContent, MinContent};

/// The style the layout works with: the one in the frame of the parent
/// when the box is in or next to a vertical writing mode (see
/// [`Style::oriented`]), else the style itself.
pub(crate) trait Framed: LayoutTree {
    #[inline]
    fn st(&self, node: Self::NodeId) -> &Style {
        let s = self.style(node);
        match &s.oriented {
            Some(o) => &o.outer,
            None => s,
        }
    }

    /// The parent lays out in a turned frame: rects and content sizes of
    /// the layout are turned back for the tree (see [`crate::Oriented::placed`]).
    #[inline]
    fn placed(&self, node: Self::NodeId) -> bool {
        self.style(node).oriented.as_ref().is_some_and(|o| o.placed)
    }
}

impl<T: LayoutTree + ?Sized> Framed for T {}

/// A layout with x and y (and width and height) traded: from a turned
/// frame to the tree's, and back.
fn turn(l: Layout) -> Layout {
    let r = l.rect;
    Layout { rect: Rect { x: r.y, y: r.x, width: r.height, height: r.width }, content_size: swap(l.content_size) }
}

fn swap<T>(s: Size<T>) -> Size<T> {
    Size { width: s.height, height: s.width }
}

/// The bits of the width and the height (1 and 2) traded; the others kept.
fn swap_bits(b: u8) -> u8 {
    b & !3 | (b & 1) << 1 | (b & 2) >> 1
}

// ---------------------------------------------------------------------------
// Inputs / outputs
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Only compute the border-box size (cached).
    Measure,
    /// Compute size and write layouts of all descendants (not cached; runs once per node).
    Layout,
}

#[derive(Clone, Copy)]
pub(super) struct Inputs {
    /// Border-box sizes already fixed by the parent.
    known: Size<Option<f32>>,
    /// Size of the containing block's content box (percentage base).
    parent: Size<Option<f32>>,
    /// Space available to this node's border box (margins already subtracted).
    avail: Size<AvailableSpace>,
    /// Ignore the node's own specified `size` on these axes (bit 1 = width,
    /// bit 2 = height). Used for the content-size suggestion of the automatic
    /// minimum size, which measures content regardless of the specified size.
    ignore_size: u8,
    /// Axes (bit 1 = width, bit 2 = height) whose `known` size was derived from
    /// the node's own content (e.g. the auto height of a row, then stretched).
    /// Such sizes are not definite in the CSS sense: they are not used as a
    /// percentage base or for definite-cross-size stretching of children.
    /// Only set in `Mode::Layout`; measure inputs always use 0.
    indefinite: u8,
    /// The parent is a block flow, so margins of this node's first and last
    /// children may collapse through its top and bottom edges. Only kept for
    /// block containers (see `Ctx::compute`).
    collapse: bool,
    /// The caller wants `Output::baseline`. Such a result counts as coming
    /// from the content, also when the size is fixed.
    baseline: bool,
    mode: Mode,
}

const NONE: Size<Option<f32>> = Size { width: None, height: None };

impl Inputs {
    /// Plain measure-mode inputs.
    fn measure(known: Size<Option<f32>>, parent: Size<Option<f32>>, avail: Size<AvailableSpace>) -> Inputs {
        Inputs { known, parent, avail, ignore_size: 0, indefinite: 0, collapse: false, baseline: false, mode: Mode::Measure }
    }
}

/// A set of adjoining vertical margins that collapse into one (CSS 2.1
/// section 8.3.1). The result is the largest positive margin plus the most
/// negative one.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Collapse {
    pos: f32,
    neg: f32,
}

impl Collapse {
    const ZERO: Collapse = Collapse { pos: 0.0, neg: 0.0 };
    fn of(m: f32) -> Collapse {
        Collapse { pos: m.max(0.0), neg: m.min(0.0) }
    }
    fn join(self, o: Collapse) -> Collapse {
        Collapse { pos: self.pos.max(o.pos), neg: self.neg.min(o.neg) }
    }
    fn value(self) -> f32 {
        self.pos + self.neg
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Output {
    pub(super) size: Size<f32>,
    content: Size<f32>,
    /// Block flow only: margins of the first / last children that collapse
    /// through this box's top / bottom edge (the box's own margins are not
    /// included). The parent block joins them with this box's margins.
    top: Collapse,
    bottom: Collapse,
    /// Block flow only: the box is empty, so its top and bottom margins
    /// collapse together (`top == bottom` then holds everything inside).
    through: bool,
    /// The size came from the constraints and the node's own style alone:
    /// no child and no measured content had a say in it.
    fixed: bool,
    /// The first baseline, from the top of the border box. Only set when
    /// the inputs asked for it.
    baseline: f32,
}

impl Output {
    pub(super) const ZERO: Output = Output {
        size: Size { width: 0.0, height: 0.0 },
        content: Size { width: 0.0, height: 0.0 },
        top: Collapse::ZERO,
        bottom: Collapse::ZERO,
        through: false,
        fixed: false,
        baseline: 0.0,
    };
    fn sized(size: Size<f32>) -> Output {
        Output { size, ..Output::ZERO }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const EPS: f32 = 1e-3;

#[inline]
/// A node with `display: contents` that has no box in the layout: it
/// lends its children to its parent, or it is a leaf with nothing of its
/// own to show (a container whose children are left out keeps its box).
pub(crate) fn lends<T: LayoutTree>(tree: &T, node: T::NodeId) -> bool {
    tree.style(node).display == Display::Contents && (tree.child_count(node) > 0 || !(tree.has_content(node) || tree.left_out(node)))
}

fn finite(v: f32) -> Option<f32> {
    v.is_finite().then_some(v)
}
#[inline]
fn san(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}
#[inline]
fn san_avail(a: AvailableSpace) -> AvailableSpace {
    match a {
        Definite(v) if v.is_finite() => Definite(v.max(0.0)),
        Definite(_) => MaxContent,
        o => o,
    }
}
#[inline]
fn definite(a: AvailableSpace) -> Option<f32> {
    match a {
        Definite(v) if v.is_finite() => Some(v),
        _ => None,
    }
}
#[inline]
fn sub_avail(a: AvailableSpace, d: f32) -> AvailableSpace {
    match a {
        Definite(v) => Definite((v - d).max(0.0)),
        o => o,
    }
}
#[inline]
fn resolve(d: Dimension, base: Option<f32>) -> Option<f32> {
    match d {
        Dimension::Px(v) => finite(v),
        Dimension::Percent(p) => base.and_then(|b| finite(b * p / 100.0)),
        Dimension::Calc(p, v) => base.and_then(|b| finite(b * p / 100.0 + v)),
        Dimension::Expr(id) => base.and_then(|b| crate::expr::eval(id, b)).and_then(finite),
        Dimension::Auto | Dimension::MinContent | Dimension::MaxContent | Dimension::FitContent => None,
    }
}
/// CSS clamp: max is applied first, then min wins.
#[inline]
fn clamp(v: f32, min: Option<f32>, max: Option<f32>) -> f32 {
    let mut v = v;
    if let Some(m) = max {
        v = v.min(m);
    }
    if let Some(m) = min {
        v = v.max(m);
    }
    v
}
/// The size of a replaced element whose width and height are both `auto`:
/// its natural size `(w, h)` (above 0) within the min and max sizes of `s`
/// (border box), keeping the ratio where it can (the table of CSS 2 10.4).
/// `(w, h)` is the box less `pb` (the content box: `pb` is the padding and
/// border; the border box: `pb` is 0). Returns the border box.
fn keep_ratio((w, h): (f32, f32), s: &Sizes, pb: Size<f32>) -> (f32, f32) {
    let inner = |v: Option<f32>, p: f32| v.map(|v| (v - p).max(0.0));
    let min_w = inner(s.min.width, pb.width).unwrap_or(0.0);
    let min_h = inner(s.min.height, pb.height).unwrap_or(0.0);
    // (a max below the min is the min)
    let max_w = inner(s.max.width, pb.width).map_or(f32::INFINITY, |m| m.max(min_w));
    let max_h = inner(s.max.height, pb.height).map_or(f32::INFINITY, |m| m.max(min_h));
    let (cw, ch) = match (w > max_w, w < min_w, h > max_h, h < min_h) {
        (true, _, true, _) if max_w / w <= max_h / h => (max_w, min_h.max(max_w * h / w)),
        (true, _, true, _) => (min_w.max(max_h * w / h), max_h),
        (_, true, _, true) if min_w / w <= min_h / h => (max_w.min(min_h * w / h), min_h),
        (_, true, _, true) => (min_w, max_h.min(min_w * h / w)),
        (_, true, true, _) => (min_w, max_h),
        (true, _, _, true) => (max_w, min_h),
        (true, ..) => (max_w, min_h.max(max_w * h / w)),
        (_, true, ..) => (min_w, max_h.min(min_w * h / w)),
        (_, _, true, _) => (min_w.max(max_h * w / h), max_h),
        (_, _, _, true) => (max_w.min(min_h * w / h), min_h),
        _ => (w, h),
    };
    (cw + pb.width, ch + pb.height)
}

#[inline]
fn ratio(style: &Style) -> Option<f32> {
    style.aspect_ratio.filter(|a| a.is_finite() && *a > 0.0)
}
#[inline]
fn main<T: Copy>(row: bool, s: Size<T>) -> T {
    if row { s.width } else { s.height }
}
#[inline]
fn cross<T: Copy>(row: bool, s: Size<T>) -> T {
    if row { s.height } else { s.width }
}
#[inline]
fn from_mc<T>(row: bool, m: T, c: T) -> Size<T> {
    if row { Size { width: m, height: c } } else { Size { width: c, height: m } }
}
#[inline]
fn hsum(e: &Edges<f32>) -> f32 {
    e.left + e.right
}
#[inline]
fn vsum(e: &Edges<f32>) -> f32 {
    e.top + e.bottom
}

/// Padding and border of a box, and their sums per axis.
struct Bx {
    pad: Edges<f32>,
    bor: Edges<f32>,
    /// Padding + border per axis.
    pb: Size<f32>,
}

impl Bx {
    /// Offset of the content box from the border-box origin.
    fn left(&self) -> f32 {
        self.bor.left + self.pad.left
    }
    fn top(&self) -> f32 {
        self.bor.top + self.pad.top
    }
}

/// Padding (percent of containing block width, as in CSS) and border widths.
fn box_edges(style: &Style, base_w: Option<f32>) -> Bx {
    let p = |d: Dimension| resolve(d, base_w).unwrap_or(0.0).max(0.0);
    let b = |v: f32| san(v).max(0.0);
    let pad = Edges {
        top: p(style.padding.top),
        right: p(style.padding.right),
        bottom: p(style.padding.bottom),
        left: p(style.padding.left),
    };
    let bor = Edges {
        top: b(style.border.top),
        right: b(style.border.right),
        bottom: b(style.border.bottom),
        left: b(style.border.left),
    };
    let pb = Size { width: hsum(&pad) + hsum(&bor), height: vsum(&pad) + vsum(&bor) };
    Bx { pad, bor, pb }
}

impl Style {
    /// The padding and the border of each axis together, with percentages
    /// of `base_w` (the width of the containing block).
    pub fn padding_border(&self, base_w: Option<f32>) -> Size<f32> {
        box_edges(self, base_w).pb
    }
}

/// Margins resolved against the containing block width (CSS). Auto margins
/// are 0 in `v` and flagged in `auto`.
#[derive(Clone, Copy)]
struct Margins {
    v: Edges<f32>,
    auto: Edges<bool>,
}

fn margins(style: &Style, base_w: Option<f32>) -> Margins {
    let r = |d: Dimension| match d {
        Dimension::Auto => (0.0, true),
        d => (resolve(d, base_w).unwrap_or(0.0), false),
    };
    let (t, r_, b, l) = (r(style.margin.top), r(style.margin.right), r(style.margin.bottom), r(style.margin.left));
    Margins {
        v: Edges { top: t.0, right: r_.0, bottom: b.0, left: l.0 },
        auto: Edges { top: t.1, right: r_.1, bottom: b.1, left: l.1 },
    }
}

/// `align-self` / `justify-self` resolved against the parent's `*-items`.
fn self_align(own: AlignSelf, parent: AlignItems) -> AlignItems {
    match own {
        AlignSelf::Auto | AlignSelf::LastBaseline => parent,
        AlignSelf::FlexStart | AlignSelf::SelfStart | AlignSelf::Left => AlignItems::FlexStart,
        AlignSelf::FlexEnd | AlignSelf::SelfEnd | AlignSelf::Right => AlignItems::FlexEnd,
        AlignSelf::Center => AlignItems::Center,
        AlignSelf::Stretch => AlignItems::Stretch,
        AlignSelf::Baseline => AlignItems::Baseline,
    }
}

/// Place one box inside `free` extra space along one axis. Auto margins take
/// the free space first (CSS), otherwise `align` decides. Returns (offset
/// before the margin box, extra start margin, extra end margin).
fn align_box(free: f32, align: AlignItems, auto_s: bool, auto_e: bool) -> (f32, f32, f32) {
    if auto_s || auto_e {
        if free <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        return match (auto_s, auto_e) {
            (true, true) => (0.0, free / 2.0, free / 2.0),
            (true, false) => (0.0, free, 0.0),
            _ => (0.0, 0.0, free),
        };
    }
    match align {
        AlignItems::FlexStart | AlignItems::Stretch | AlignItems::Baseline => (0.0, 0.0, 0.0),
        AlignItems::FlexEnd => (free, 0.0, 0.0),
        AlignItems::Center => (free / 2.0, 0.0, 0.0),
    }
}

/// `align-content` as a plain distribution of free space (`Stretch` must be
/// handled by the caller first; afterwards it packs at the start).
fn content_distribution(ac: AlignContent) -> JustifyContent {
    match ac {
        AlignContent::FlexStart | AlignContent::Stretch => JustifyContent::FlexStart,
        AlignContent::FlexEnd => JustifyContent::FlexEnd,
        AlignContent::Center => JustifyContent::Center,
        AlignContent::SpaceBetween => JustifyContent::SpaceBetween,
        AlignContent::SpaceAround => JustifyContent::SpaceAround,
    }
}

/// Available cross space offered to an item while measuring it. In a row
/// container the cross axis is the block axis: an item's content height never
/// depends on the available height (only on definite sizes), so offer
/// max-content. This keeps measure and layout passes on the same cache keys.
fn item_cross_avail(row: bool, cross_avail: AvailableSpace, margins: f32) -> AvailableSpace {
    if row { MaxContent } else { sub_avail(cross_avail, margins) }
}

/// Which containing-block axes a node's own style resolves percentages against
/// (size/min/max per axis; padding always against the width).
fn percent_bases(style: &Style) -> (bool, bool) {
    let p = |d: Dimension| matches!(d, Dimension::Percent(_) | Dimension::Calc(..) | Dimension::Expr(_));
    let pad = &style.padding;
    let w = p(style.size.width)
        || p(style.min_size.width)
        || p(style.max_size.width)
        || p(pad.left)
        || p(pad.right)
        || p(pad.top)
        || p(pad.bottom);
    let h = p(style.size.height) || p(style.min_size.height) || p(style.max_size.height);
    (w, h)
}

struct Sizes {
    size: Size<Option<f32>>,
    min: Size<Option<f32>>,
    max: Size<Option<f32>>,
}

/// The border-box sizes of a node's content that its `min_size` and
/// `max_size` ask for (`MinContent`, `MaxContent`, `FitContent`), found by
/// measuring the node (see `Ctx::content_limits`).
#[derive(Clone, Copy)]
struct ContentLimits {
    min: Size<Option<f32>>,
    max: Size<Option<f32>>,
}

/// `ignore_size` bit: the content sizes in `min_size` and `max_size` count
/// as `Auto` (set while they are measured).
const IGNORE_LIMITS: u8 = 4;

/// The node's `min_size` or `max_size` asks for a size of its content.
fn has_content_limits(style: &Style) -> bool {
    style.min_size.width.is_intrinsic() || style.min_size.height.is_intrinsic() || style.max_size.width.is_intrinsic() || style.max_size.height.is_intrinsic()
}

/// Resolve a node's own border-box size from `known` / style / aspect ratio.
/// `limits`: the content sizes its min and max sizes ask for (without
/// them those count as `Auto`).
fn node_sizes(style: &Style, known: Size<Option<f32>>, parent: Size<Option<f32>>, pb: Size<f32>, ignore: u8, limits: Option<&ContentLimits>) -> Sizes {
    // content-box: the style's sizes are without padding and border
    let (add_w, add_h) = if style.content_box { (pb.width, pb.height) } else { (0.0, 0.0) };
    let res = |d: Dimension, base: Option<f32>, add: f32| resolve(d, base).map(|v| v + add);
    // (a content size is a border-box size already)
    let limit = |d: Dimension, base: Option<f32>, add: f32, content: Option<f32>| if d.is_intrinsic() { content } else { res(d, base, add) };
    let (cmin, cmax) = limits.map_or((NONE, NONE), |l| (l.min, l.max));
    // (the content measured for a content limit: on that axis the box's
    // own min and max do not count, as its size does not: a
    // `min-width: max-content` box is as wide as its content, whatever
    // its `max-width`)
    let bounded = |bit: u8| ignore & IGNORE_LIMITS == 0 || ignore & bit == 0;
    let min = Size {
        width: limit(style.min_size.width, parent.width, add_w, cmin.width).filter(|_| bounded(1)),
        height: limit(style.min_size.height, parent.height, add_h, cmin.height).filter(|_| bounded(2)),
    };
    let max = Size {
        width: limit(style.max_size.width, parent.width, add_w, cmax.width).filter(|_| bounded(1)),
        height: limit(style.max_size.height, parent.height, add_h, cmax.height).filter(|_| bounded(2)),
    };
    let own = |d: Dimension, bit: u8| if ignore & bit != 0 { Dimension::Auto } else { d };
    let mut w =
        known.width.or_else(|| res(own(style.size.width, 1), parent.width, add_w).map(|v| clamp(v, min.width, max.width)));
    let mut h = known
        .height
        .or_else(|| res(own(style.size.height, 2), parent.height, add_h).map(|v| clamp(v, min.height, max.height)));
    if let Some(ar) = ratio(style).filter(|_| ignore & 3 == 0) {
        match (w, h) {
            (Some(w0), None) => h = Some(clamp(w0 / ar, min.height, max.height)),
            (None, Some(h0)) => w = Some(clamp(h0 * ar, min.width, max.width)),
            _ => {}
        }
    }
    Sizes { size: Size { width: w.map(|v| v.max(pb.width)), height: h.map(|v| v.max(pb.height)) }, min, max }
}

/// Box-model facts of a container that every layout mode needs.
struct Frame {
    bx: Bx,
    /// Own border-box size (known or specified), min and max.
    s: Sizes,
    /// Content-box size, when known.
    inner: Size<Option<f32>>,
    min_inner: Size<Option<f32>>,
    max_inner: Size<Option<f32>>,
    /// Space available to the content box.
    avail: Size<AvailableSpace>,
    /// Definite content-box size: the percentage base for the children.
    pct: Size<Option<f32>>,
}

impl Frame {
    fn new(style: &Style, inp: &Inputs, limits: Option<&ContentLimits>) -> Frame {
        let bx = box_edges(style, inp.parent.width);
        let pb = bx.pb;
        let s = node_sizes(style, inp.known, inp.parent, pb, inp.ignore_size, limits);
        let inner = |v: Option<f32>, p: f32| v.map(|v| (v - p).max(0.0));
        let inner_known = Size { width: inner(s.size.width, pb.width), height: inner(s.size.height, pb.height) };
        let min_inner = Size { width: inner(s.min.width, pb.width), height: inner(s.min.height, pb.height) };
        let max_inner = Size { width: inner(s.max.width, pb.width), height: inner(s.max.height, pb.height) };
        let avail_axis = |k: Option<f32>, a: AvailableSpace, mn: Option<f32>, mx: Option<f32>, p: f32| match k {
            Some(v) => Definite(v),
            None => match a {
                Definite(a) => Definite((clamp(a, mn, mx) - p).max(0.0)),
                o => o,
            },
        };
        let avail = Size {
            width: avail_axis(inner_known.width, inp.avail.width, s.min.width, s.max.width, pb.width),
            height: avail_axis(inner_known.height, inp.avail.height, s.min.height, s.max.height, pb.height),
        };
        // A specified size stays definite even if the parent flagged the axis.
        let mut styled_w = resolve(style.size.width, inp.parent.width).is_some();
        let mut styled_h = resolve(style.size.height, inp.parent.height).is_some();
        // A size worked out from a definite size through `aspect-ratio` is
        // definite too (CSS Sizing 4, 5.1: a flex item in a column, whose
        // height comes from its width, is a percentage base for its children)
        if ratio(style).is_some() && inp.ignore_size & 3 == 0 {
            let (w_def, h_def) = (styled_w || inp.indefinite & 1 == 0, styled_h || inp.indefinite & 2 == 0);
            if style.size.height == Dimension::Auto && w_def && s.size.width.is_some() {
                styled_h = true;
            } else if style.size.width == Dimension::Auto && h_def && s.size.height.is_some() {
                styled_w = true;
            }
        }
        let definite = |v: Option<f32>, bit: u8, styled: bool| v.filter(|_| styled || inp.indefinite & bit == 0);
        let pct =
            Size { width: definite(inner_known.width, 1, styled_w), height: definite(inner_known.height, 2, styled_h) };
        Frame { bx, s, inner: inner_known, min_inner, max_inner, avail, pct }
    }

    /// In measure mode a box whose size is already fixed needs no work
    /// (unless its baseline is wanted).
    fn early(&self, inp: &Inputs) -> Option<Output> {
        if inp.baseline {
            return None;
        }
        match (inp.mode, self.s.size.width, self.s.size.height) {
            (Mode::Measure, Some(width), Some(height)) => {
                Some(Output { fixed: true, ..Output::sized(Size { width, height }) })
            }
            _ => None,
        }
    }

    /// Final border-box size: the known size, else content size plus padding
    /// and border.
    fn outer(&self, inner: Size<f32>) -> Size<f32> {
        Size {
            width: self.s.size.width.unwrap_or(inner.width + self.bx.pb.width),
            height: self.s.size.height.unwrap_or(inner.height + self.bx.pb.height),
        }
    }
}

/// Furthest extent of the children, for `Layout::content_size` (CSS
/// scrollable overflow). Two parts: the in-flow bounds (`right`,
/// `bottom`: the margin boxes of the in-flow children where the layout put
/// them), which get the trailing padding of a scroll container, and the
/// rest (`over_*`): the border boxes of all children (of a child with a
/// transform, where it is drawn) and what sticks out of them. As in
/// Chromium, the padding does not go after the rest, and the margins of
/// an absolute child do not count.
struct Extent {
    right: f32,
    bottom: f32,
    over_right: f32,
    over_bottom: f32,
}

impl Extent {
    fn new(bx: &Bx) -> Extent {
        Extent { right: bx.left(), bottom: bx.top(), over_right: 0.0, over_bottom: 0.0 }
    }
    /// An in-flow child: its margin box.
    fn add(&mut self, x: f32, y: f32, size: Size<f32>, margin_right: f32, margin_bottom: f32) {
        self.right = self.right.max(x + size.width + margin_right);
        self.bottom = self.bottom.max(y + size.height + margin_bottom);
    }
    /// The rest: no padding after it.
    fn over(&mut self, r: Rect) {
        self.over_right = self.over_right.max(r.x + r.width);
        self.over_bottom = self.over_bottom.max(r.y + r.height);
    }
    /// Content size measured from the padding-box origin. A box that
    /// clips (a scroll container): the in-flow extent plus trailing
    /// padding, and the rest. A box that does not clip: all of it plus
    /// trailing padding (the parent takes the padding off again: see
    /// `Ctx::place`).
    fn content(&self, bx: &Bx, clips: bool) -> Size<f32> {
        let (width, height) = if clips {
            ((self.right + bx.pad.right).max(self.over_right), (self.bottom + bx.pad.bottom).max(self.over_bottom))
        } else {
            (self.right.max(self.over_right) + bx.pad.right, self.bottom.max(self.over_bottom) + bx.pad.bottom)
        };
        Size { width: (width - bx.bor.left).max(0.0), height: (height - bx.bor.top).max(0.0) }
    }
}

/// The bounds of the corners of `r` after the matrix `m` (16 numbers,
/// column by column, as CSS `matrix3d()`). A corner behind the eye of a
/// perspective (w <= 0) leaves `r` as it is.
pub fn transformed_bounds(m: &[f32; 16], r: Rect) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for (x, y) in [(r.x, r.y), (r.x + r.width, r.y), (r.x, r.y + r.height), (r.x + r.width, r.y + r.height)] {
        let w = m[3] * x + m[7] * y + m[15];
        if w <= 0.0 || !w.is_finite() {
            return r;
        }
        let (px, py) = ((m[0] * x + m[4] * y + m[12]) / w, (m[1] * x + m[5] * y + m[13]) / w);
        (x0, y0, x1, y1) = (x0.min(px), y0.min(py), x1.max(px), y1.max(py));
    }
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return r;
    }
    Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
}

fn content_size(content: Size<f32>) -> Size<f32> {
    Size { width: san(content.width).max(0.0), height: san(content.height).max(0.0) }
}

// ---------------------------------------------------------------------------
// Flex item bookkeeping
// ---------------------------------------------------------------------------

struct Item<N> {
    node: N,
    flex_basis: Dimension,
    size_m: Option<f32>,
    size_c: Option<f32>,
    min_m: Option<f32>,
    max_m: Option<f32>,
    min_c: Option<f32>,
    max_c: Option<f32>,
    min_m_auto: bool,
    pb_m: f32,
    pb_c: f32,
    /// Margins on the physical start/end side of the main and cross axes
    /// (left/right or top/bottom), auto margins resolved to 0 until aligned.
    ms: f32,
    me: f32,
    cs: f32,
    ce: f32,
    auto_ms: bool,
    auto_me: bool,
    auto_cs: bool,
    auto_ce: bool,
    align: AlignItems,
    grow: f32,
    shrink: f32,
    overflow_visible: bool,
    /// Cross size treated as known while measuring the main size.
    known_c: Option<f32>,
    basis: f32,
    basis_explicit: bool,
    min_main: f32,
    auto_min_pending: bool,
    hypo_m: f32,
    contrib: f32,
    target: f32,
    frozen: bool,
    viol: f32,
    hypo_c: f32,
    cross: f32,
    /// Flow offset of the margin box start within the line (from main-start).
    pos_m: f32,
    /// Cross offset of the margin box start from the content-box cross start.
    pos_c: f32,
    /// Added to a set `flex-basis`: padding and border with `content_box`.
    basis_add: f32,
    /// First baseline from the top of the border box (baseline items only).
    baseline: f32,
}

impl<N> Item<N> {
    #[inline]
    fn margin_m(&self) -> f32 {
        self.ms + self.me
    }
    #[inline]
    fn margin_c(&self) -> f32 {
        self.cs + self.ce
    }
    #[inline]
    fn factor(&self, growing: bool) -> f32 {
        if growing { self.grow } else { self.shrink }
    }
    /// The item sits on the baseline of its line (rows only: `make_item`
    /// turns `Baseline` into `FlexStart` in a column).
    #[inline]
    fn on_baseline(&self) -> bool {
        self.align == AlignItems::Baseline && !self.auto_cs && !self.auto_ce
    }
}

#[derive(Clone, Copy)]
struct Fc {
    row: bool,
    /// Definite content-box size: percentage base for the items.
    pct: Size<Option<f32>>,
    avail_inner: Size<AvailableSpace>,
}

fn make_item<N>(fc: &Fc, node: N, cs: &Style, align_items: AlignItems, limits: Option<&ContentLimits>) -> Item<N> {
    let row = fc.row;
    let base_w = fc.pct.width;
    let pb = box_edges(cs, base_w).pb;
    let s = node_sizes(cs, NONE, fc.pct, pb, 0, limits);
    let m = margins(cs, base_w);
    let (v, a) = (&m.v, &m.auto);
    let (ms, auto_ms, me, auto_me, cst, auto_cs, ce, auto_ce) = if row {
        (v.left, a.left, v.right, a.right, v.top, a.top, v.bottom, a.bottom)
    } else {
        (v.top, a.top, v.bottom, a.bottom, v.left, a.left, v.right, a.right)
    };
    let g = |v: f32| san(v).max(0.0);
    let align = match self_align(cs.align_self, align_items) {
        // a baseline is a line across a row
        AlignItems::Baseline if !row => AlignItems::FlexStart,
        // a size taken from the content is a size: no stretching
        AlignItems::Stretch if cross(row, cs.size).is_intrinsic() => AlignItems::FlexStart,
        a => a,
    };
    Item {
        node,
        flex_basis: cs.flex_basis,
        size_m: main(row, s.size),
        size_c: cross(row, s.size),
        min_m: main(row, s.min),
        max_m: main(row, s.max),
        min_c: cross(row, s.min),
        max_c: cross(row, s.max),
        min_m_auto: matches!(main(row, cs.min_size), Dimension::Auto),
        pb_m: main(row, pb),
        pb_c: cross(row, pb),
        ms,
        me,
        cs: cst,
        ce,
        auto_ms,
        auto_me,
        auto_cs,
        auto_ce,
        align,
        grow: g(cs.flex_grow),
        shrink: g(cs.flex_shrink),
        overflow_visible: cs.overflow == Overflow::Visible,
        known_c: None,
        basis: 0.0,
        basis_explicit: false,
        min_main: 0.0,
        auto_min_pending: false,
        hypo_m: 0.0,
        contrib: 0.0,
        target: 0.0,
        frozen: false,
        viol: 0.0,
        hypo_c: 0.0,
        cross: 0.0,
        pos_m: 0.0,
        pos_c: 0.0,
        basis_add: if cs.content_box { main(row, pb) } else { 0.0 },
        baseline: 0.0,
    }
}

/// (initial offset, extra space between items) for distributing `free` over `n` boxes.
fn distribute(mode: JustifyContent, free: f32, n: usize) -> (f32, f32) {
    let nf = n.max(1) as f32;
    match mode {
        JustifyContent::Normal | JustifyContent::FlexStart => (0.0, 0.0),
        JustifyContent::FlexEnd => (free, 0.0),
        JustifyContent::Center => (free / 2.0, 0.0),
        JustifyContent::SpaceBetween => {
            if free > 0.0 && n > 1 {
                (0.0, free / (n - 1) as f32)
            } else {
                (0.0, 0.0)
            }
        }
        JustifyContent::SpaceAround => {
            if free > 0.0 {
                (free / nf / 2.0, free / nf)
            } else {
                (free / 2.0, 0.0)
            }
        }
        JustifyContent::SpaceEvenly => {
            if free > 0.0 {
                (free / (nf + 1.0), free / (nf + 1.0))
            } else {
                (free / 2.0, 0.0)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The algorithm
// ---------------------------------------------------------------------------

struct Ctx<'t, T: LayoutTree> {
    /// Read-only during the computation, so styles can be borrowed without
    /// cloning; layouts are buffered in `out` and written back at the end.
    tree: &'t T,
    cache: &'t mut LayoutCache<T::NodeId>,
    out: Vec<(T::NodeId, Layout)>,
    /// The pieces of leaves broken across columns (see `multicol.rs`),
    /// written back after the layouts.
    frags: Vec<(T::NodeId, Vec<Fragment>)>,
    /// Where the layouts of the node being laid out start in `out`.
    out_from: usize,
    /// New content sizes of relayout boundaries laid out again (their
    /// rects stay): (node, content size, the place in `out` it goes to).
    contents: Vec<(T::NodeId, Size<f32>, usize)>,
    /// Lists for flex layouts, one set per level of nesting.
    flex_bufs: Vec<FlexBufs<T::NodeId>>,
    /// What grids lend their subgrids (see `grid.rs`).
    sub: grid::Subs<T::NodeId>,
}

/// The lists one flex layout works with (see `Ctx::flex`).
struct FlexBufs<N> {
    items: Vec<Item<N>>,
    lines: Vec<(usize, usize)>,
    line_cross: Vec<f32>,
    line_base: Vec<f32>,
    line_pos: Vec<f32>,
}

impl<N> Default for FlexBufs<N> {
    fn default() -> Self {
        FlexBufs { items: Vec::new(), lines: Vec::new(), line_cross: Vec::new(), line_base: Vec::new(), line_pos: Vec::new() }
    }
}

/// Run `f` on a computation over `tree` with `cache`, then write the layouts back.
fn run<T: LayoutTree>(tree: &mut T, cache: &mut LayoutCache<T::NodeId>, f: impl FnOnce(&mut Ctx<T>)) {
    let mut ctx = Ctx { tree: &*tree, cache, out: Vec::new(), frags: Vec::new(), out_from: 0, contents: Vec::new(), flex_bufs: Vec::new(), sub: Default::default() };
    f(&mut ctx);
    let (out, frags, contents) = (std::mem::take(&mut ctx.out), std::mem::take(&mut ctx.frags), std::mem::take(&mut ctx.contents));
    // (a content size goes on the rect the node has at that point: written
    // before it, a new one may come after it)
    let mut contents = contents.into_iter().peekable();
    for (i, (node, layout)) in out.into_iter().enumerate() {
        while let Some((n, content_size)) = contents.next_if(|c| c.2 <= i).map(|c| (c.0, c.1)) {
            set_content(tree, n, content_size);
        }
        tree.set_layout(node, if tree.placed(node) { turn(layout) } else { layout });
    }
    for (n, content_size, _) in contents {
        set_content(tree, n, content_size);
    }
    for (node, list) in frags {
        tree.set_fragments(node, &list);
    }
}

/// Give `node` the content size `content` (in the frame of its parent),
/// keeping its rect.
fn set_content<T: LayoutTree>(tree: &mut T, n: T::NodeId, content: Size<f32>) {
    if let Some(l) = tree.layout(n) {
        let content_size = if tree.placed(n) { swap(content) } else { content };
        tree.set_layout(n, Layout { content_size, ..l });
    }
}

fn san_size(a: Size<AvailableSpace>) -> Size<AvailableSpace> {
    Size { width: san_avail(a.width), height: san_avail(a.height) }
}

pub(crate) fn compute_root<T: LayoutTree>(
    tree: &mut T,
    root: T::NodeId,
    available: Size<AvailableSpace>,
    cache: &mut LayoutCache<T::NodeId>,
) {
    cache.trim();
    cache.set_viewport(Size { width: definite(available.width).unwrap_or(0.0), height: definite(available.height).unwrap_or(0.0) });
    run(tree, cache, |ctx| {
        // first the nodes that may have kept their sizes: where one did,
        // nothing above it is looked at
        if !ctx.cache.checks.is_empty() {
            ctx.checks();
        }
        let roots = std::mem::take(&mut ctx.cache.roots);
        ctx.root(root, san_size(available));
        // (a boundary may add its parent: see `Ctx::boundary`)
        let (mut roots, mut i) = (roots, 0);
        while let Some(&r) = roots.get(i) {
            roots.extend(ctx.boundary(r));
            i += 1;
        }
    });
}

pub(crate) fn compute_sized<T: LayoutTree>(
    tree: &mut T,
    root: T::NodeId,
    size: Size<f32>,
    parent: Size<Option<f32>>,
    fixed: Size<f32>,
    cache: &mut LayoutCache<T::NodeId>,
) {
    // a fixed node below is placed against the window's space
    cache.set_viewport(Size { width: san(fixed.width).max(0.0), height: san(fixed.height).max(0.0) });
    run(tree, cache, |ctx| {
        if ctx.tree.st(root).display == Display::None {
            ctx.hide(root);
            return;
        }
        // (in the frame of the root's parent: turned when that is vertical)
        let (size, parent) = if ctx.tree.placed(root) { (swap(size), swap(parent)) } else { (size, parent) };
        let known = Size { width: Some(san(size.width).max(0.0)), height: Some(san(size.height).max(0.0)) };
        let avail = Size { width: Definite(known.width.unwrap()), height: Definite(known.height.unwrap()) };
        let out = ctx.compute(root, Inputs { mode: Mode::Layout, ..Inputs::measure(known, parent, avail) });
        ctx.set(root, 0.0, 0.0, out.size, out.content);
    });
}

pub(crate) fn measure_node<T: LayoutTree>(
    tree: &T,
    node: T::NodeId,
    available: Size<AvailableSpace>,
    cache: &mut LayoutCache<T::NodeId>,
) -> Size<f32> {
    if tree.st(node).display == Display::None {
        return Size::default();
    }
    let placed = tree.placed(node);
    let available = san_size(if placed { swap(available) } else { available });
    let parent = Size { width: definite(available.width), height: definite(available.height) };
    let mut ctx = Ctx { tree, cache, out: Vec::new(), frags: Vec::new(), out_from: 0, contents: Vec::new(), flex_bufs: Vec::new(), sub: Default::default() };
    let size = ctx.compute(node, Inputs::measure(NONE, parent, available)).size;
    let size = if placed { swap(size) } else { size };
    Size { width: san(size.width).max(0.0), height: san(size.height).max(0.0) }
}

pub(crate) fn measure_known<T: LayoutTree>(
    tree: &T,
    node: T::NodeId,
    known: Size<Option<f32>>,
    parent: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    cache: &mut LayoutCache<T::NodeId>,
) -> Size<f32> {
    if tree.style(node).display == Display::None {
        return Size::default();
    }
    let known = Size { width: known.width.map(|v| san(v).max(0.0)), height: known.height.map(|v| san(v).max(0.0)) };
    let mut ctx = Ctx { tree, cache, out: Vec::new(), frags: Vec::new(), out_from: 0, contents: Vec::new(), flex_bufs: Vec::new(), sub: Default::default() };
    let size = ctx.compute(node, Inputs::measure(known, parent, san_size(available))).size;
    Size { width: san(size.width).max(0.0), height: san(size.height).max(0.0) }
}

impl<'t, T: LayoutTree> Ctx<'t, T> {
    fn root(&mut self, root: T::NodeId, available: Size<AvailableSpace>) {
        let style = self.tree.st(root);
        if style.display == Display::None {
            self.hide(root);
            return;
        }
        let parent = Size { width: definite(available.width), height: definite(available.height) };
        let pb = box_edges(style, parent.width).pb;
        let limits = self.content_limits(root, style, NONE, parent, available.width, 0);
        let s = node_sizes(style, NONE, parent, pb, 0, limits.as_ref());
        // Root rule: an auto width fills a definite available width (like a CSS
        // block; a replaced element keeps its natural width, or the width its
        // height and ratio give, CSS 2 10.3.4); an auto height is the content height.
        let replaced = self.tree.is_replaced(root);
        let fill = || parent.width.filter(|_| !style.size.width.is_intrinsic() && !replaced).map(|a| clamp(a, s.min.width, s.max.width).max(pb.width));
        let width = s.size.width.or_else(fill);
        let mut height = s.size.height;
        if height.is_none()
            && let (Some(ar), Some(w)) = (ratio(style), width)
        {
            height = Some(clamp(w / ar, s.min.height, s.max.height).max(pb.height));
        }
        // Auto height = content height, even if a definite height is available.
        let avail =
            Size { width: available.width, height: if height.is_some() { available.height } else { MaxContent } };
        let out = self.compute(
            root,
            Inputs { known: Size { width, height }, avail, mode: Mode::Layout, ..Inputs::measure(NONE, parent, avail) },
        );
        self.set(root, 0.0, 0.0, out.size, out.content);
    }

    /// Lay out a relayout boundary again (see `algo/cache.rs`): something
    /// below it changed, its own constraints and size did not. Returns the
    /// parent when it must be laid out again too: what sticks out of the
    /// node changed, and the parent's content has that in it (see
    /// [`Ctx::place`]).
    fn boundary(&mut self, node: T::NodeId) -> Option<T::NodeId> {
        // not stale any more: the layout from the root already came by
        let (inp, old) = self.cache.stale(self.tree.index(node))?;
        let out = self.compute(node, inp);
        debug_assert!(out.size == old.size, "a relayout boundary changed its size");
        self.relaid(node, out, old)
    }

    /// `node` was laid out again where it is, with the size it had: `out`
    /// is the new result, `old` the one before. Gives the node its new
    /// content size, and returns the parent when it must be laid out again
    /// too (see `boundary`).
    fn relaid(&mut self, node: T::NodeId, out: Output, old: Output) -> Option<T::NodeId> {
        // (its rect may be new in `out` already: a parent laid out from the
        // root placed it again; its content size goes on top afterwards)
        self.contents.push((node, content_size(out.content), self.out.len()));
        let sticks_out = |o: &Output| o.content.width > o.size.width || o.content.height > o.size.height;
        let style = self.tree.st(node);
        if out.content == old.content || style.overflow != Overflow::Visible || style.contain & Style::CONTAIN_LAYOUT != 0 || !(sticks_out(&out) || sticks_out(&old)) {
            return None;
        }
        // (a box with `display: contents` keeps no layout: its parent lays
        // out its children, unless it is the root)
        // (nor does a subgrid: its parent lays it out)
        let mut parent = self.tree.parent(node)?;
        while (self.tree.st(parent).display == Display::Contents || grid::is_subgrid(self.tree, parent))
            && let Some(up) = self.tree.parent(parent)
        {
            parent = up;
        }
        self.cache.restale(self.tree.index(parent)).then_some(parent)
    }

    /// Check the nodes that wait for it (see `algo/cache.rs`), the deepest
    /// first: a node is checked when everything below it has its new sizes.
    /// A check that finds another size puts the parent on the list.
    fn checks(&mut self) {
        let depth = |tree: &T, n: T::NodeId| std::iter::successors(tree.parent(n), |&p| tree.parent(p)).count();
        // the nodes by depth
        let mut levels: Vec<Vec<T::NodeId>> = Vec::new();
        loop {
            for n in std::mem::take(&mut self.cache.checks) {
                let d = depth(self.tree, n);
                if levels.len() <= d {
                    levels.resize_with(d + 1, Vec::new);
                }
                levels[d].push(n);
            }
            let Some(node) = levels.iter_mut().rev().find_map(|l| l.pop()) else { break };
            self.check(node);
        }
    }

    /// Work out again every size `node` gave before. All the same: lay it
    /// out again where it is, and nothing above it changes. Else go on to
    /// its parent (`LayoutCache::propagate`).
    fn check(&mut self, node: T::NodeId) {
        let idx = self.tree.index(node);
        // (not waiting any more: a change above dropped its results)
        let Some(old) = self.cache.take_check(idx) else { return };
        // the root is laid out from its space in any case
        let Some(mut parent) = self.tree.parent(node) else { return };
        while lends(self.tree, parent)
            && let Some(up) = self.tree.parent(parent)
        {
            parent = up;
        }
        self.cache.counters.checked += 1;
        let style = self.tree.st(node);
        let children = self.tree.child_count(node);
        let leaf = children == 0 && style.display != Display::Grid;
        // (a container whose children are left out counts as the container it is)
        let simple = leaf && !self.tree.left_out(node);
        let shape = cache::shape(simple, simple && self.tree.has_content(node));
        // What the nodes above read of this one is its style and the sizes
        // it gives, with these exceptions: a box with columns breaks the
        // text of its children itself; the children of a box with
        // `display: contents` are laid out by the node above it; a hidden
        // node has no sizes. A size taken from the content is in the key
        // as a known size, so its results cannot be asked for again.
        let ps = self.tree.st(parent);
        let plain = old.shape == shape
            && style.display != Display::None
            && !lends(self.tree, node)
            && !(style.size.width.is_intrinsic() || style.size.height.is_intrinsic() || has_content_limits(style))
            && !(ps.display == Display::Block && ps.columns.any())
            // (a subgrid is laid out with tracks its parent gives it)
            && !grid::is_subgrid(self.tree, node);
        let same = |a: &Output, b: &Output| {
            let bits = |o: &Output| [o.size.width, o.size.height, o.top.pos, o.top.neg, o.bottom.pos, o.bottom.neg, o.baseline].map(f32::to_bits);
            bits(a) == bits(b) && a.through == b.through
        };
        let mut kept = plain;
        for (key, was) in &old.measured[..old.len] {
            if !kept {
                break;
            }
            let now = self.compute(node, Inputs { mode: Mode::Measure, ..cache::inputs(key) });
            kept = same(&now, was);
        }
        if kept {
            let (key, was) = old.lay;
            let out = self.compute(node, cache::inputs(&key));
            if same(&out, &was) {
                self.cache.counters.stopped += 1;
                if old.abs {
                    self.cache.set_absolute(idx);
                }
                // (what sticks out of it changed: the parent's content has that in it)
                if let Some(parent) = self.relaid(node, out, was) {
                    self.cache.roots.push(parent);
                }
                return;
            }
        }
        // another size: what the nodes above know of it holds no more
        self.cache.propagate(self.tree, node);
    }

    fn set(&mut self, node: T::NodeId, x: f32, y: f32, size: Size<f32>, content: Size<f32>) {
        self.out.push((
            node,
            Layout {
                rect: Rect { x: san(x), y: san(y), width: san(size.width).max(0.0), height: san(size.height).max(0.0) },
                content_size: content_size(content),
            },
        ));
    }

    /// Write a laid-out child at (x, y) and grow the parent's content extent
    /// by it: an in-flow child by its margin box, an absolute one
    /// (`margin_end` None) by its border box.
    fn place(&mut self, node: T::NodeId, x: f32, y: f32, out: Output, margin_end: Option<(f32, f32)>, ext: &mut Extent) {
        self.set(node, x, y, out.size, out.content);
        let border = Rect { x, y, width: out.size.width, height: out.size.height };
        // What sticks out of a child that does not clip it is part of our
        // content too (CSS scrollable overflow): a scroll container far up
        // can scroll to it. (`content` counts from the padding box and has
        // the trailing padding in it; a padding in percent counts as 0 here.)
        let mut sticks = None;
        if out.content.width > out.size.width || out.content.height > out.size.height {
            let cs = self.tree.st(node);
            // (with layout containment it is ink, not content to scroll to)
            if cs.overflow == Overflow::Visible && cs.contain & Style::CONTAIN_LAYOUT == 0 {
                let b = box_edges(cs, None);
                sticks = Some(Rect { x: x + b.bor.left, y: y + b.bor.top, width: out.content.width - b.pad.right, height: out.content.height - b.pad.bottom });
            }
        }
        // As in Chromium: the margin box of an in-flow child, where the
        // layout put it, gets the end padding of a scroll container after
        // it (with a negative margin that end is inside the border box).
        // The border box itself and what sticks out of it count with no
        // padding after them; a child with a transform counts there where
        // it is drawn: its boxes go through its matrix (CSS Overflow 3).
        if let Some((mr, mb)) = margin_end {
            ext.add(x, y, out.size, mr, mb);
        }
        match self.tree.transform(node, border) {
            Some(m) => {
                ext.over(transformed_bounds(&m, border));
                if let Some(r) = sticks {
                    ext.over(transformed_bounds(&m, r));
                }
            }
            None => {
                ext.over(border);
                if let Some(r) = sticks {
                    ext.over(r);
                }
            }
        }
    }

    /// display: none -> zero layout for the whole subtree.
    fn hide(&mut self, node: T::NodeId) {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            // hidden before and nothing changed below: still all zero
            if !self.cache.hide(self.tree.index(n)) {
                continue;
            }
            self.out.push((n, Layout::default()));
            // (a text broken across columns before is in one piece now)
            self.frags.push((n, Vec::new()));
            for i in 0..self.tree.child_count(n) {
                stack.push(self.tree.child(n, i));
            }
        }
    }

    /// Visit the in-flow children of `node` in order. Returns the absolutely
    /// positioned children and the `display: none` children, which every
    /// layout mode handles the same way (see [`Ctx::finish`]).
    /// The children of a `display: contents` child are visited in its place
    /// (it goes with the hidden ones, and gets an empty layout).
    fn split(&self, node: T::NodeId, f: impl FnMut(T::NodeId, &'t Style)) -> (Vec<T::NodeId>, Vec<T::NodeId>) {
        let (abs, _, hidden) = self.split_placed(node, f);
        (abs, hidden)
    }

    /// [`Ctx::split`], and for each absolutely positioned child how many
    /// in-flow children come before it (where its static position is in
    /// a block).
    fn split_placed(&self, node: T::NodeId, mut f: impl FnMut(T::NodeId, &'t Style)) -> (Vec<T::NodeId>, Vec<usize>, Vec<T::NodeId>) {
        let (mut abs, mut at, mut hidden, mut flow) = (Vec::new(), Vec::new(), Vec::new(), 0);
        self.split_into(node, &mut f, (&mut abs, &mut at), &mut hidden, &mut flow);
        (abs, at, hidden)
    }

    fn split_into<F: FnMut(T::NodeId, &'t Style)>(&self, node: T::NodeId, f: &mut F, abs: (&mut Vec<T::NodeId>, &mut Vec<usize>), hidden: &mut Vec<T::NodeId>, flow: &mut usize) {
        let tree: &'t T = self.tree;
        let (abs, at) = abs;
        for i in 0..tree.child_count(node) {
            let c = tree.child(node, i);
            let cs = tree.st(c);
            if cs.display == Display::None || tree.no_box(c) {
                hidden.push(c);
            } else if cs.display == Display::Contents && lends(tree, c) {
                hidden.push(c);
                self.split_into(c, f, (&mut *abs, &mut *at), hidden, flow);
            } else if cs.position.out_of_flow() {
                abs.push(c);
                at.push(*flow);
            } else {
                *flow += 1;
                f(c, cs);
            }
        }
    }

    /// Last step of every container layout: lay out absolute children, hide
    /// `display: none` children and return the content size.
    fn finish(
        &mut self,
        mut ext: Extent,
        abs: Vec<T::NodeId>,
        hidden: Vec<T::NodeId>,
        size: Size<f32>,
        bx: &Bx,
        parent: StaticIn<'_>,
    ) -> Size<f32> {
        for (k, c) in abs.into_iter().enumerate() {
            let cs = self.tree.st(c);
            let (align, area, ps) = match parent {
                StaticIn::Content(p) | StaticIn::Flow(p, _) => ((0.0, 0.0), StaticArea::Content, p),
                StaticIn::Flex(f) => (static_align(f, cs), StaticArea::Content, f),
                StaticIn::Grid(g) => (grid_static_align(g, cs), StaticArea::Padding, g),
                StaticIn::Line(b, (cw, ch)) => {
                    // (the start of the first line of the centred content)
                    let (l, t) = (bx.bor.left + bx.pad.left, bx.bor.top + bx.pad.top);
                    let (aw, ah) = (size.width - bx.pb.width, size.height - bx.pb.height);
                    let k = b.line_start.unwrap_or(0.0);
                    ((0.0, 0.0), StaticArea::At(l + k * (aw - cw).max(0.0), t + (ah - ch) / 2.0), b)
                }
            };
            let at_y = match parent {
                StaticIn::Flow(_, ys) => ys.get(k).copied(),
                _ => None,
            };
            // (a node whose absolute children stay in its content box: its
            // padding counts as border for them)
            if ps.abs_in_content {
                let in_content = Bx { pad: Edges::all(0.0), bor: Edges { top: bx.bor.top + bx.pad.top, right: bx.bor.right + bx.pad.right, bottom: bx.bor.bottom + bx.pad.bottom, left: bx.bor.left + bx.pad.left }, pb: bx.pb };
                self.absolute(c, size, &in_content, (align, at_y), area, ps.rtl, &mut ext);
            } else {
                self.absolute(c, size, bx, (align, at_y), area, ps.rtl, &mut ext);
            }
        }
        let mut contents = Vec::new();
        for c in hidden {
            if self.tree.st(c).display == Display::Contents {
                contents.push(c);
            } else {
                self.hide(c);
            }
        }
        if !contents.is_empty() {
            self.contents_boxes(&contents);
        }
        let own = match parent {
            StaticIn::Content(p) | StaticIn::Flow(p, _) | StaticIn::Flex(p) | StaticIn::Grid(p) | StaticIn::Line(p, _) => p,
        };
        ext.content(bx, own.overflow != Overflow::Visible)
    }

    /// The boxes of `display: contents` children (and theirs, in tree
    /// order): each gets the box around its in-flow children, whose rects
    /// then count from its corner. (CSS gives it no box at all; this one
    /// lets a table row of the HTML preset have a background and a
    /// hover.) The children were laid out as ours, so their layouts are in
    /// `out` already.
    fn contents_boxes(&mut self, contents: &[T::NodeId]) {
        // Where the layout of a child is in `out`: its last entry. With few
        // entries (the items of a button or of a row: nearly always) it is
        // looked for in the list; a map is made only for many (the rows of
        // a long list in a box of `display: contents`).
        const FEW: usize = 16;
        let from = self.out_from;
        let mut at: Option<std::collections::HashMap<T::NodeId, usize>> = (self.out.len() - from > FEW).then(|| self.out[from..].iter().enumerate().map(|(k, e)| (e.0, from + k)).collect());
        // the inner ones first: their boxes count for the outer ones
        for &c in contents.iter().rev() {
            self.cache.show(self.tree.index(c));
            // (an absolute child counts from the box too, but does not size
            // it; a fixed one counts from the window's corner)
            let kids: Vec<(usize, bool)> = (0..self.tree.child_count(c))
                .map(|i| self.tree.child(c, i))
                .filter(|&k| self.tree.st(k).display != Display::None && self.tree.st(k).position != Position::Fixed && !self.tree.st(k).placed_later)
                .filter_map(|k| {
                    let i = match &at {
                        Some(at) => *at.get(&k)?,
                        None => from + self.out[from..].iter().rposition(|e| e.0 == k)?,
                    };
                    Some((i, self.tree.st(k).position.out_of_flow()))
                })
                .collect();
            let mut r = None::<Rect>;
            for &(k, _) in kids.iter().filter(|k| !k.1) {
                let b = self.out[k].1.rect;
                r = Some(match r {
                    None => b,
                    Some(a) => {
                        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                        Rect { x, y, width: (a.x + a.width).max(b.x + b.width) - x, height: (a.y + a.height).max(b.y + b.height) - y }
                    }
                });
            }
            let r = r.unwrap_or_default();
            for &(k, _) in &kids {
                let e = &mut self.out[k].1.rect;
                (e.x, e.y) = (e.x - r.x, e.y - r.y);
            }
            if let Some(at) = &mut at {
                at.insert(c, self.out.len());
            }
            self.out.push((c, Layout { rect: r, content_size: Size { width: r.width, height: r.height } }));
        }
    }

    fn compute(&mut self, node: T::NodeId, mut inp: Inputs) -> Output {
        inp.known.width = inp.known.width.and_then(finite).map(|v| v.max(0.0));
        inp.known.height = inp.known.height.and_then(finite).map(|v| v.max(0.0));
        inp.avail.width = match inp.known.width {
            Some(w) => Definite(w),
            None => san_avail(inp.avail.width),
        };
        inp.avail.height = match inp.known.height {
            Some(h) => Definite(h),
            None => san_avail(inp.avail.height),
        };
        let style = self.tree.st(node);
        // a size taken from the content: find it, then it is a known size
        let intrinsic = style.size.width.is_intrinsic() || style.size.height.is_intrinsic();
        if intrinsic {
            inp = self.intrinsic_sizes(node, style, inp);
        }
        // size containment: where the content would give a size, the size
        // of the box with content of `contain_size` (empty by default) is
        // the known size
        if style.contain & (Style::CONTAIN_WIDTH | Style::CONTAIN_HEIGHT) != 0 {
            let f = self.frame(node, style, &inp);
            let content = Size { width: san(style.contain_size.width).max(0.0), height: san(style.contain_size.height).max(0.0) };
            if style.contain & Style::CONTAIN_WIDTH != 0 && f.s.size.width.is_none() {
                let w = clamp(f.bx.pb.width + content.width, f.s.min.width, f.s.max.width);
                inp.known.width = Some(w);
                inp.avail.width = Definite(w);
            }
            if style.contain & Style::CONTAIN_HEIGHT != 0 && f.s.size.height.is_none() {
                let h = clamp(f.bx.pb.height + content.height, f.s.min.height, f.s.max.height);
                inp.known.height = Some(h);
                inp.avail.height = Definite(h);
            }
        }
        let contained = style.contain & Style::CONTAIN_LAYOUT != 0;
        // (the height of the containing block, for a box that turns the axes)
        let cb_height = inp.parent.height.and_then(finite);
        // A node only uses its containing block for its own percentages; drop
        // the axes it does not use so the cache hits across passes.
        let (uses_w, mut uses_h) = percent_bases(style);
        // (a box that turns the axes wraps its lines at that height)
        uses_h |= self.tree.style(node).oriented.as_ref().is_some_and(|o| o.inner.is_some());
        inp.parent.width = inp.parent.width.and_then(finite).filter(|_| uses_w);
        inp.parent.height = inp.parent.height.and_then(finite).filter(|_| uses_h);
        // A grid with explicit tracks has a size even without children; a
        // grid without them and with content of its own (a text: its words
        // are one anonymous item) is measured as a leaf, else it was as
        // wide as its padding.
        let tracks = || style.grid.as_ref().is_some_and(|g| !g.columns.is_empty() || !g.rows.is_empty() || g.extra.is_some());
        let leaf = self.tree.child_count(node) == 0 && (style.display != Display::Grid || (!tracks() && self.tree.has_content(node)));
        // A container whose children are left out for now is laid out as a
        // leaf, but asked as a container: its constraints are not made
        // simpler, so they are the ones it gets with its children back.
        let simple = leaf && !self.tree.left_out(node);
        // Margins can only collapse through a block container that does not
        // start a new block formatting context.
        // (a box with columns starts a context of its own)
        // (so does a box with layout containment)
        inp.collapse &= !simple && style.display == Display::Block && style.overflow == Overflow::Visible && !style.columns.any() && !contained && !style.flow_root;
        if simple {
            // (no children that a definite size is given to; with an auto
            // size of its own there is nothing to ignore: more cache hits)
            inp.indefinite = 0;
            if style.size.width == Dimension::Auto && style.size.height == Dimension::Auto && ratio(style).is_none() && !has_content_limits(style) {
                inp.ignore_size = 0;
            }
        }

        // a leaf with no content of its own: a few sums, cheaper than the cache
        let content = leaf && self.tree.has_content(node);
        if leaf && inp.mode == Mode::Measure && !content {
            return Output { content: Size::default(), ..self.leaf(node, style, inp, false) };
        }
        let idx = self.tree.index(node);
        let key = cache::key(&inp);
        let shape = cache::shape(simple, content);
        // a subgrid's results come from the tracks its parent lends it,
        // which are not in the key: it keeps none
        let lent = !self.sub.is_empty() && style.display == Display::Grid && self.lent(node, idx);
        let hit = match inp.mode {
            _ if lent => None,
            Mode::Measure => self.cache.measured(idx, &key),
            // same constraints and nothing changed below: the subtree keeps its layout
            Mode::Layout => self.cache.laid_out(idx, &key),
        };
        if let Some(out) = hit {
            return out;
        }
        if leaf
            && inp.mode == Mode::Measure
            && let Some(out) = self.at_max_width(node, idx, style, &inp)
        {
            // (the tests check that measuring again gives the same)
            #[cfg(test)]
            {
                let again = self.leaf(node, style, inp, true);
                assert!(again.size == out.size && again.baseline == out.baseline, "at its max-content width: {:?} {} again, {:?} {} before", again.size, again.baseline, out.size, out.baseline);
            }
            self.cache.set_measured(idx, key, out, shape);
            return out;
        }

        // (where this node's layouts start in `out`, for `finish`)
        let from = std::mem::replace(&mut self.out_from, self.out.len());
        let mut out = match self.tree.style(node).oriented.as_ref().and_then(|o| o.inner.as_ref()) {
            Some(inner) => self.orthogonal(node, inner, inp, leaf, content, cb_height),
            None => self.dispatch(node, style, inp, leaf, content),
        };
        self.out_from = from;
        if inp.baseline && ((!leaf && style.display == Display::Grid) || contained) {
            // a grid has no baseline of its own, nor has a box with layout containment
            out.baseline = out.size.height;
        }
        // (its margins do not collapse through it either, nor through a flow root)
        out.through &= !contained && !style.flow_root;
        // A baseline comes from the content, and so does a size the content
        // gave: a change below must reach the nodes above, whatever the sizes.
        // (Not the baseline of a box with layout containment: the bottom of its box.)
        let from_content = (inp.baseline && !contained) || intrinsic || has_content_limits(style);
        match inp.mode {
            _ if lent => {}
            // Content size is only reported in layout mode.
            Mode::Measure => {
                out.fixed &= !from_content;
                self.cache.set_measured(idx, key, Output { content: Size::default(), ..out }, shape)
            }
            Mode::Layout => {
                // with both sizes given (and no margins to pass on) the content has no say
                let fixed = inp.known.width.is_some() && inp.known.height.is_some() && !inp.collapse && !from_content;
                self.cache.set_laid_out(idx, key, inp, out, fixed, shape);
            }
        }
        out
    }

    /// A grid lends `node` its tracks now (see `grid.rs`): it keeps no
    /// results, nor what it had before (hidden, or no subgrid).
    #[cold]
    #[inline(never)]
    fn lent(&mut self, node: T::NodeId, idx: usize) -> bool {
        let lent = self.sub.lends(node);
        if lent {
            self.cache.forget(idx);
        }
        lent
    }

    /// Lay out `node` (or measure it) by its layout mode, with `style` in
    /// the frame `inp` is in.
    fn dispatch(&mut self, node: T::NodeId, style: &'t Style, inp: Inputs, leaf: bool, content: bool) -> Output {
        let out = if leaf {
            self.leaf(node, style, inp, content)
        } else {
            match style.display {
                Display::Block if style.columns.any() => self.multicol(node, style, inp),
                // (a box with contents laid out on its own: the root, say)
                Display::Block | Display::Contents => self.block(node, style, inp),
                Display::Grid => self.grid(node, style, inp),
                _ => self.flex(node, style, inp),
            }
        };
        // vertical-rl: the lines stack from the right, which is the end of
        // the frame's y axis
        if style.writing == Writing::VerticalRl && inp.mode == Mode::Layout && !leaf {
            self.mirror(node, out.size.height);
        }
        out
    }

    /// A box whose writing mode turns the axes against its parent's (CSS:
    /// an orthogonal flow root): laid out in its own frame with `inner`,
    /// the inputs and the result turned. It starts a formatting context
    /// of its own and has no baseline (the bottom of its box is used).
    fn orthogonal(&mut self, node: T::NodeId, inner: &'t Style, inp: Inputs, leaf: bool, content: bool, cb_height: Option<f32>) -> Output {
        let mut t = Inputs {
            known: swap(inp.known),
            parent: swap(inp.parent),
            avail: swap(inp.avail),
            ignore_size: swap_bits(inp.ignore_size),
            indefinite: swap_bits(inp.indefinite),
            collapse: false,
            baseline: false,
            mode: inp.mode,
        };
        // CSS Writing Modes 3, 7.3: when the parent gives no room along
        // the lines, they wrap at the height of the containing block, else
        // at the height of the window
        if t.known.width.is_none() && definite(t.avail.width).is_none() {
            let room = cb_height.unwrap_or_else(|| self.cache.fixed_viewport().height);
            if room > 0.0 {
                t.avail.width = Definite(room);
            }
        }
        let out = self.dispatch(node, inner, t, leaf, content);
        let size = swap(out.size);
        Output { size, content: swap(out.content), fixed: out.fixed, baseline: size.height, ..Output::ZERO }
    }

    /// Put the boxes laid out as `node`'s children (since `out_from`) at
    /// the other end of the frame's y axis: y runs up from the bottom of
    /// `node`, which is `height` high. The children of `display:
    /// contents` children turn inside their boxes. Hidden boxes stay empty; fixed boxes are placed
    /// against the window and stay.
    fn mirror(&mut self, node: T::NodeId, height: f32) {
        let tree = self.tree;
        let from = self.out_from;
        // the boxes of `display: contents` children (rare)
        let under = |mut p: T::NodeId| {
            while tree.st(p).display == Display::Contents {
                match tree.parent(p) {
                    Some(up) => p = up,
                    None => return false,
                }
            }
            p == node
        };
        let boxes: Vec<(T::NodeId, f32)> = self.out[from..]
            .iter()
            .filter(|e| tree.st(e.0).display == Display::Contents && tree.child_count(e.0) > 0 && tree.parent(e.0).is_some_and(under))
            .map(|e| (e.0, e.1.rect.height))
            .collect();
        for e in &mut self.out[from..] {
            let Some(p) = tree.parent(e.0) else { continue };
            let h = if p == node {
                height
            } else if let Some(b) = boxes.iter().find(|b| b.0 == p) {
                b.1
            } else {
                continue;
            };
            // (a hidden box keeps its empty layout)
            let cs = tree.st(e.0);
            if cs.position == Position::Fixed || cs.display == Display::None {
                continue;
            }
            e.1.rect.y = h - e.1.rect.y - e.1.rect.height;
        }
    }

    /// A leaf measured at the width it asked for at max-content, when the
    /// tree says that keeps its height ([`LayoutTree::keeps_height_at_max_width`]):
    /// the answer of then.
    fn at_max_width(&mut self, node: T::NodeId, idx: usize, style: &Style, inp: &Inputs) -> Option<Output> {
        let w = inp.known.width.filter(|_| inp.known.height.is_none())?;
        // (a box that turns the axes measures its text along the other axis)
        if self.tree.style(node).oriented.as_ref().is_some_and(|o| o.inner.is_some()) {
            return None;
        }
        // (no min or max width that could have cut the width it asked for)
        if style.min_size.width != Dimension::Auto || style.max_size.width != Dimension::Auto || ratio(style).is_some() || has_content_limits(style) {
            return None;
        }
        let asked = Inputs { known: NONE, avail: Size { width: MaxContent, height: inp.avail.height }, ..*inp };
        let found = self.cache.measured(idx, &cache::key(&asked)).filter(|o| o.size.width.to_bits() == w.to_bits())?;
        self.tree.keeps_height_at_max_width(node).then_some(found)
    }

    /// The fit-content (shrink-to-fit) width of `node`, a box with an auto
    /// width that is not stretched (a flex item in a column that is not
    /// stretched, a grid item that is not, a box with `position:
    /// absolute`): min(max-content, max(min-content, room)), within its
    /// min and max width. `measured` is its width measured in the `room`:
    /// text that wraps there is only as wide as its longest line, but CSS
    /// makes the box as wide as the room. `None`: `measured` is right (the
    /// content fits in the room, or fills it).
    fn fit_width(&mut self, node: T::NodeId, measured: f32, room: f32, height: Option<f32>, parent: Size<Option<f32>>, avail_h: AvailableSpace) -> Option<f32> {
        const EPS: f32 = 0.01;
        let style = self.tree.st(node);
        if measured >= room - EPS || style.size.width != Dimension::Auto {
            return None;
        }
        let inp = Inputs::measure(Size { width: None, height }, parent, Size { width: MaxContent, height: avail_h });
        let max = self.compute(node, inp).size.width;
        if max <= measured + EPS {
            return None; // nothing wrapped
        }
        let s = self.frame(node, style, &Inputs { avail: Size { width: Definite(room), height: avail_h }, ..inp }).s;
        let w = clamp(max.min(room), s.min.width, s.max.width);
        (w > measured + EPS).then_some(w)
    }

    /// The sizes of a node with `MinContent`, `MaxContent` or `FitContent`
    /// in its `size`, as known sizes of `inp`. Each is found by measuring
    /// the node as if that size were auto (the calls below come back here
    /// with the content mode already in `avail`, and then do nothing).
    fn intrinsic_sizes(&mut self, node: T::NodeId, style: &Style, mut inp: Inputs) -> Inputs {
        // (a box that turns the axes is measured for its content limits
        // along the other axis: the probes below must not ask for those
        // limits again)
        let keep = if self.tree.style(node).oriented.as_ref().is_some_and(|o| o.inner.is_some()) { inp.ignore_size & IGNORE_LIMITS } else { 0 };
        if inp.known.width.is_none() && inp.ignore_size & 1 == 0 {
            let mut probe = |mode: AvailableSpace| {
                let avail = Size { width: mode, height: inp.avail.height };
                self.compute(node, Inputs { ignore_size: keep, ..Inputs::measure(Size { width: None, height: inp.known.height }, inp.parent, avail) }).size.width
            };
            let w = match (style.size.width, inp.avail.width) {
                (Dimension::MinContent, a) if a != MinContent => Some(probe(MinContent)),
                (Dimension::MaxContent, a) if a != MaxContent => Some(probe(MaxContent)),
                (Dimension::FitContent, Definite(a)) => {
                    let max = probe(MaxContent);
                    Some(if max <= a { max } else { probe(MinContent).max(a) })
                }
                _ => None,
            };
            if let Some(w) = w {
                inp.known.width = Some(w);
                inp.avail.width = Definite(w);
            }
        }
        // (the content has one height: the three mean the same)
        if inp.known.height.is_none() && inp.ignore_size & 2 == 0 && style.size.height.is_intrinsic() && inp.avail.height != MaxContent {
            let avail = Size { width: inp.avail.width, height: MaxContent };
            let h = self.compute(node, Inputs { ignore_size: keep, ..Inputs::measure(Size { width: inp.known.width, height: None }, inp.parent, avail) }).size.height;
            inp.known.height = Some(h);
            inp.avail.height = Definite(h);
        }
        inp
    }

    /// The content sizes the min and max sizes of `node` ask for, measured
    /// (None when they ask for none, and while one is measured: see
    /// [`IGNORE_LIMITS`]). `known` and `parent` as for the node itself;
    /// `avail`: the width offered to it, for `FitContent`.
    fn content_limits(&mut self, node: T::NodeId, style: &Style, known: Size<Option<f32>>, parent: Size<Option<f32>>, avail: AvailableSpace, ignore: u8) -> Option<ContentLimits> {
        if ignore & IGNORE_LIMITS != 0 || !has_content_limits(style) {
            return None;
        }
        // (the style of a box that turns the axes, in its own frame: the
        // node is measured through `compute`, which takes the parent's frame)
        let inner = self.tree.style(node).oriented.as_ref().and_then(|o| o.inner.as_ref()).is_some_and(|i| std::ptr::eq(i, style));
        let measure = |ctx: &mut Self, inp: Inputs| -> Size<f32> {
            if inner {
                let t = Inputs { known: swap(inp.known), parent: swap(inp.parent), avail: swap(inp.avail), ignore_size: swap_bits(inp.ignore_size), ..inp };
                swap(ctx.compute(node, t).size)
            } else {
                ctx.compute(node, inp).size
            }
        };
        // (its own size does not count: bit 1 or 2)
        let width = |ctx: &mut Self, mode: AvailableSpace| {
            let avail = Size { width: mode, height: MaxContent };
            let inp = Inputs { ignore_size: IGNORE_LIMITS | 1, ..Inputs::measure(Size { width: None, height: known.height }, parent, avail) };
            measure(ctx, inp).width
        };
        let w = |ctx: &mut Self, d: Dimension| match (d, avail) {
            (Dimension::MinContent, _) | (Dimension::FitContent, MinContent) => Some(width(ctx, MinContent)),
            (Dimension::MaxContent, _) | (Dimension::FitContent, MaxContent) => Some(width(ctx, MaxContent)),
            (Dimension::FitContent, Definite(a)) => {
                let max = width(ctx, MaxContent);
                Some(if max <= a { max } else { width(ctx, MinContent).max(a) })
            }
            _ => None,
        };
        let (min_w, max_w) = (w(self, style.min_size.width), w(self, style.max_size.width));
        // (the content has one height: the three mean the same)
        let height = (style.min_size.height.is_intrinsic() || style.max_size.height.is_intrinsic()).then(|| {
            let aw = known.width.map_or(avail, Definite);
            let inp = Inputs { ignore_size: IGNORE_LIMITS | 2, ..Inputs::measure(Size { width: known.width, height: None }, parent, Size { width: aw, height: MaxContent }) };
            measure(self, inp).height
        });
        let h = |d: Dimension| height.filter(|_| d.is_intrinsic());
        Some(ContentLimits { min: Size { width: min_w, height: h(style.min_size.height) }, max: Size { width: max_w, height: h(style.max_size.height) } })
    }

    /// The box-model facts of container `node`, with its content limits.
    fn frame(&mut self, node: T::NodeId, style: &Style, inp: &Inputs) -> Frame {
        let limits = self.content_limits(node, style, inp.known, inp.parent, inp.avail.width, inp.ignore_size);
        Frame::new(style, inp, limits.as_ref())
    }

    /// The size of a leaf. `content`: ask the tree to measure what is in it
    /// (else there is nothing, see `LayoutTree::has_content`).
    fn leaf(&mut self, node: T::NodeId, style: &Style, inp: Inputs, content: bool) -> Output {
        let Bx { pad, bor, pb } = box_edges(style, inp.parent.width);
        let limits = self.content_limits(node, style, inp.known, inp.parent, inp.avail.width, inp.ignore_size);
        // a replaced element with a percentage width or max-width, in a
        // box whose width is not known yet: for the min-content size the
        // percentage is of 0 (CSS Sizing 3, compressible replaced elements)
        let pct = |d: Dimension| matches!(d, Dimension::Percent(_) | Dimension::Calc(..));
        let compress = inp.parent.width.is_none()
            && inp.avail.width == MinContent
            && (pct(style.size.width) || pct(style.max_size.width))
            && self.tree.is_compressible(node);
        let parent = if compress { Size { width: Some(0.0), height: inp.parent.height } } else { inp.parent };
        let mut s = node_sizes(style, inp.known, parent, pb, inp.ignore_size, limits.as_ref());
        if compress && s.size.width.is_none() {
            // (`max-width: 100%`: the natural width is cut to the max, and
            // the height follows it)
            s.size.width = s.max.width.map(|m| s.min.width.map_or(m, |n| m.max(n)).max(pb.width));
        }
        let (w, h) = match (s.size.width, s.size.height) {
            (Some(w), Some(h)) => (w, h),
            (kw, kh) => {
                let known_c =
                    Size { width: kw.map(|v| (v - pb.width).max(0.0)), height: kh.map(|v| (v - pb.height).max(0.0)) };
                let lim = |a: AvailableSpace, max: Option<f32>, pbv: f32| match (sub_avail(a, pbv), max) {
                    (Definite(v), Some(m)) => Definite(v.min((m - pbv).max(0.0))),
                    (a, _) => a,
                };
                let avail_c = Size {
                    width: lim(inp.avail.width, s.max.width, pb.width),
                    height: lim(inp.avail.height, s.max.height, pb.height),
                };
                let m = if content { self.tree.measure(node, known_c, avail_c).unwrap_or_default() } else { Size::default() };
                let mw = san(m.width).max(0.0) + pb.width;
                let mh = san(m.height).max(0.0) + pb.height;
                let mut w = kw.unwrap_or_else(|| clamp(mw, s.min.width, s.max.width));
                let mut h = kh.unwrap_or_else(|| clamp(mh, s.min.height, s.max.height));
                if kw.is_none() && kh.is_none() {
                    // a replaced element with a natural size and a ratio
                    // (natural or CSS): min and max keep the ratio (CSS 2
                    // 10.4; a CSS ratio is of the border box, a natural
                    // one of the content box)
                    let replaced = self.tree.is_replaced(node) && mw > pb.width;
                    match ratio(style) {
                        Some(ar) if replaced => (w, h) = keep_ratio((mw, mw / ar), &s, Size { width: 0.0, height: 0.0 }),
                        None if replaced && mh > pb.height => (w, h) = keep_ratio((mw - pb.width, mh - pb.height), &s, pb),
                        Some(ar) => h = clamp(w / ar, s.min.height, s.max.height),
                        None => {}
                    }
                }
                (w.max(pb.width), h.max(pb.height))
            }
        };
        let baseline = match inp.baseline {
            true => {
                let content = Size { width: (w - pb.width).max(0.0), height: (h - pb.height).max(0.0) };
                self.tree.baseline(node, content).and_then(finite).map_or(h, |b| bor.top + pad.top + b)
            }
            false => 0.0,
        };
        Output {
            baseline,
            fixed: s.size.width.is_some() && s.size.height.is_some(),
            size: Size { width: w, height: h },
            content: Size { width: (w - hsum(&bor)).max(0.0), height: (h - vsum(&bor)).max(0.0) },
            // An empty block box lets its own margins collapse together.
            through: style.display == Display::Block && h <= 0.0 && style.overflow == Overflow::Visible && !style.flow_root,
            ..Output::ZERO
        }
    }

    /// Main size of an item measured with its cross size `known_c` (if any).
    fn measure_main(&mut self, it: &Item<T::NodeId>, fc: &Fc, main_avail: AvailableSpace) -> f32 {
        self.measure_main_ex(it, fc, main_avail, false)
    }

    fn measure_main_ex(
        &mut self,
        it: &Item<T::NodeId>,
        fc: &Fc,
        main_avail: AvailableSpace,
        content_only: bool,
    ) -> f32 {
        let ac = match it.known_c {
            Some(v) => Definite(v),
            None => item_cross_avail(fc.row, cross(fc.row, fc.avail_inner), it.margin_c()),
        };
        let out = self.compute(
            it.node,
            Inputs {
                ignore_size: if content_only { if fc.row { 1 } else { 2 } } else { 0 },
                ..Inputs::measure(from_mc(fc.row, None, it.known_c), fc.pct, from_mc(fc.row, main_avail, ac))
            },
        );
        main(fc.row, out.size)
    }

    /// Content-based automatic minimum main size (CSS 4.5).
    fn auto_min(&mut self, it: &Item<T::NodeId>, fc: &Fc) -> f32 {
        let mut v = self.measure_main_ex(it, fc, MinContent, it.size_m.is_some());
        if let Some(m) = it.max_m {
            v = v.min(m);
        }
        if let Some(s) = it.size_m {
            v = v.min(s);
        }
        v.max(it.pb_m)
    }

    /// CSS 9.7 "Resolve the flexible lengths" for one line.
    fn resolve_flexible(&mut self, items: &mut [Item<T::NodeId>], fc: &Fc, inner_main: f32, gap: f32) {
        if items.is_empty() {
            return;
        }
        let gaps = gap * (items.len() - 1) as f32;
        let hypo_sum: f32 = items.iter().map(|it| it.hypo_m + it.margin_m()).sum::<f32>() + gaps;
        let diff = inner_main - hypo_sum;
        for it in items.iter_mut() {
            it.target = it.hypo_m;
        }
        if diff.abs() <= EPS {
            return; // no free space: targets are the hypothetical sizes
        }
        let growing = diff > 0.0;
        if !growing {
            // (an item that cannot shrink stays at its size: its minimum is not asked for)
            for it in items.iter_mut() {
                if it.auto_min_pending && it.shrink > 0.0 {
                    it.min_main = self.auto_min(it, fc);
                    it.auto_min_pending = false;
                }
            }
        }
        for it in items.iter_mut() {
            it.frozen =
                it.factor(growing) <= 0.0 || (growing && it.basis > it.hypo_m) || (!growing && it.basis < it.hypo_m);
        }
        let used = |items: &[Item<T::NodeId>]| -> f32 {
            items.iter().map(|it| if it.frozen { it.target } else { it.basis } + it.margin_m()).sum::<f32>() + gaps
        };
        let initial_free = inner_main - used(items);
        for _ in 0..=items.len() {
            if items.iter().all(|it| it.frozen) {
                break;
            }
            let mut free = inner_main - used(items);
            let sum_f: f32 = items.iter().filter(|it| !it.frozen).map(|it| it.factor(growing)).sum();
            if sum_f < 1.0 {
                let scaled = initial_free * sum_f;
                if scaled.abs() < free.abs() {
                    free = scaled;
                }
            }
            if growing {
                for it in items.iter_mut().filter(|it| !it.frozen) {
                    let share = if sum_f > 0.0 { free * it.grow / sum_f } else { 0.0 };
                    it.target = it.basis + share;
                }
            } else {
                // scaled flex shrink factor = shrink * inner (content-box) flex base size
                let scaled = |it: &Item<T::NodeId>| it.shrink * (it.basis - it.pb_m).max(0.0);
                let sum_scaled: f32 = items.iter().filter(|it| !it.frozen).map(scaled).sum();
                for it in items.iter_mut().filter(|it| !it.frozen) {
                    let share = if sum_scaled > 0.0 { free.abs() * scaled(it) / sum_scaled } else { 0.0 };
                    it.target = it.basis - share;
                }
            }
            // All the free space goes to one item whose basis is larger than
            // the room: it gets what is left, so the sizes add up to the room
            // exactly. (`basis - share` loses the low bits of a large basis
            // in f32: a list of many rows that shrinks to fit a window was
            // 436.00024 high, not 436. CSS adds sizes in 1/64 px, exactly.)
            let mut flexing = items.iter().enumerate().filter(|(_, it)| !it.frozen && it.factor(growing) > 0.0).map(|(i, _)| i);
            if sum_f >= 1.0
                && let (Some(k), None) = (flexing.next(), flexing.next())
                && items[k].basis > inner_main
            {
                let others: f32 = items.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, it)| it.target + it.margin_m()).sum();
                items[k].target = inner_main - gaps - others - items[k].margin_m();
            }
            let mut total = 0.0;
            for it in items.iter_mut().filter(|it| !it.frozen) {
                let c = clamp(it.target, Some(it.min_main), it.max_m).max(it.pb_m).max(0.0);
                it.viol = c - it.target;
                it.target = c;
                total += it.viol;
            }
            for it in items.iter_mut().filter(|it| !it.frozen) {
                if total.abs() <= EPS || (total > 0.0 && it.viol > 0.0) || (total < 0.0 && it.viol < 0.0) {
                    it.frozen = true;
                }
            }
        }
    }

    fn flex(&mut self, node: T::NodeId, style: &Style, inp: Inputs) -> Output {
        // (the lists of a flex layout are kept for the next one: no
        // allocations for most of them)
        let mut bufs = self.flex_bufs.pop().unwrap_or_default();
        let out = self.flex_in(node, style, inp, &mut bufs);
        self.flex_bufs.push(bufs);
        out
    }

    fn flex_in(&mut self, node: T::NodeId, style: &Style, inp: Inputs, bufs: &mut FlexBufs<T::NodeId>) -> Output {
        let FlexBufs { items, lines, line_cross, line_base, line_pos } = bufs;
        items.clear();
        lines.clear();
        line_cross.clear();
        line_base.clear();
        line_pos.clear();
        let row = matches!(style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        // a row starts at the right when the direction is right to left
        let rev = matches!(style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse) ^ (row && style.rtl);
        // and a column's cross axis starts at the right
        let flip_cross = !row && style.rtl;
        let wrap = style.flex_wrap != FlexWrap::NoWrap;
        let f = self.frame(node, style, &inp);
        if let Some(out) = f.early(&inp) {
            return out;
        }
        let Frame { ref bx, ref s, inner: inner_known, min_inner, max_inner, avail: avail_inner, pct } = f;
        let pb = bx.pb;
        let fc = Fc { row, pct, avail_inner };
        let gw = san(style.gap.width).max(0.0);
        let gh = san(style.gap.height).max(0.0);
        let (gap_m, gap_c) = if row { (gw, gh) } else { (gh, gw) };

        // --- Collect children -------------------------------------------------
        // (some item has an `order`; some item sits on a baseline)
        let (mut ordered, mut any_baseline) = (false, false);
        let (abs, hidden) = self.split(node, |c, cs| {
            let it = make_item(&fc, c, cs, style.align_items, None);
            ordered |= cs.order != 0;
            any_baseline |= it.align == AlignItems::Baseline;
            items.push(it);
        });
        // items whose min or max size is a size of their content (rare)
        for it in items.iter_mut() {
            let (c, cs) = (it.node, self.tree.st(it.node));
            if let Some(limits) = self.content_limits(c, cs, NONE, fc.pct, avail_inner.width, 0) {
                *it = make_item(&fc, c, cs, style.align_items, Some(&limits));
            }
        }
        if ordered {
            let tree = self.tree;
            rf_util::sort::sort_by_key(items, |it| tree.st(it.node).order); // (stable: equal orders keep tree order)
        }

        let inner_c_known = cross(row, inner_known);
        let cross_definite = cross(row, pct);
        let (main_bit, cross_bit) = if row { (1u8, 2u8) } else { (2u8, 1u8) };
        let main_indef = if main(row, pct).is_none() { main_bit } else { 0 };
        let main_avail = main(row, avail_inner);
        let cross_avail = cross(row, avail_inner);
        let content_mode = if main_avail == MinContent { MinContent } else { MaxContent };

        // --- Flex base size and hypothetical main size (9.2.3) ---------------
        for it in items.iter_mut() {
            it.known_c = it.size_c;
            if it.known_c.is_none()
                && !wrap
                && it.align == AlignItems::Stretch
                && !it.auto_cs
                && !it.auto_ce
                && let Some(ic) = cross_definite
            {
                it.known_c = Some(clamp(ic - it.margin_c(), it.min_c, it.max_c).max(it.pb_c));
            }
            match resolve(it.flex_basis, main(row, pct)) {
                Some(b) => {
                    // (a border-box size is never below the padding and
                    // border: `flex: 1` grows from them, CSS box-sizing)
                    it.basis = (b + it.basis_add).max(it.pb_m);
                    it.basis_explicit = true;
                }
                None => {
                    it.basis = match (it.flex_basis, it.size_m) {
                        // the content's size, whatever `size` says
                        (Dimension::MinContent, _) => self.measure_main_ex(it, &fc, MinContent, true),
                        (Dimension::MaxContent | Dimension::FitContent, _) => self.measure_main_ex(it, &fc, MaxContent, true),
                        (_, Some(sz)) => sz,
                        (_, None) => self.measure_main(it, &fc, content_mode),
                    };
                }
            }
            if !it.min_m_auto {
                it.min_main = it.min_m.unwrap_or(0.0).max(it.pb_m);
            } else if !it.overflow_visible {
                it.min_main = it.pb_m;
            } else if it.basis_explicit {
                it.min_main = self.auto_min(it, &fc);
            } else {
                // basis comes from the specified size or max-content: the
                // automatic minimum cannot exceed it, so only needed when shrinking.
                it.min_main = it.pb_m;
                it.auto_min_pending = true;
            }
            it.hypo_m = clamp(it.basis, Some(it.min_main), it.max_m).max(it.pb_m);
            it.contrib = it.hypo_m;
        }

        // Intrinsic main-size contributions (only needed for an indefinite main size).
        if main(row, inner_known).is_none() && main_avail != MinContent {
            for it in items.iter_mut() {
                if it.basis_explicit && it.grow > 0.0 {
                    let mc = self.measure_main(it, &fc, MaxContent);
                    it.contrib = it.contrib.max(clamp(mc, Some(it.min_main), it.max_m));
                }
            }
        }

        // --- Collect lines (9.3) -----------------------------------------------
        if !items.is_empty() {
            if !wrap {
                lines.push((0, items.len()));
            } else {
                match main_avail {
                    Definite(limit) => {
                        let mut start = 0;
                        let mut used = 0.0;
                        for (i, it) in items.iter().enumerate() {
                            let o = it.hypo_m + it.margin_m();
                            if i > start && used + gap_m + o > limit + EPS {
                                lines.push((start, i));
                                start = i;
                                used = o;
                            } else if i > start {
                                used += gap_m + o;
                            } else {
                                used = o;
                            }
                        }
                        lines.push((start, items.len()));
                    }
                    MinContent => lines.extend((0..items.len()).map(|i| (i, i + 1))),
                    MaxContent => lines.push((0, items.len())),
                }
            }
        }
        let line_len = |items: &[Item<T::NodeId>], f: &dyn Fn(&Item<T::NodeId>) -> f32| -> f32 {
            items.iter().map(f).sum::<f32>() + gap_m * items.len().saturating_sub(1) as f32
        };

        // --- Container main size ---------------------------------------------
        let mut inner_main = match main(row, inner_known) {
            Some(v) => v,
            None => {
                let longest = lines
                    .iter()
                    .map(|&(a, b)| line_len(&items[a..b], &|it| it.contrib + it.margin_m()))
                    .fold(0.0, f32::max);
                let v = match main_avail {
                    Definite(a) if lines.len() > 1 => a,
                    Definite(a) => longest.min(a),
                    _ => longest,
                };
                clamp(v, main(row, min_inner), main(row, max_inner))
            }
        };

        // --- Resolve flexible lengths (9.7) ------------------------------------
        for &(a, b) in lines.iter() {
            self.resolve_flexible(&mut items[a..b], &fc, inner_main, gap_m);
        }
        if main(row, inner_known).is_none() {
            // Items that could not shrink enough widen a shrink-to-fit container.
            let resolved =
                lines.iter().map(|&(a, b)| line_len(&items[a..b], &|it| it.target + it.margin_m())).fold(0.0, f32::max);
            if resolved > inner_main {
                inner_main = clamp(resolved, main(row, min_inner), main(row, max_inner));
            }
        }

        // --- Main-axis alignment (9.5) -----------------------------------------
        for &(a, b) in lines.iter() {
            let line = &mut items[a..b];
            let used = line_len(line, &|it| it.target + it.margin_m());
            let mut free = inner_main - used;
            let autos: usize = line.iter().map(|it| it.auto_ms as usize + it.auto_me as usize).sum();
            if free > 0.0 && autos > 0 {
                let each = free / autos as f32;
                for it in line.iter_mut() {
                    if it.auto_ms {
                        it.ms += each;
                    }
                    if it.auto_me {
                        it.me += each;
                    }
                }
                free = 0.0;
            }
            let (mut off, between) = distribute(style.justify_content, free, line.len());
            for it in line.iter_mut() {
                it.pos_m = off;
                off += it.target + it.margin_m() + gap_m + between;
            }
        }

        // --- Hypothetical cross sizes (9.4) -----------------------------------
        for it in items.iter_mut() {
            it.hypo_c = match it.known_c {
                Some(k) => k,
                None => {
                    let room = item_cross_avail(row, cross_avail, it.margin_c());
                    let out = self.compute(
                        it.node,
                        Inputs { indefinite: main_indef, ..Inputs::measure(from_mc(row, Some(it.target), None), pct, from_mc(row, Definite(it.target), room)) },
                    );
                    let mut c = cross(row, out.size);
                    // a column: the width of an item is fit-content (9.4), so
                    // text that wraps makes it as wide as the room; a
                    // stretched item only needs it for the width of the lines
                    let stretched = it.align == AlignItems::Stretch && it.size_c.is_none() && !it.auto_cs && !it.auto_ce && inner_c_known.is_some() && !wrap;
                    if !row
                        && !stretched
                        && let Definite(room) = room
                        && let Some(w) = self.fit_width(it.node, c, room, Some(it.target), pct, Definite(it.target))
                    {
                        c = w;
                    }
                    clamp(c, it.min_c, it.max_c).max(it.pb_c)
                }
            };
        }

        line_cross.extend(lines.iter().map(|&(a, b)| items[a..b].iter().map(|it| it.hypo_c + it.margin_c()).fold(0.0, f32::max)));
        // --- Baselines (9.4 step 8): per line, how far the shared baseline
        //     is below the line's cross start ---------------------------------
        if any_baseline {
            for it in items.iter_mut().filter(|it| it.on_baseline()) {
                let known = from_mc(row, Some(it.target), Some(it.hypo_c));
                let avail = from_mc(row, Definite(it.target), Definite(it.hypo_c));
                it.baseline = self.compute(it.node, Inputs { baseline: true, ..Inputs::measure(known, pct, avail) }).baseline;
            }
            for (li, &(a, b)) in lines.iter().enumerate() {
                let on = || items[a..b].iter().filter(|it| it.on_baseline());
                let above = on().map(|it| it.cs + it.baseline).fold(0.0, f32::max);
                let below = on().map(|it| it.hypo_c + it.ce - it.baseline).fold(0.0, f32::max);
                line_cross[li] = line_cross[li].max(above + below);
                line_base.push(above);
            }
        }
        let nl = lines.len();
        let inner_cross = match inner_c_known {
            Some(v) => v,
            None => clamp(
                line_cross.iter().sum::<f32>() + gap_c * nl.saturating_sub(1) as f32,
                cross(row, min_inner),
                cross(row, max_inner),
            ),
        };
        line_pos.resize(nl, 0.0);
        if !wrap {
            if let Some(lc) = line_cross.first_mut() {
                *lc = inner_cross; // single-line container: the line fills it
            }
        } else if nl > 0 {
            // align-content (9.4 step 15 / 9.6)
            let total = line_cross.iter().sum::<f32>() + gap_c * (nl - 1) as f32;
            let free = inner_cross - total;
            if style.align_content == AlignContent::Stretch && free > 0.0 {
                for lc in line_cross.iter_mut() {
                    *lc += free / nl as f32;
                }
            }
            let (mut off, between) = distribute(content_distribution(style.align_content), free, nl);
            for i in 0..nl {
                line_pos[i] = off;
                off += line_cross[i] + gap_c + between;
            }
        }

        // --- Cross sizes and cross-axis alignment (9.4 step 11, 9.6) -----------
        for (li, &(a, b)) in lines.iter().enumerate() {
            let lc = line_cross[li];
            for it in items[a..b].iter_mut() {
                let stretch = it.align == AlignItems::Stretch && it.size_c.is_none() && !it.auto_cs && !it.auto_ce;
                it.cross = if stretch { clamp(lc - it.margin_c(), it.min_c, it.max_c).max(it.pb_c) } else { it.hypo_c };
                let free = lc - it.cross - it.margin_c();
                let off = if flip_cross {
                    let (off, extra_e, extra_s) = align_box(free, it.align, it.auto_ce, it.auto_cs);
                    it.cs += extra_s;
                    it.ce += extra_e;
                    off
                } else {
                    let (off, extra_s, extra_e) = align_box(free, it.align, it.auto_cs, it.auto_ce);
                    it.cs += extra_s;
                    it.ce += extra_e;
                    off
                };
                it.pos_c = line_pos[li] + if any_baseline && it.on_baseline() { line_base[li] - it.cs - it.baseline } else { off };
            }
        }
        if style.flex_wrap == FlexWrap::WrapReverse {
            // cross start and end change places: every margin box is mirrored
            for it in items.iter_mut() {
                it.pos_c = inner_cross - it.pos_c - it.cross - it.margin_c();
            }
        }

        let size_main = main(row, s.size).unwrap_or(inner_main + main(row, pb));
        let size_cross = cross(row, s.size).unwrap_or(inner_cross + cross(row, pb));
        let size = from_mc(row, size_main, size_cross);
        let (pad, bor) = (&bx.pad, &bx.bor);
        let (pms, pme, pcs) = if row {
            (pad.left + bor.left, pad.right + bor.right, pad.top + bor.top)
        } else {
            (pad.top + bor.top, pad.bottom + bor.bottom, pad.left + bor.left)
        };
        let pce = pad.right + bor.right;
        // where an item's border box starts: (main, cross)
        let origin = |it: &Item<T::NodeId>| {
            let mpos = if !rev { pms + it.pos_m + it.ms } else { size_main - pme - it.pos_m - it.me - it.target };
            let cpos = if flip_cross { size_cross - pce - it.pos_c - it.ce - it.cross } else { pcs + it.pos_c + it.cs };
            (mpos, cpos)
        };
        if inp.mode == Mode::Measure {
            let mut out = Output::sized(size);
            if inp.baseline {
                // the baseline of the first item, or the bottom of the box
                out.baseline = match items.first() {
                    Some(it) => {
                        let known = from_mc(row, Some(it.target), Some(it.cross));
                        let avail = from_mc(row, Definite(it.target), Definite(it.cross));
                        let (mpos, cpos) = origin(it);
                        (if row { cpos } else { mpos }) + self.compute(it.node, Inputs { baseline: true, ..Inputs::measure(known, pct, avail) }).baseline
                    }
                    None => size.height,
                };
            }
            return out;
        }

        // --- Final layout of children -----------------------------------------
        let mut ext = Extent::new(bx);
        let mut baseline = size.height;
        for (i, it) in items.iter().enumerate() {
            let (mpos, cpos) = origin(it);
            let first = inp.baseline && i == 0;
            let out = self.compute(
                it.node,
                Inputs {
                    known: from_mc(row, Some(it.target), Some(it.cross)),
                    parent: pct,
                    avail: from_mc(row, Definite(it.target), Definite(it.cross)),
                    ignore_size: 0,
                    // CSS 9.8: the flexed main size is definite only if the container's
                    // main size is; a cross size that was not definite while measuring
                    // (taken from content, then stretched) stays indefinite.
                    indefinite: main_indef | if it.known_c.is_none() && it.size_c.is_none() { cross_bit } else { 0 },
                    collapse: false,
                    baseline: first || (any_baseline && it.on_baseline()),
                    mode: Mode::Layout,
                },
            );
            let (x, y) = if row { (mpos, cpos) } else { (cpos, mpos) };
            if first {
                baseline = y + out.baseline;
            }
            let margin_end = if row { (it.me, it.ce) } else { (it.ce, it.me) };
            self.place(it.node, x, y, out, Some(margin_end), &mut ext);
        }
        // (an HTML button: the in-flow content is one centred block, see `Style::line_start`)
        let parent = match style.line_start {
            Some(_) if row => {
                let w: f32 = items.iter().map(|it| it.target + it.margin_m()).sum();
                let h = items.iter().map(|it| it.cross + it.margin_c()).fold(0.0, f32::max);
                StaticIn::Line(style, (w, h))
            }
            _ => StaticIn::Flex(style),
        };
        let content = self.finish(ext, abs, hidden, size, bx, parent);
        Output { size, content, baseline: if inp.baseline { baseline } else { 0.0 }, ..Output::ZERO }
    }

    /// Lay out an absolutely positioned child against the parent's padding box.
    /// `align`: where the static position is in `area` (the parent's
    /// content box, or its padding box in a grid) on each axis, 0 (start)
    /// to 1 (end) (see [`static_align`] and [`grid_static_align`]).
    /// `prtl`: the parent's direction (the start of `justify-self: start`).
    /// `at_y`: the static position on the block axis, from the parent's
    /// corner, where a block puts it (after the boxes before it).
    #[allow(clippy::too_many_arguments)]
    fn absolute(&mut self, c: T::NodeId, psize: Size<f32>, pbx: &Bx, (align, at_y): ((f32, f32), Option<f32>), area: StaticArea, prtl: bool, ext: &mut Extent) {
        let cs = self.tree.st(c);
        // a fixed child: against the root's space, as a box with no edges
        let fixed = cs.position == Position::Fixed;
        let no_edges = Bx { pad: Edges::all(0.0), bor: Edges::all(0.0), pb: Size { width: 0.0, height: 0.0 } };
        // (the parent's box: a fixed child with no insets on an axis sits at
        // its static position in it, as in CSS; see `Style::fixed_static`)
        let (own_size, own_bx) = (psize, pbx);
        let (psize, pbx) = if fixed { (self.cache.fixed_viewport(), &no_edges) } else { (psize, pbx) };
        let pbor = &pbx.bor;
        let cb = Size { width: (psize.width - hsum(pbor)).max(0.0), height: (psize.height - vsum(pbor)).max(0.0) };
        let base = Size { width: Some(cb.width), height: Some(cb.height) };
        let l = resolve(cs.inset.left, base.width);
        let r = resolve(cs.inset.right, base.width);
        let t = resolve(cs.inset.top, base.height);
        let b = resolve(cs.inset.bottom, base.height);
        let pb = box_edges(cs, base.width).pb;
        let Margins { v: Edges { top: mt, right: mr, bottom: mb, left: ml }, auto } = margins(cs, base.width);
        let limits = self.content_limits(c, cs, NONE, base, Definite(cb.width), 0);
        let s = node_sizes(cs, NONE, base, pb, 0, limits.as_ref());
        let mut w = s.size.width;
        let mut h = s.size.height;
        // (a replaced element is not stretched by its insets unless it is
        // `stretch`: its natural size, or the size its other side and
        // ratio give, CSS 2 10.3.8)
        let replaced = self.tree.is_replaced(c);
        if w.is_none()
            && !cs.size.width.is_intrinsic()
            && !aligned(cs.justify_self)
            && !(replaced && cs.justify_self == AlignSelf::Auto)
            && let (Some(l), Some(r)) = (l, r)
        {
            w = Some(clamp(cb.width - l - r - ml - mr, s.min.width, s.max.width).max(pb.width));
        }
        if h.is_none()
            && !cs.size.height.is_intrinsic()
            && !aligned(cs.align_self)
            && !(replaced && cs.align_self == AlignSelf::Auto)
            && let (Some(t), Some(b)) = (t, b)
        {
            h = Some(clamp(cb.height - t - b - mt - mb, s.min.height, s.max.height).max(pb.height));
        }
        if let Some(ar) = ratio(cs) {
            match (w, h) {
                (Some(w0), None) => h = Some(clamp(w0 / ar, s.min.height, s.max.height)),
                (None, Some(h0)) => w = Some(clamp(h0 * ar, s.min.width, s.max.width)),
                _ => {}
            }
        }
        if w.is_none() || h.is_none() {
            let aw = (cb.width - l.unwrap_or(0.0) - r.unwrap_or(0.0) - ml - mr).max(0.0);
            // (an auto height is the height of the content, as in CSS: the
            // room below the box does not squeeze it, also not a flex
            // column whose items could shrink)
            let ah = match h {
                Some(h) => Definite(h),
                None => MaxContent,
            };
            let mut out = self.compute(c, Inputs::measure(Size { width: w, height: h }, base, Size { width: Definite(aw), height: ah }));
            // Shrink-to-fit: never narrower than the min-content width, also
            // when the insets leave no room (a label at `left: 100%` of its
            // parent stays one word wide, as in CSS)
            if w.is_none() {
                let min = self.compute(c, Inputs::measure(Size { width: None, height: h }, base, Size { width: MinContent, height: ah })).size.width;
                // (and as wide as the room when its text wraps there)
                let fit = if min > out.size.width { Some(min) } else { self.fit_width(c, out.size.width, aw, h, base, ah) };
                if let Some(fit) = fit {
                    out = self.compute(c, Inputs::measure(Size { width: Some(fit), height: h }, base, Size { width: Definite(fit), height: ah }));
                }
            }
            w = Some(w.unwrap_or(out.size.width));
            h = Some(h.unwrap_or(out.size.height));
        }
        let (w, h) = (w.unwrap_or(0.0), h.unwrap_or(0.0));
        // Unset insets on both sides: the static position, in the parent's
        // content box: its start, or where a flex parent would put the
        // child as its only item (`align`); in a grid, where it would put
        // it as the only item of an area that is its padding box.
        // (right to left: `right` wins over `left`, and the static
        // position is the right edge of the content box)
        // (a fixed node: that static position is in its parent's box, from
        // the parent's corner; the frame adds the parent's place on that axis)
        let rtl = cs.rtl;
        let free = |content: f32, outer: f32| content - outer;
        // (the area's edges: start and end on each axis, from the parent's corner)
        let ob = &own_bx.bor;
        let (pad_l, pad_r, pad_t, pad_b) = match area {
            StaticArea::Content => (own_bx.pad.left, own_bx.pad.right, own_bx.pad.top, own_bx.pad.bottom),
            StaticArea::Padding | StaticArea::At(..) => (0.0, 0.0, 0.0, 0.0),
        };
        let (area_l, area_r) = (ob.left + pad_l, own_size.width - ob.right - pad_r);
        let (area_t, area_b) = (ob.top + pad_t, own_size.height - ob.bottom - pad_b);
        // both insets and an alignment: the box is aligned in the
        // containing block less the insets (CSS Align 3; a box larger than
        // that stays inside the containing block if it can, start first)
        // (`k`: 0 the left or top, 1 the right or bottom; `back`: the start
        // is the right, so it wins when the box fits nowhere)
        let in_insets = |k: f32, safety: u8, back: bool, start: f32, end: f32, cb: (f32, f32), outer: f32| {
            let mut at = start + k * (end - start - outer);
            if end - start < outer && safety != Style::UNSAFE {
                let (lo, hi) = (cb.0.min(start), cb.1.max(end));
                if safety == Style::SAFE {
                    // (safe: at the start)
                    at = if back { hi - outer } else { lo };
                } else if back {
                    at = at.max(lo).min(hi - outer);
                } else {
                    at = at.min(hi - outer).max(lo);
                }
            }
            at
        };
        let side = |a: AlignSelf, start_is_end: bool| inline_side(a, start_is_end, rtl);
        // both insets and an auto margin: the margin takes the room left
        // (both: half each; with too little room, across the start keeps
        // its margin, CSS 2 10.3.7; down both stay equal, 10.6.4)
        let share = |free: f32, s: bool, e: bool, across: bool, back: bool| match (s, e) {
            (true, true) if across && free < 0.0 => if back { free } else { 0.0 },
            (true, true) => free / 2.0,
            (true, false) => free,
            _ => 0.0,
        };
        let x = match (l, r) {
            (Some(l), Some(r)) if aligned(cs.justify_self) => {
                in_insets(side(cs.justify_self, prtl), cs.self_safety & 3, prtl, pbor.left + l, psize.width - pbor.right - r, (pbor.left, psize.width - pbor.right), w + ml + mr) + ml
            }
            (Some(l), Some(r)) if auto.left || auto.right => {
                let free = psize.width - pbor.right - r - pbor.left - l - w - ml - mr;
                pbor.left + l + ml + share(free, auto.left, auto.right, true, rtl)
            }
            (Some(l), None) => pbor.left + l + ml,
            (Some(l), Some(_)) if !rtl => pbor.left + l + ml,
            (_, Some(r)) => psize.width - pbor.right - r - mr - w,
            (None, None) if let StaticArea::At(at, _) = area => if rtl { at - mr - w } else { at + ml },
            (None, None) if rtl => area_r - mr - w - align.0 * free(area_r - area_l, w + ml + mr),
            (None, None) => area_l + ml + align.0 * free(area_r - area_l, w + ml + mr),
        };
        let y = match (t, b) {
            (Some(t), Some(b)) if aligned(cs.align_self) => {
                let k = match cs.align_self {
                    AlignSelf::SelfStart | AlignSelf::Left => 0.0,
                    AlignSelf::SelfEnd | AlignSelf::Right => 1.0,
                    a => side(a, false),
                };
                in_insets(k, cs.self_safety >> 2 & 3, false, pbor.top + t, psize.height - pbor.bottom - b, (pbor.top, psize.height - pbor.bottom), h + mt + mb) + mt
            }
            (Some(t), Some(b)) if auto.top || auto.bottom => {
                let free = psize.height - pbor.bottom - b - pbor.top - t - h - mt - mb;
                pbor.top + t + mt + share(free, auto.top, auto.bottom, false, false)
            }
            (Some(t), _) => pbor.top + t + mt,
            (None, Some(b)) => psize.height - pbor.bottom - b - mb - h,
            (None, None) if !fixed && let Some(y) = at_y => y + mt,
            (None, None) if let StaticArea::At(_, at) = area => at + mt,
            (None, None) => area_t + mt + align.1 * free(area_b - area_t, h + mt + mb),
        };
        let known = Size { width: Some(w), height: Some(h) };
        let avail = Size { width: Definite(w), height: Definite(h) };
        let out = self.compute(c, Inputs { mode: Mode::Layout, ..Inputs::measure(known, base, avail) });
        self.cache.set_absolute(self.tree.index(c));
        if fixed || cs.placed_later {
            // (not part of the parent's content: it does not scroll with it,
            // or the caller places it)
            self.set(c, x, y, out.size, out.content);
        } else {
            // (its margins do not count, and the padding does not go after it)
            self.place(c, x, y, out, None, ext);
        }
    }
}

/// An absolutely positioned box with this `align-self` or
/// `justify-self` and both insets on that axis is as large as its content
/// and aligned between the insets (`normal` and `stretch` fill the room).
fn aligned(a: AlignSelf) -> bool {
    !matches!(a, AlignSelf::Auto | AlignSelf::Stretch)
}

/// Where `justify-self` value `a` puts a box across the room on the
/// inline axis: 0 the left, 1 the right, 0.5 the middle. `prtl`: the
/// parent's direction (`start`, `end`), `rtl`: the box's own
/// (`self-start`, `self-end`).
fn inline_side(a: AlignSelf, prtl: bool, rtl: bool) -> f32 {
    match a {
        AlignSelf::Center => 0.5,
        AlignSelf::Left => 0.0,
        AlignSelf::Right => 1.0,
        AlignSelf::SelfStart => rtl as u8 as f32,
        AlignSelf::SelfEnd => !rtl as u8 as f32,
        AlignSelf::FlexEnd | AlignSelf::LastBaseline => !prtl as u8 as f32,
        _ => prtl as u8 as f32,
    }
}

/// The parent of an absolutely positioned child, for its static position.
#[derive(Clone, Copy)]
enum StaticIn<'a> {
    /// At the start of the content box (a multi-column box).
    Content(&'a Style),
    /// In a block: on the block axis after the in-flow boxes before it
    /// (the position of each absolute child, in order).
    Flow(&'a Style, &'a [f32]),
    /// A flex container (see [`static_align`]).
    Flex(&'a Style),
    /// A grid container (see [`grid_static_align`]).
    Grid(&'a Style),
    /// An HTML button (see [`Style::line_start`]), with the size of its
    /// in-flow content (across, down).
    Line(&'a Style, (f32, f32)),
}

/// The box a static position is aligned in.
#[derive(Clone, Copy)]
enum StaticArea {
    Content,
    Padding,
    /// A point (x, y) from the parent's corner: the box's corner is there
    /// (in right to left its right top corner).
    At(f32, f32),
}

/// Where a grid container puts an absolutely positioned child with no
/// insets (its static position, CSS Grid 9.4): as if it were the only
/// item of a grid area whose edges are the padding edges of the grid, by
/// `justify-self` (or the grid's `justify-items`) and `align-self` (or
/// `align-items`). `stretch` and `baseline` are the start. Values as in
/// [`static_align`].
fn grid_static_align(parent: &Style, child: &Style) -> (f32, f32) {
    let f = |a: AlignItems| match a {
        AlignItems::FlexEnd => 1.0,
        AlignItems::Center => 0.5,
        _ => 0.0,
    };
    (f(self_align(child.justify_self, parent.grid().justify_items)), f(self_align(child.align_self, parent.align_items)))
}

/// Where a flex container puts an absolutely positioned child with no
/// insets (its static position, CSS Flexbox 4.1): as if it were the only
/// flex item, by `justify-content` on the main axis and `align-self` (or
/// the parent's `align-items`) on the cross axis. 0 is the start of the
/// content box, 1 its end, per physical axis (x, y); in right to left
/// x counts from the right.
fn static_align(parent: &Style, child: &Style) -> (f32, f32) {
    use FlexDirection::*;
    let main = match parent.justify_content {
        JustifyContent::Normal | JustifyContent::FlexStart | JustifyContent::SpaceBetween => 0.0,
        JustifyContent::FlexEnd => 1.0,
        JustifyContent::Center | JustifyContent::SpaceAround | JustifyContent::SpaceEvenly => 0.5,
    };
    let cross = match child.align_self {
        AlignSelf::FlexEnd | AlignSelf::SelfEnd | AlignSelf::Right => 1.0,
        AlignSelf::Center => 0.5,
        AlignSelf::Auto | AlignSelf::LastBaseline => match parent.align_items {
            AlignItems::FlexEnd => 1.0,
            AlignItems::Center => 0.5,
            _ => 0.0,
        },
        _ => 0.0,
    };
    let cross = if parent.flex_wrap == FlexWrap::WrapReverse { 1.0 - cross } else { cross };
    match parent.flex_direction {
        Row => (main, cross),
        RowReverse => (1.0 - main, cross),
        Column => (cross, main),
        ColumnReverse => (cross, 1.0 - main),
    }
}
