//! Private flexbox implementation behind [`crate::compute_layout`].
//!
//! Structure (modelled on the CSS Flexbox Level 1 algorithm, section 9):
//! - [`Ctx::compute`] sizes (and in `Mode::Layout` also lays out) one node
//!   under a set of constraints. Measure-mode results are cached per call of
//!   `compute_layout`, keyed by node + quantised constraints, so every node is
//!   measured a bounded number of times regardless of nesting depth.
//! - Leaves (no children) are sized through [`LayoutTree::measure`].
//! - Containers run the flex algorithm in [`Ctx::flex`].
//!
//! Sizing model: `size`, `min_size`, `max_size` and `flex_basis` refer to the
//! **border box** (`box-sizing: border-box`, as in Yoga/Taffy/React Native).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::{
    AlignContent, AlignItems, AlignSelf, AvailableSpace, Dimension, Display, Edges, FlexDirection, FlexWrap,
    JustifyContent, Layout, LayoutTree, Overflow, Position, Rect, Size, Style,
};
use AvailableSpace::{Definite, MaxContent, MinContent};

// ---------------------------------------------------------------------------
// Small fast hasher (FxHash-style) so the cache stays cheap. Zero deps.
// ---------------------------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct FxHasher {
    hash: u64,
}

const FX_K: u64 = 0xf135_7aea_2e62_a9c5;

impl FxHasher {
    #[inline]
    fn add(&mut self, w: u64) {
        self.hash = self.hash.wrapping_add(w).wrapping_mul(FX_K);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for c in chunks {
            self.add(u64::from_le_bytes(*c));
        }
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            self.add(u64::from_le_bytes(buf));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.add(i as u64)
    }
    fn write_u16(&mut self, i: u16) {
        self.add(i as u64)
    }
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64)
    }
    fn write_i32(&mut self, i: i32) {
        self.add(i as u32 as u64)
    }
    fn write_u64(&mut self, i: u64) {
        self.add(i)
    }
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64)
    }
    fn finish(&self) -> u64 {
        self.hash.rotate_left(26)
    }
}

type FxBuild = BuildHasherDefault<FxHasher>;

/// Quantised measurement constraints:
/// [known w, known h, avail w, avail h, parent w, parent h, ignore_size].
type Key = [i32; 7];

/// Per-node measurement cache: a few constraint sets per node stored inline
/// (good locality; one small hash lookup per node). Nodes that see more
/// constraint sets spill into `Ctx::overflow`, so nothing is ever evicted.
const SLOTS: usize = 8;

#[derive(Clone, Copy)]
struct NodeCache {
    keys: [Key; SLOTS],
    sizes: [Size<f32>; SLOTS],
    len: u8,
}

impl NodeCache {
    const EMPTY: NodeCache =
        NodeCache { keys: [[0; 7]; SLOTS], sizes: [Size { width: 0.0, height: 0.0 }; SLOTS], len: 0 };
    fn get(&self, k: &Key) -> Option<Size<f32>> {
        (0..self.len as usize).find(|&i| self.keys[i] == *k).map(|i| self.sizes[i])
    }
    fn full(&self) -> bool {
        self.len as usize == SLOTS
    }
    fn insert(&mut self, k: Key, v: Size<f32>) {
        let i = self.len as usize;
        self.keys[i] = k;
        self.sizes[i] = v;
        self.len += 1;
    }
}

/// Quantise a non-negative length to 1/64 px. Negative values are tags.
fn q(v: f32) -> i32 {
    (v.max(0.0) * 64.0).round().min(2.0e9) as i32
}
fn q_opt(v: Option<f32>) -> i32 {
    v.map_or(-1, q)
}
fn q_avail(a: AvailableSpace) -> i32 {
    match a {
        Definite(v) => q(v),
        MinContent => -1,
        MaxContent => -2,
    }
}

// ---------------------------------------------------------------------------
// Inputs / outputs
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Only compute the border-box size (cached).
    Measure,
    /// Compute size and write layouts of all descendants (not cached; runs once per node).
    Layout,
}

#[derive(Clone, Copy)]
struct Inputs {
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
    mode: Mode,
}

#[derive(Clone, Copy, Default)]
struct Output {
    size: Size<f32>,
    content: Size<f32>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const EPS: f32 = 1e-3;

#[inline]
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
        Dimension::Auto => None,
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

/// Padding (percent of containing block width, as in CSS) and border widths.
fn box_edges(style: &Style, base_w: Option<f32>) -> (Edges<f32>, Edges<f32>) {
    let p = |d: Dimension| resolve(d, base_w).unwrap_or(0.0).max(0.0);
    let b = |v: f32| san(v).max(0.0);
    (
        Edges {
            top: p(style.padding.top),
            right: p(style.padding.right),
            bottom: p(style.padding.bottom),
            left: p(style.padding.left),
        },
        Edges {
            top: b(style.border.top),
            right: b(style.border.right),
            bottom: b(style.border.bottom),
            left: b(style.border.left),
        },
    )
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
    let p = |d: Dimension| matches!(d, Dimension::Percent(_));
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

/// Resolve a node's own border-box size from `known` / style / aspect ratio.
fn node_sizes(style: &Style, known: Size<Option<f32>>, parent: Size<Option<f32>>, pb: Size<f32>, ignore: u8) -> Sizes {
    let min = Size {
        width: resolve(style.min_size.width, parent.width),
        height: resolve(style.min_size.height, parent.height),
    };
    let max = Size {
        width: resolve(style.max_size.width, parent.width),
        height: resolve(style.max_size.height, parent.height),
    };
    let own = |d: Dimension, bit: u8| if ignore & bit != 0 { Dimension::Auto } else { d };
    let mut w =
        known.width.or_else(|| resolve(own(style.size.width, 1), parent.width).map(|v| clamp(v, min.width, max.width)));
    let mut h = known
        .height
        .or_else(|| resolve(own(style.size.height, 2), parent.height).map(|v| clamp(v, min.height, max.height)));
    if let Some(ar) = ratio(style).filter(|_| ignore == 0) {
        match (w, h) {
            (Some(w0), None) => h = Some(clamp(w0 / ar, min.height, max.height)),
            (None, Some(h0)) => w = Some(clamp(h0 * ar, min.width, max.width)),
            _ => {}
        }
    }
    Sizes { size: Size { width: w.map(|v| v.max(pb.width)), height: h.map(|v| v.max(pb.height)) }, min, max }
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
}

#[derive(Clone, Copy)]
struct Fc {
    row: bool,
    /// Definite content-box size: percentage base for the items.
    pct: Size<Option<f32>>,
    avail_inner: Size<AvailableSpace>,
}

fn make_item<N>(fc: &Fc, node: N, cs: &Style, align_items: AlignItems) -> Item<N> {
    let row = fc.row;
    let base_w = fc.pct.width;
    let (pad, bor) = box_edges(cs, base_w);
    let pb = Size { width: hsum(&pad) + hsum(&bor), height: vsum(&pad) + vsum(&bor) };
    let s = node_sizes(cs, Size { width: None, height: None }, fc.pct, pb, 0);
    let mres = |d: Dimension| -> (f32, bool) {
        match d {
            Dimension::Auto => (0.0, true),
            d => (resolve(d, base_w).unwrap_or(0.0), false),
        }
    };
    let (ml, al) = mres(cs.margin.left);
    let (mr, ar) = mres(cs.margin.right);
    let (mt, at) = mres(cs.margin.top);
    let (mb, ab) = mres(cs.margin.bottom);
    let (ms, auto_ms, me, auto_me, cst, auto_cs, ce, auto_ce) =
        if row { (ml, al, mr, ar, mt, at, mb, ab) } else { (mt, at, mb, ab, ml, al, mr, ar) };
    let align = match cs.align_self {
        AlignSelf::Auto => align_items,
        AlignSelf::FlexStart => AlignItems::FlexStart,
        AlignSelf::FlexEnd => AlignItems::FlexEnd,
        AlignSelf::Center => AlignItems::Center,
        AlignSelf::Stretch => AlignItems::Stretch,
    };
    let g = |v: f32| san(v).max(0.0);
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
    }
}

/// (initial offset, extra space between items) for distributing `free` over `n` boxes.
fn distribute(mode: JustifyContent, free: f32, n: usize) -> (f32, f32) {
    let nf = n.max(1) as f32;
    match mode {
        JustifyContent::FlexStart => (0.0, 0.0),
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
    ids: HashMap<T::NodeId, u32, FxBuild>,
    cache: Vec<NodeCache>,
    overflow: HashMap<(u32, Key), Size<f32>, FxBuild>,
    out: Vec<(T::NodeId, Layout)>,
}

pub(crate) fn compute_root<T: LayoutTree>(tree: &mut T, root: T::NodeId, available: Size<AvailableSpace>) {
    let available = Size { width: san_avail(available.width), height: san_avail(available.height) };
    let mut ctx =
        Ctx { tree: &*tree, ids: HashMap::default(), cache: Vec::new(), overflow: HashMap::default(), out: Vec::new() };
    ctx.root(root, available);
    let out = std::mem::take(&mut ctx.out);
    for (node, layout) in out {
        tree.set_layout(node, layout);
    }
}

impl<'t, T: LayoutTree> Ctx<'t, T> {
    fn root(&mut self, root: T::NodeId, available: Size<AvailableSpace>) {
        let style = self.tree.style(root);
        if style.display == Display::None {
            self.hide(root);
            return;
        }
        let parent = Size { width: definite(available.width), height: definite(available.height) };
        let (pad, bor) = box_edges(style, parent.width);
        let pb = Size { width: hsum(&pad) + hsum(&bor), height: vsum(&pad) + vsum(&bor) };
        let s = node_sizes(style, Size { width: None, height: None }, parent, pb, 0);
        // Root rule: an auto width fills a definite available width (like a CSS
        // block); an auto height is the content height.
        let width = s.size.width.or_else(|| parent.width.map(|a| clamp(a, s.min.width, s.max.width).max(pb.width)));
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
            Inputs { known: Size { width, height }, parent, avail, ignore_size: 0, indefinite: 0, mode: Mode::Layout },
        );
        self.set(root, 0.0, 0.0, out.size, out.content);
    }

    fn set(&mut self, node: T::NodeId, x: f32, y: f32, size: Size<f32>, content: Size<f32>) {
        self.out.push((
            node,
            Layout {
                rect: Rect { x: san(x), y: san(y), width: san(size.width).max(0.0), height: san(size.height).max(0.0) },
                content_size: Size { width: san(content.width).max(0.0), height: san(content.height).max(0.0) },
            },
        ));
    }

    /// display: none -> zero layout for the whole subtree.
    fn hide(&mut self, node: T::NodeId) {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            self.out.push((n, Layout::default()));
            for i in 0..self.tree.child_count(n) {
                stack.push(self.tree.child(n, i));
            }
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
        // A node only uses its containing block for its own percentages; drop
        // the axes it does not use so the cache hits across passes.
        let (uses_w, uses_h) = percent_bases(self.tree.style(node));
        inp.parent.width = inp.parent.width.and_then(finite).filter(|_| uses_w);
        inp.parent.height = inp.parent.height.and_then(finite).filter(|_| uses_h);

        let key = if inp.mode == Mode::Measure {
            let k: Key = [
                q_opt(inp.known.width),
                q_opt(inp.known.height),
                q_avail(inp.avail.width),
                q_avail(inp.avail.height),
                q_opt(inp.parent.width),
                q_opt(inp.parent.height),
                inp.ignore_size as i32 | (inp.indefinite as i32) << 4,
            ];
            let cache = &mut self.cache;
            let idx = *self.ids.entry(node).or_insert_with(|| {
                cache.push(NodeCache::EMPTY);
                (cache.len() - 1) as u32
            }) as usize;
            let slot = &self.cache[idx];
            let hit = match slot.get(&k) {
                None if slot.full() => self.overflow.get(&(idx as u32, k)).copied(),
                h => h,
            };
            if let Some(size) = hit {
                return Output { size, content: Size::default() };
            }
            Some((idx, k))
        } else {
            None
        };

        let style = self.tree.style(node);
        let out =
            if self.tree.child_count(node) == 0 { self.leaf(node, style, inp) } else { self.flex(node, style, inp) };
        if let Some((idx, k)) = key {
            if self.cache[idx].full() {
                self.overflow.insert((idx as u32, k), out.size);
            } else {
                self.cache[idx].insert(k, out.size);
            }
        }
        out
    }

    fn leaf(&mut self, node: T::NodeId, style: &Style, inp: Inputs) -> Output {
        let (pad, bor) = box_edges(style, inp.parent.width);
        let pb = Size { width: hsum(&pad) + hsum(&bor), height: vsum(&pad) + vsum(&bor) };
        let s = node_sizes(style, inp.known, inp.parent, pb, inp.ignore_size);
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
                let m = self.tree.measure(node, known_c, avail_c).unwrap_or_default();
                let mw = san(m.width).max(0.0) + pb.width;
                let mh = san(m.height).max(0.0) + pb.height;
                let w = kw.unwrap_or_else(|| clamp(mw, s.min.width, s.max.width));
                let mut h = kh.unwrap_or_else(|| clamp(mh, s.min.height, s.max.height));
                if let (Some(ar), None, None) = (ratio(style), kw, kh) {
                    h = clamp(w / ar, s.min.height, s.max.height);
                }
                (w.max(pb.width), h.max(pb.height))
            }
        };
        Output {
            size: Size { width: w, height: h },
            content: Size { width: (w - hsum(&bor)).max(0.0), height: (h - vsum(&bor)).max(0.0) },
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
                known: from_mc(fc.row, None, it.known_c),
                parent: fc.pct,
                avail: from_mc(fc.row, main_avail, ac),
                ignore_size: if content_only { if fc.row { 1 } else { 2 } } else { 0 },
                indefinite: 0,
                mode: Mode::Measure,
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
            for it in items.iter_mut() {
                if it.auto_min_pending {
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
        let row = matches!(style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        let rev = matches!(style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
        let wrap = style.flex_wrap == FlexWrap::Wrap;
        let (pad, bor) = box_edges(style, inp.parent.width);
        let pb = Size { width: hsum(&pad) + hsum(&bor), height: vsum(&pad) + vsum(&bor) };
        let s = node_sizes(style, inp.known, inp.parent, pb, inp.ignore_size);

        if inp.mode == Mode::Measure
            && let (Some(w), Some(h)) = (s.size.width, s.size.height)
        {
            return Output { size: Size { width: w, height: h }, content: Size::default() };
        }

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
        let avail_inner = Size {
            width: avail_axis(inner_known.width, inp.avail.width, s.min.width, s.max.width, pb.width),
            height: avail_axis(inner_known.height, inp.avail.height, s.min.height, s.max.height, pb.height),
        };
        // A specified size stays definite even if the parent flagged the axis.
        let styled_w = resolve(style.size.width, inp.parent.width).is_some();
        let styled_h = resolve(style.size.height, inp.parent.height).is_some();
        let definite = |v: Option<f32>, bit: u8, styled: bool| v.filter(|_| styled || inp.indefinite & bit == 0);
        let pct =
            Size { width: definite(inner_known.width, 1, styled_w), height: definite(inner_known.height, 2, styled_h) };
        let fc = Fc { row, pct, avail_inner };
        let gw = san(style.gap.width).max(0.0);
        let gh = san(style.gap.height).max(0.0);
        let (gap_m, gap_c) = if row { (gw, gh) } else { (gh, gw) };

        // --- Collect children -------------------------------------------------
        let n = self.tree.child_count(node);
        let mut items: Vec<Item<T::NodeId>> = Vec::with_capacity(n);
        let mut abs = Vec::new();
        let mut hidden = Vec::new();
        for i in 0..n {
            let c = self.tree.child(node, i);
            let cs = self.tree.style(c);
            if cs.display == Display::None {
                hidden.push(c);
            } else if cs.position == Position::Absolute {
                abs.push(c);
            } else {
                items.push(make_item(&fc, c, cs, style.align_items));
            }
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
                    it.basis = b.max(0.0);
                    it.basis_explicit = true;
                }
                None => {
                    it.basis = match it.size_m {
                        Some(sz) => sz,
                        None => self.measure_main(it, &fc, content_mode),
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
        let mut lines: Vec<(usize, usize)> = Vec::new();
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
        for &(a, b) in &lines {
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
        for &(a, b) in &lines {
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
                    let out = self.compute(
                        it.node,
                        Inputs {
                            known: from_mc(row, Some(it.target), None),
                            parent: pct,
                            avail: from_mc(row, Definite(it.target), item_cross_avail(row, cross_avail, it.margin_c())),
                            ignore_size: 0,
                            indefinite: main_indef,
                            mode: Mode::Measure,
                        },
                    );
                    clamp(cross(row, out.size), it.min_c, it.max_c).max(it.pb_c)
                }
            };
        }

        let mut line_cross: Vec<f32> = lines
            .iter()
            .map(|&(a, b)| items[a..b].iter().map(|it| it.hypo_c + it.margin_c()).fold(0.0, f32::max))
            .collect();
        let nl = lines.len();
        let inner_cross = match inner_c_known {
            Some(v) => v,
            None => clamp(
                line_cross.iter().sum::<f32>() + gap_c * nl.saturating_sub(1) as f32,
                cross(row, min_inner),
                cross(row, max_inner),
            ),
        };
        let mut line_pos = vec![0.0f32; nl];
        if !wrap {
            if let Some(lc) = line_cross.first_mut() {
                *lc = inner_cross; // single-line container: the line fills it
            }
        } else if nl > 0 {
            // align-content (9.4 step 15 / 9.6)
            let total = line_cross.iter().sum::<f32>() + gap_c * (nl - 1) as f32;
            let free = inner_cross - total;
            let nf = nl as f32;
            let (mut off, between) = match style.align_content {
                AlignContent::Stretch => {
                    if free > 0.0 {
                        for lc in line_cross.iter_mut() {
                            *lc += free / nf;
                        }
                    }
                    (0.0, 0.0)
                }
                AlignContent::FlexStart => (0.0, 0.0),
                AlignContent::FlexEnd => (free, 0.0),
                AlignContent::Center => (free / 2.0, 0.0),
                AlignContent::SpaceBetween => {
                    if free > 0.0 && nl > 1 {
                        (0.0, free / (nf - 1.0))
                    } else {
                        (0.0, 0.0)
                    }
                }
                AlignContent::SpaceAround => {
                    if free > 0.0 {
                        (free / nf / 2.0, free / nf)
                    } else {
                        (free / 2.0, 0.0)
                    }
                }
            };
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
                let off = if it.auto_cs || it.auto_ce {
                    if free > 0.0 {
                        match (it.auto_cs, it.auto_ce) {
                            (true, true) => {
                                it.cs += free / 2.0;
                                it.ce += free / 2.0;
                            }
                            (true, false) => it.cs += free,
                            _ => it.ce += free,
                        }
                    }
                    0.0
                } else {
                    match it.align {
                        AlignItems::FlexStart | AlignItems::Stretch => 0.0,
                        AlignItems::FlexEnd => free,
                        AlignItems::Center => free / 2.0,
                    }
                };
                it.pos_c = line_pos[li] + off;
            }
        }

        let size_main = main(row, s.size).unwrap_or(inner_main + main(row, pb));
        let size_cross = cross(row, s.size).unwrap_or(inner_cross + cross(row, pb));
        let size = from_mc(row, size_main, size_cross);
        if inp.mode == Mode::Measure {
            return Output { size, content: Size::default() };
        }

        // --- Final layout of children -----------------------------------------
        let (pms, pme, pcs) = if row {
            (pad.left + bor.left, pad.right + bor.right, pad.top + bor.top)
        } else {
            (pad.top + bor.top, pad.bottom + bor.bottom, pad.left + bor.left)
        };
        let mut ext = Size { width: bor.left + pad.left, height: bor.top + pad.top };
        for it in &items {
            let mpos = if !rev { pms + it.pos_m + it.ms } else { size_main - pme - it.pos_m - it.me - it.target };
            let cpos = pcs + it.pos_c + it.cs;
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
                    mode: Mode::Layout,
                },
            );
            let (x, y) = if row { (mpos, cpos) } else { (cpos, mpos) };
            self.set(it.node, x, y, out.size, out.content);
            let (mr, mb) = if row { (it.me, it.ce) } else { (it.ce, it.me) };
            ext.width = ext.width.max(x + out.size.width + mr);
            ext.height = ext.height.max(y + out.size.height + mb);
        }
        for c in abs {
            let (x, y, w, h, mr, mb) = self.absolute(c, size, &pad, &bor);
            ext.width = ext.width.max(x + w + mr);
            ext.height = ext.height.max(y + h + mb);
        }
        for c in hidden {
            self.hide(c);
        }
        let content = Size {
            width: (ext.width - bor.left + pad.right).max(0.0),
            height: (ext.height - bor.top + pad.bottom).max(0.0),
        };
        Output { size, content }
    }

    /// Lay out an absolutely positioned child against the parent's padding box.
    /// Returns (x, y, w, h, margin-right, margin-bottom).
    fn absolute(
        &mut self,
        c: T::NodeId,
        psize: Size<f32>,
        ppad: &Edges<f32>,
        pbor: &Edges<f32>,
    ) -> (f32, f32, f32, f32, f32, f32) {
        let cs = self.tree.style(c);
        let cb = Size { width: (psize.width - hsum(pbor)).max(0.0), height: (psize.height - vsum(pbor)).max(0.0) };
        let base = Size { width: Some(cb.width), height: Some(cb.height) };
        let l = resolve(cs.inset.left, base.width);
        let r = resolve(cs.inset.right, base.width);
        let t = resolve(cs.inset.top, base.height);
        let b = resolve(cs.inset.bottom, base.height);
        let (pad, bor) = box_edges(cs, base.width);
        let pb = Size { width: hsum(&pad) + hsum(&bor), height: vsum(&pad) + vsum(&bor) };
        let m = |d: Dimension| resolve(d, base.width).unwrap_or(0.0);
        let (ml, mr, mt, mb) = (m(cs.margin.left), m(cs.margin.right), m(cs.margin.top), m(cs.margin.bottom));
        let s = node_sizes(cs, Size { width: None, height: None }, base, pb, 0);
        let mut w = s.size.width;
        let mut h = s.size.height;
        if w.is_none()
            && let (Some(l), Some(r)) = (l, r)
        {
            w = Some(clamp(cb.width - l - r - ml - mr, s.min.width, s.max.width).max(pb.width));
        }
        if h.is_none()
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
            let ah = (cb.height - t.unwrap_or(0.0) - b.unwrap_or(0.0) - mt - mb).max(0.0);
            let out = self.compute(
                c,
                Inputs {
                    known: Size { width: w, height: h },
                    parent: base,
                    avail: Size { width: Definite(aw), height: Definite(ah) },
                    ignore_size: 0,
                    indefinite: 0,
                    mode: Mode::Measure,
                },
            );
            w = Some(w.unwrap_or(out.size.width));
            h = Some(h.unwrap_or(out.size.height));
        }
        let (w, h) = (w.unwrap_or(0.0), h.unwrap_or(0.0));
        // Unset insets on both sides: static position = parent content-box start.
        let x = match (l, r) {
            (Some(l), _) => pbor.left + l + ml,
            (None, Some(r)) => psize.width - pbor.right - r - mr - w,
            (None, None) => pbor.left + ppad.left + ml,
        };
        let y = match (t, b) {
            (Some(t), _) => pbor.top + t + mt,
            (None, Some(b)) => psize.height - pbor.bottom - b - mb - h,
            (None, None) => pbor.top + ppad.top + mt,
        };
        let out = self.compute(
            c,
            Inputs {
                known: Size { width: Some(w), height: Some(h) },
                parent: base,
                avail: Size { width: Definite(w), height: Definite(h) },
                ignore_size: 0,
                indefinite: 0,
                mode: Mode::Layout,
            },
        );
        self.set(c, x, y, out.size, out.content);
        (x, y, out.size.width, out.size.height, mr, mb)
    }
}
