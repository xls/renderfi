//! CSS anchor positioning: absolutely and fixed positioned nodes placed
//! next to other nodes, their anchors (`anchor-name`, `position-anchor`,
//! `anchor()`, `anchor-size()`, `position-area`, `anchor-center`,
//! `position-try-fallbacks`, `@position-try`, `position-visibility`).
//!
//! How it works:
//!
//! - rf-layout lays an anchored node out as if its anchor values were
//!   `auto` (the style has `auto` there; `rf_core::anchoring` keeps them).
//! - After the layout, when every other box has its place in the window,
//!   `place_anchored` places the anchored nodes again, in tree order (so an
//!   anchored node can be the anchor of a later one). For each it finds the
//!   anchors (the last acceptable node with the name, in tree order), works
//!   out the containing block, the insets, the size and the place of each
//!   option (its own values, then each entry of `position-try-fallbacks`),
//!   takes the first whose box fits, lays out its subtree at that size (the
//!   layout cache does nothing when the size is the same) and places it.
//! - A node with fallbacks keeps the last option that fit (CSS: the last
//!   successful position option, `LastTry`). On the next placing it tries
//!   that one first and keeps it while it fits; only when it stops fitting
//!   are the options tried again in order. When none fits, it stays at the
//!   last one that fit. So a node whose anchor moves does not jump back to
//!   an earlier option at each step. The option is forgotten when the node
//!   is not laid out (`display: none`, a closed popover, out of the tree),
//!   or when `position-try-fallbacks`, `position-try-order`,
//!   `position-area`, `position-anchor` or a `@position-try` rule it names
//!   changes. `invalidate` keeps it, so a full update places the node as
//!   the incremental one does.
//! - The anchors' boxes are taken as they are drawn: with the scroll offsets
//!   of now. When a scroll offset changes later, the node is drawn moved by
//!   as much as its default anchor moved (`anchor_off`, through the sticky
//!   code path), with no layout. Only a node that tries other places or
//!   hides when it does not fit asks for this pass again
//!   (`anchors_scrolled`).
//! - `position-visibility` is checked where the node is drawn and hit.
//!
//! An app without anchored nodes pays a test of an empty map per update.

use super::*;
use rf_core::anchoring::{AnchorExpr, AnchorFn, AnchorLen, AnchorSide, AnchorWhat, FLIP_BLOCK, FLIP_INLINE, FLIP_START, PositionAnchor, PositionArea, SelfAlign, TryOrder, TryPlace, VISIBLE_ANCHORS, VISIBLE_NO_OVERFLOW};

/// What the last placing of an anchored node found.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Anchored {
    /// The default anchor (`None`: it has none, or none was found).
    pub(crate) anchor: Option<NodeId>,
    /// How far the scroll offsets between the default anchor and the node
    /// had moved the anchor when the node was placed (`scroll_between`).
    /// A node that tries other places is placed with the scroll offsets of
    /// now; the others as if nothing were scrolled (their places then do
    /// not depend on the scroll offsets: only where they are drawn does).
    snap: (f32, f32),
    /// For a node that tries other places: each anchor it used, with its
    /// `scroll_between` then. When one of these moves, it is placed again.
    used: Box<[(NodeId, (f32, f32))]>,
    /// No place fits and `position-visibility: no-overflow`: not drawn.
    overflows: bool,
    /// `position-visibility: anchors-visible`.
    watch: bool,
    /// It has fallbacks or `no-overflow`: a scroll offset that moves the
    /// anchor asks for another placing.
    tries: bool,
    /// The place used: 0 for the node's own values, k for the k-th entry
    /// of `position-try-fallbacks`.
    pub(crate) option: u32,
    /// The local box this pass gave the node, and where rf-layout had put
    /// it (its static place, for an axis without insets).
    placed: Option<L::Rect>,
    static_at: (f32, f32),
}

/// The last option of an anchored node with fallbacks that fit, with the
/// values that make it forgotten when they change.
#[derive(Clone, Debug)]
pub(crate) struct LastTry {
    option: u32,
    style: Arc<rf_core::anchoring::AnchorStyle>,
    rules: Vec<Option<TryPlace>>,
}

impl LastTry {
    /// Is it still the option to keep for a node with these values?
    fn holds(&self, ast: &Arc<rf_core::anchoring::AnchorStyle>, rules: &[Option<TryPlace>]) -> bool {
        let (a, b) = (&*self.style, &**ast);
        (Arc::ptr_eq(&self.style, ast) || (a.tries == b.tries && a.order == b.order && a.area == b.area && a.default == b.default)) && self.rules == rules
    }
}

/// A box in the coordinates of the positioned node's local box (from its
/// parent's corner, or the window's for a fixed node): its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bx {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Bx {
    fn range(&self, y: bool) -> (f32, f32) {
        if y { (self.y0, self.y1) } else { (self.x0, self.x1) }
    }
}

/// One value of a place: a plain length or one with anchor functions.
#[derive(Clone, Copy)]
enum Val<'a> {
    Dim(L::Dimension),
    Expr(&'a AnchorExpr),
}

impl<'a> Val<'a> {
    fn of(l: &'a AnchorLen) -> Val<'a> {
        match l {
            AnchorLen::Dim(d) => Val::Dim(*d),
            AnchorLen::Expr(e) => Val::Expr(e),
        }
    }
}

/// The values of one place an anchored node can take.
#[derive(Clone, Copy)]
struct Place<'a> {
    /// top, right, bottom, left
    inset: [Val<'a>; 4],
    margin: [Val<'a>; 4],
    /// width, height, min-width, min-height, max-width, max-height
    size: [Val<'a>; 6],
    justify: SelfAlign,
    align: SelfAlign,
    area: Option<PositionArea>,
    anchor: PositionAnchor,
    /// The flips done to it (`FLIP_BLOCK` ...): the anchor functions in its
    /// values flip their sides too.
    flips: u8,
}

impl<'a> Place<'a> {
    fn flip(&mut self, flips: u8) {
        if flips & FLIP_BLOCK != 0 {
            self.inset.swap(0, 2);
            self.margin.swap(0, 2);
            self.align = self.align.flip();
            self.area = self.area.map(PositionArea::flip_y);
        }
        if flips & FLIP_INLINE != 0 {
            self.inset.swap(1, 3);
            self.margin.swap(1, 3);
            self.justify = self.justify.flip();
            self.area = self.area.map(PositionArea::flip_x);
        }
        if flips & FLIP_START != 0 {
            // top with left, bottom with right; widths with heights
            self.inset.swap(0, 3);
            self.inset.swap(1, 2);
            self.margin.swap(0, 3);
            self.margin.swap(1, 2);
            for k in [0, 2, 4] {
                self.size.swap(k, k + 1);
            }
            std::mem::swap(&mut self.justify, &mut self.align);
            self.area = self.area.map(PositionArea::swap);
        }
        self.flips |= flips;
    }

    /// Put the values of an `@position-try` rule on top.
    fn with(mut self, t: &'a TryPlace) -> Self {
        for (to, from) in self.inset.iter_mut().chain(&mut self.margin).chain(&mut self.size).zip(t.inset.iter().chain(&t.margin).chain(&t.size)) {
            if let Some(v) = from {
                *to = Val::of(v);
            }
        }
        self.justify = t.justify.unwrap_or(self.justify);
        self.align = t.align.unwrap_or(self.align);
        self.anchor = t.anchor.unwrap_or(self.anchor);
        self.area = t.area.unwrap_or(self.area);
        self
    }
}

/// A side of `anchor()` after the flips of the place it is in. `was_y`:
/// the value was in a vertical property before the flips.
fn flip_side(side: AnchorSide, flips: u8, was_y: bool) -> AnchorSide {
    use AnchorSide::*;
    let along = |s: AnchorSide, on: bool| match s {
        Start if on => End,
        End if on => Start,
        SelfStart if on => SelfEnd,
        SelfEnd if on => SelfStart,
        Percent(p) if on => Percent(100.0 - p),
        s => s,
    };
    let mut s = side;
    if flips & FLIP_BLOCK != 0 {
        s = match s {
            Top => Bottom,
            Bottom => Top,
            s => along(s, was_y),
        };
    }
    if flips & FLIP_INLINE != 0 {
        s = match s {
            Left => Right,
            Right => Left,
            s => along(s, !was_y),
        };
    }
    if flips & FLIP_START != 0 {
        s = match s {
            Top => Left,
            Left => Top,
            Bottom => Right,
            Right => Bottom,
            s => s,
        };
    }
    s
}

/// A place to try: its number in the list, its default anchor and that
/// anchor's box, its axes.
type Tried = (u32, Option<NodeId>, Option<Bx>, [Axis; 2]);

/// What kind of property a value is in: `anchor()` is valid in insets only.
#[derive(Clone, Copy, PartialEq)]
enum Prop {
    /// An inset on the start side (top, left) or not (bottom, right).
    Inset(bool),
    Other,
}

/// One axis of a place, worked out.
#[derive(Clone, Copy, Debug)]
struct Axis {
    /// The containing block (with `position-area`: its cell).
    cb: (f32, f32),
    /// The containing block less the insets.
    imcb: (f32, f32),
    /// The margins at the start and the end.
    margin: (f32, f32),
    size: Option<f32>,
    min: Option<f32>,
    max: Option<f32>,
    align: SelfAlign,
    /// Neither inset is set: the static place, from rf-layout.
    stays: bool,
    /// The middle of the default anchor (for `anchor-center`).
    middle: Option<f32>,
    /// Padding and border, for `box-sizing: content-box`.
    pb: f32,
}

impl Axis {
    /// The room the box has: the containing block less insets and
    /// margins; for `anchor-center` the room around the anchor's middle.
    fn room(&self) -> f32 {
        let (a, b) = self.imcb;
        let r = match (self.align, self.middle) {
            (SelfAlign::AnchorCenter, Some(m)) => 2.0 * (m - a).min(b - m),
            _ => b - a,
        };
        (r - self.margin.0 - self.margin.1).max(0.0)
    }

    fn clamp(&self, v: f32) -> f32 {
        let v = self.max.map_or(v, |m| v.min(m));
        self.min.map_or(v, |m| v.max(m)).max(self.pb)
    }

    /// The start of the box, its size given.
    fn start(&self, size: f32, static_at: f32) -> f32 {
        let (a, b) = self.imcb;
        let (m0, m1) = self.margin;
        match self.align {
            _ if self.stays => static_at,
            SelfAlign::Normal | SelfAlign::Start | SelfAlign::Stretch => a + m0,
            SelfAlign::End => b - m1 - size,
            SelfAlign::Center => a + m0 + (b - a - m0 - m1 - size) / 2.0,
            SelfAlign::AnchorCenter => match self.middle {
                Some(m) => m - size / 2.0 + (m0 - m1) / 2.0,
                None => a + m0 + (b - a - m0 - m1 - size) / 2.0,
            },
        }
    }

    /// Does the margin box at `start` fit in the space it is placed in?
    fn fits(&self, start: f32, size: f32) -> bool {
        const EPS: f32 = 0.01;
        let (a, b) = if self.stays { self.cb } else { self.imcb };
        start - self.margin.0 >= a - EPS && start + size + self.margin.1 <= b + EPS
    }
}

/// The alignment `normal` gives in a `position-area` cell: toward the
/// anchor; centered on it when the cell spans all three tracks.
fn area_align(tracks: (u8, u8)) -> SelfAlign {
    match tracks {
        (0, 2) => SelfAlign::AnchorCenter,
        (1, 1) => SelfAlign::Center,
        (0, _) => SelfAlign::End,
        _ => SelfAlign::Start,
    }
}

/// The px of a plain length (`None` for auto and the content sizes).
fn dim_px(d: L::Dimension, base: f32) -> Option<f32> {
    match d {
        L::Dimension::Px(v) => Some(v),
        L::Dimension::Percent(p) => Some(base * p / 100.0),
        L::Dimension::Calc(p, v) => Some(base * p / 100.0 + v),
        L::Dimension::Expr(id) => L::eval_expr(id, base),
        L::Dimension::Auto | L::Dimension::MinContent | L::Dimension::MaxContent | L::Dimension::FitContent => None,
    }
}

/// What one placing of a node works with.
struct Scene<'a> {
    ctx: &'a Context,
    scroll: &'a HashMap<NodeId, (f32, f32)>,
    node: NodeId,
    fixed: bool,
    /// The containing block (the parent's padding box, or the window).
    cb: Bx,
    /// The corner of the node's local coordinates in the window's layout
    /// coordinates.
    origin: (f32, f32),
    /// How far the node is drawn from its layout place without its own
    /// move (scroll offsets above it).
    base: (f32, f32),
    /// The text runs from right to left: in the containing block, in the node.
    rtl: bool,
    self_rtl: bool,
    /// Anchors found by name in this placing.
    found: RefCell<Vec<(u32, Option<NodeId>)>>,
}

impl FrameState {
    /// What the last placing of the anchored node `node` found.
    #[cfg(test)]
    pub(crate) fn anchor_state(&self, node: NodeId) -> Option<&Anchored> {
        self.anchors.get(&node)
    }

    /// The option the anchored node `node` keeps (see the top of this file).
    #[cfg(test)]
    pub(crate) fn anchor_last(&self, node: NodeId) -> Option<u32> {
        self.anchor_last.get(&node).map(|l| l.option)
    }

    /// Keep the anchor lists up to date for `id`, just styled. `anchored`:
    /// an anchor places it.
    pub(super) fn note_anchor(&mut self, id: NodeId, cs: &ComputedStyle, anchored: bool) {
        if cs.anchor.as_ref().is_some_and(|a| !a.names.is_empty()) {
            self.anchor_named.insert(id);
        } else if !self.anchor_named.is_empty() {
            self.anchor_named.remove(&id);
        }
        if anchored {
            self.anchors.entry(id).or_default();
        } else if !self.anchors.is_empty() {
            self.anchors.remove(&id);
            self.anchor_last.remove(&id);
        }
    }

    /// Where the box of `node` is drawn, less its layout place: the scroll
    /// offsets above it and the moves of sticky and anchored nodes at and
    /// above it (`own`: its own move too). A fixed node is drawn from the
    /// window's corner: nothing above it counts. Transforms do not count
    /// (as in CSS anchor positioning).
    fn paint_off(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, own: bool, depth: u8) -> (f32, f32) {
        let mut off = (0.0f32, 0.0f32);
        let mut cur = node;
        let mut first = true;
        loop {
            if (own || !first)
                && !self.sticky.is_empty()
                && self.sticky.contains(&cur)
                && let Some(l) = self.layout(cur)
            {
                off = match self.anchors.get(&cur) {
                    Some(a) => self.anchor_off_at(ctx, scroll, cur, a, off, depth + 1),
                    None => self.sticky_off(ctx, scroll, cur, l, off),
                };
            }
            if !self.fixed.is_empty() && self.fixed.contains(&cur) {
                break;
            }
            let Some(p) = ctx.node(cur).and_then(|n| n.parent) else { break };
            if self.layout(p).is_some_and(|l| l.style.paint.clip)
                && let Some(s) = scroll.get(&p)
            {
                off = (off.0 + s.0, off.1 + s.1);
            }
            cur = p;
            first = false;
        }
        off
    }

    /// How far the anchor is drawn from its layout place, less how far the
    /// node is drawn from its own (without its own move).
    fn scroll_between(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, anchor: NodeId, node: NodeId, depth: u8) -> (f32, f32) {
        let a = self.paint_off(ctx, scroll, anchor, true, depth);
        let n = self.paint_off(ctx, scroll, node, false, depth);
        (a.0 - n.0, a.1 - n.1)
    }

    /// The offset `off` of an anchored node's box (see `sticky_off`), with
    /// the move of its default anchor since it was placed.
    pub(super) fn anchor_off(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, a: &Anchored, off: (f32, f32)) -> (f32, f32) {
        self.anchor_off_at(ctx, scroll, id, a, off, 0)
    }

    fn anchor_off_at(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, a: &Anchored, off: (f32, f32), depth: u8) -> (f32, f32) {
        // (anchors placed by anchors: a chain that loops is cut)
        let Some(anchor) = a.anchor.filter(|_| depth < 16) else { return off };
        let d = self.scroll_between(ctx, scroll, anchor, id, depth);
        (off.0 + d.0 - a.snap.0, off.1 + d.1 - a.snap.1)
    }

    /// `position-visibility`: is the anchored node `id` hidden now (it does
    /// not fit, or its anchor is clipped out of view)?
    pub(super) fn anchor_hidden(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId) -> bool {
        let Some(a) = self.anchors.get(&id) else { return false };
        if a.overflows {
            return true;
        }
        let (true, Some(anchor)) = (a.watch, a.anchor) else { return false };
        let Some(al) = self.layout(anchor) else { return true };
        let off = self.paint_off(ctx, scroll, anchor, true, 0);
        let r = [al.rect.x - off.0, al.rect.y - off.1, al.rect.x + al.rect.width - off.0, al.rect.y + al.rect.height - off.1];
        let apart = |c: [f32; 4]| r[2] <= c[0] || r[0] >= c[2] || r[3] <= c[1] || r[1] >= c[3];
        let fixed = !self.fixed.is_empty() && self.fixed.contains(&id);
        let parent = ctx.node(id).and_then(|n| n.parent);
        // the nodes that clip the anchor and not the positioned node
        let mut cur = ctx.node(anchor).and_then(|n| n.parent);
        while let Some(p) = cur {
            if !fixed && parent.is_some_and(|q| q == p || is_below(ctx, q, p)) {
                return false;
            }
            if let Some(pl) = self.layout(p).filter(|l| l.style.paint.clip) {
                let o = self.paint_off(ctx, scroll, p, true, 0);
                let b = &pl.style.layout.border;
                let c = [pl.rect.x + b.left - o.0, pl.rect.y + b.top - o.1, pl.rect.x + pl.rect.width - b.right - o.0, pl.rect.y + pl.rect.height - b.bottom - o.1];
                if apart(c) {
                    return true;
                }
            }
            if !self.fixed.is_empty() && self.fixed.contains(&p) {
                break;
            }
            cur = ctx.node(p).and_then(|n| n.parent);
        }
        // a fixed node: the window clips the anchor too
        fixed && apart([0.0, 0.0, f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2)])
    }

    /// Before an update: did a scroll offset move the anchor of a node that
    /// tries other places (or hides when it does not fit)? Then the update
    /// places it again.
    pub(crate) fn anchors_scrolled(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>) {
        if self.anchors.is_empty() || self.anchor_again {
            return;
        }
        self.anchor_again = self.anchors.iter().any(|(&n, a)| a.tries && a.used.iter().any(|&(an, at)| self.scroll_between(ctx, scroll, an, n, 0) != at));
    }

    /// Is `node` inside a text node (a box in its lines)?
    fn in_text_node(&self, ctx: &Context, node: NodeId) -> bool {
        let types = TextTypes::of(ctx, self.generated);
        std::iter::successors(ctx.node(node).and_then(|n| n.parent), |&n| ctx.node(n).and_then(|n| n.parent)).any(|p| text_leaf(ctx, p, types, &self.layouts))
    }

    /// Is `c` an anchor that `node` may use (CSS: an acceptable anchor
    /// element)? `name`: the name it was found by (0: the implicit anchor).
    fn acceptable(&self, ctx: &Context, node: NodeId, fixed: bool, c: NodeId, name: u32) -> bool {
        let Some(cl) = self.layout(c) else { return false };
        if c == node || cl.is_span || cl.hidden || cl.style.layout.display == L::Display::None || is_below(ctx, c, node) || self.in_skipped(ctx, c) {
            return false;
        }
        // (a box inside a text node gets its place with the text's lines:
        // not an anchor here)
        if self.in_text_node(ctx, c) {
            return false;
        }
        let parent = ctx.node(node).and_then(|n| n.parent);
        // inside the containing block (any node for a fixed one)
        if !fixed && !parent.is_some_and(|p| is_below(ctx, c, p)) {
            return false;
        }
        // placed before this node: an anchored node, or a positioned node
        // of the same containing block, that comes earlier in tree order
        let same_block = cl.style.layout.position.out_of_flow() && (fixed && self.fixed.contains(&c) || ctx.node(c).and_then(|n| n.parent) == parent);
        let before = |a: NodeId| tree_order(ctx, [a, node].into_iter())[0] == a;
        if same_block && !before(c) {
            return false;
        }
        // (an anchored node at or above it must have its place already:
        // it comes earlier in tree order; else the place would depend on
        // the order of the updates)
        if !self.anchors.is_empty() && std::iter::successors(Some(c), |&n| ctx.node(n).and_then(|n| n.parent)).any(|a| a != node && self.anchors.contains_key(&a) && !before(a)) {
            return false;
        }
        // `anchor-scope`: the name is seen only inside the scoping node
        if name != 0 {
            for s in std::iter::successors(Some(c), |&n| ctx.node(n).and_then(|n| n.parent)) {
                if let Some(a) = self.layout(s).and_then(|l| l.style.anchor.as_deref())
                    && (a.scope.first() == Some(&0) || a.scope.contains(&name))
                    && node != s
                    && !is_below(ctx, node, s)
                {
                    return false;
                }
            }
        }
        true
    }

    /// The anchor named `name` for `node`: the last acceptable node with
    /// that name in tree order.
    fn find_anchor(&self, ctx: &Context, node: NodeId, fixed: bool, name: u32) -> Option<NodeId> {
        let named = self.anchor_named.iter().copied().filter(|&c| self.layout(c).and_then(|l| l.style.anchor.as_deref()).is_some_and(|a| a.names.contains(&name)));
        let list: Vec<NodeId> = named.filter(|&c| self.acceptable(ctx, node, fixed, c, name)).collect();
        match list.len() {
            0 | 1 => list.first().copied(),
            _ => tree_order(ctx, list.into_iter()).pop(),
        }
    }

    /// The box of `anchor` in the node's local coordinates, as drawn now.
    fn anchor_box(&self, sc: &Scene, anchor: NodeId) -> Option<Bx> {
        let al = self.layout(anchor)?;
        let o = self.paint_off(sc.ctx, sc.scroll, anchor, true, 0);
        let (x, y) = (al.rect.x - o.0 + sc.base.0 - sc.origin.0, al.rect.y - o.1 + sc.base.1 - sc.origin.1);
        Some(Bx { x0: x, y0: y, x1: x + al.rect.width, y1: y + al.rect.height })
    }

    /// The anchor called `name` (0: the default anchor `default`).
    fn named(&self, sc: &Scene, name: u32) -> Option<NodeId> {
        if let Some(&(_, n)) = sc.found.borrow().iter().find(|e| e.0 == name) {
            return n;
        }
        let n = self.find_anchor(sc.ctx, sc.node, sc.fixed, name);
        sc.found.borrow_mut().push((name, n));
        n
    }

    /// The default anchor of a place.
    fn default_anchor(&self, sc: &Scene, p: PositionAnchor) -> Option<NodeId> {
        match p {
            PositionAnchor::None => None,
            PositionAnchor::Name(n) => self.named(sc, n),
            // the implicit anchor: the node the `anchor` attribute names
            PositionAnchor::Auto => {
                let id = sc.ctx.get_set(sc.node, atoms::ANCHOR).and_then(Value::as_str).filter(|s| !s.is_empty())?;
                sc.ctx.find_by_id(id).filter(|&c| self.acceptable(sc.ctx, sc.node, sc.fixed, c, 0))
            }
        }
    }

    /// The value of an anchor function in a property of axis `y`, for a
    /// place with `flips`; `range`: the containing block on that axis.
    #[allow(clippy::too_many_arguments)]
    fn anchor_value(&self, sc: &Scene, f: &AnchorFn, default: Option<Bx>, y: bool, prop: Prop, range: (f32, f32), flips: u8) -> Option<f32> {
        let ab = if f.name == 0 { default? } else { self.anchor_box(sc, self.named(sc, f.name)?)? };
        // (the axis the value was written for, before a flip-start)
        let was_y = if flips & FLIP_START != 0 { !y } else { y };
        match f.what {
            AnchorWhat::Size(s) => {
                let mut vertical = s.vertical().unwrap_or(was_y);
                if flips & FLIP_START != 0 {
                    vertical = !vertical;
                }
                Some(if vertical { ab.y1 - ab.y0 } else { ab.x1 - ab.x0 })
            }
            AnchorWhat::Side(side) => {
                let Prop::Inset(start) = prop else { return None };
                let (a0, a1) = ab.range(y);
                let (rtl, self_rtl) = (!y && sc.rtl, !y && sc.self_rtl);
                let at = match flip_side(side, flips, was_y) {
                    AnchorSide::Top if y => a0,
                    AnchorSide::Bottom if y => a1,
                    AnchorSide::Left if !y => a0,
                    AnchorSide::Right if !y => a1,
                    AnchorSide::Top | AnchorSide::Bottom | AnchorSide::Left | AnchorSide::Right => return None,
                    AnchorSide::Center => (a0 + a1) / 2.0,
                    AnchorSide::Start => if rtl { a1 } else { a0 },
                    AnchorSide::End => if rtl { a0 } else { a1 },
                    AnchorSide::SelfStart => if self_rtl { a1 } else { a0 },
                    AnchorSide::SelfEnd => if self_rtl { a0 } else { a1 },
                    AnchorSide::Inside => if start { a0 } else { a1 },
                    AnchorSide::Outside => if start { a1 } else { a0 },
                    AnchorSide::Percent(p) if rtl => a1 - (a1 - a0) * p / 100.0,
                    AnchorSide::Percent(p) => a0 + (a1 - a0) * p / 100.0,
                };
                // an inset is the distance from the edge of its side
                Some(if start { at - range.0 } else { range.1 - at })
            }
        }
    }

    /// A value of a place in px (`None`: auto, or an anchor function that
    /// does not resolve and has no fallback).
    #[allow(clippy::too_many_arguments)]
    fn value(&self, sc: &Scene, v: Val, base: f32, default: Option<Bx>, y: bool, prop: Prop, range: (f32, f32), flips: u8) -> Option<f32> {
        match v {
            Val::Dim(d) => dim_px(d, base),
            Val::Expr(e) => e.eval(base, &mut |f| self.anchor_value(sc, f, default, y, prop, range, flips)).map(L::finish_math),
        }
    }

    /// The axes of a place: what is known without measuring the content.
    fn axes(&self, sc: &Scene, p: &Place, layout: &L::Style, default: Option<Bx>) -> [Axis; 2] {
        // (an area needs a default anchor)
        let area = p.area.zip(default);
        std::array::from_fn(|k| {
            let y = k == 1;
            let (c0, c1) = sc.cb.range(y);
            // the cell of the area: lines at the containing block and the anchor
            let (tracks, cb) = match area {
                Some((a, ab)) => {
                    let (a0, a1) = ab.range(y);
                    let lines = [c0.min(a0), a0, a1, c1.max(a1)];
                    let t = if y { a.y } else { a.x };
                    (Some(t), (lines[t.0 as usize], lines[t.1 as usize + 1]))
                }
                None => (None, (c0, c1)),
            };
            let base = (cb.1 - cb.0).max(0.0);
            let (si, ei) = if y { (0, 2) } else { (3, 1) };
            let val = |v: Val, prop: Prop| self.value(sc, v, base, default, y, prop, cb, p.flips);
            // (in an area, an auto inset is 0)
            let start = val(p.inset[si], Prop::Inset(true)).or(tracks.map(|_| 0.0));
            let end = val(p.inset[ei], Prop::Inset(false)).or(tracks.map(|_| 0.0));
            // (margins and padding are percentages of the width)
            let wbase = (sc.cb.x1 - sc.cb.x0).max(0.0);
            let margin = (self.value(sc, p.margin[si], wbase, default, y, Prop::Other, cb, p.flips).unwrap_or(0.0), self.value(sc, p.margin[ei], wbase, default, y, Prop::Other, cb, p.flips).unwrap_or(0.0));
            let pb = if layout.content_box {
                let (pad, b) = (&layout.padding, &layout.border);
                let px = |d: L::Dimension| dim_px(d, wbase).unwrap_or(0.0);
                if y { px(pad.top) + px(pad.bottom) + b.top + b.bottom } else { px(pad.left) + px(pad.right) + b.left + b.right }
            } else {
                0.0
            };
            let sized = |v: Val| val(v, Prop::Other).map(|s| s + pb);
            let (size, min, max) = (sized(p.size[k]), sized(p.size[2 + k]), sized(p.size[4 + k]));
            let own = if y { p.align } else { p.justify };
            let align = match (own, tracks) {
                (SelfAlign::Normal, Some(t)) => area_align(t),
                (SelfAlign::Normal, None) => match (start.is_some(), end.is_some()) {
                    (true, true) if size.is_none() => SelfAlign::Stretch,
                    (false, true) => SelfAlign::End,
                    _ => SelfAlign::Start,
                },
                (a, _) => a,
            };
            let imcb = (cb.0 + start.unwrap_or(0.0), cb.1 - end.unwrap_or(0.0));
            let middle = default.map(|ab| {
                let (a0, a1) = ab.range(y);
                (a0 + a1) / 2.0
            });
            let stays = start.is_none() && end.is_none() && !(align == SelfAlign::AnchorCenter && middle.is_some());
            Axis { cb, imcb, margin, size, min, max, align, stays, middle, pb }
        })
    }

    /// Lay out and place every anchored node next to its anchors (see the
    /// top of this file). Called after the layout and the places of the
    /// other nodes, in tree order.
    pub(super) fn place_anchored(&mut self, ctx: &Context, fonts: &FontCollection, font_set: Option<FontSet>, inputs: &StyleInputs, types: TextTypes, root: NodeId) {
        rf_trace::zone!("ui.anchors");
        self.anchor_again = false;
        for n in tree_order(ctx, self.anchors.keys().copied()) {
            self.place_one(ctx, fonts, font_set, inputs, types, root, n);
        }
        // (what was laid out on the side holds nothing for the kept cache)
        for n in self.local.get_mut().side.drain(..) {
            self.cache.forget(n.index().unwrap());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn place_one(&mut self, ctx: &Context, fonts: &FontCollection, font_set: Option<FontSet>, inputs: &StyleInputs, types: TextTypes, root: NodeId, node: NodeId) {
        let i = node.index().unwrap();
        let none = Anchored::default();
        let Some(nl) = self.layout(node).filter(|l| !l.hidden && !l.is_span && l.style.layout.display != L::Display::None) else {
            // (not laid out: the option it kept is forgotten)
            self.anchors.insert(node, none);
            self.anchor_last.remove(&node);
            return;
        };
        let cs = nl.style.clone();
        let Some(ast) = cs.anchor.clone() else { return };
        let fixed = !self.fixed.is_empty() && self.fixed.contains(&node);
        let parent = ctx.node(node).and_then(|n| n.parent);
        // (a widget that places its children places this one too, and a
        // text node the boxes in its lines)
        let by_widget = parent.is_some_and(|p| self.placing.contains(&p)) || self.in_text_node(ctx, node);
        let Some(pl) = parent.and_then(|p| self.layout(p)).filter(|l| !l.is_span && !by_widget) else {
            self.anchors.insert(node, none);
            self.anchor_last.remove(&node);
            return;
        };
        let Some(local) = self.local.borrow().rects.get(i).copied().flatten() else { return };
        let (w, h) = (f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2));
        let (cb, origin) = if fixed {
            (Bx { x0: 0.0, y0: 0.0, x1: w, y1: h }, (0.0, 0.0))
        } else {
            let b = &pl.style.layout.border;
            (Bx { x0: b.left, y0: b.top, x1: pl.rect.width - b.right, y1: pl.rect.height - b.bottom }, (pl.rect.x, pl.rect.y))
        };
        let rtl = if fixed { cs.layout.rtl } else { pl.style.layout.rtl };
        // (a node that tries other places looks at the scroll offsets of
        // now; the others are placed as if nothing were scrolled)
        let tries = !ast.tries.is_empty() || ast.visibility & VISIBLE_NO_OVERFLOW != 0;
        let unscrolled = HashMap::new();
        let scroll = if tries { inputs.scroll } else { &unscrolled };
        let base = self.paint_off(ctx, scroll, node, false, 0);
        let sc = Scene { ctx, scroll, node, fixed, cb, origin, base, rtl, self_rtl: cs.layout.rtl, found: RefCell::new(Vec::new()) };
        let mut was = self.anchors.get(&node).cloned().unwrap_or_default();
        // where rf-layout put the node: the static place of an axis without insets
        if was.placed != Some(local.rect) {
            was.static_at = (local.rect.x, local.rect.y);
        }
        // the places to try: the node's own values, then the fallbacks
        let lay = &cs.layout;
        let dims = [lay.inset.top, lay.inset.right, lay.inset.bottom, lay.inset.left];
        let margins = [lay.margin.top, lay.margin.right, lay.margin.bottom, lay.margin.left];
        let sizes = [lay.size.width, lay.size.height, lay.min_size.width, lay.min_size.height, lay.max_size.width, lay.max_size.height];
        fn pick(e: &Option<Arc<AnchorExpr>>, d: L::Dimension) -> Val<'_> {
            match e {
                Some(e) => Val::Expr(e),
                None => Val::Dim(d),
            }
        }
        let own = Place {
            inset: std::array::from_fn(|k| pick(&ast.inset[k], dims[k])),
            margin: std::array::from_fn(|k| pick(&ast.margin[k], margins[k])),
            size: std::array::from_fn(|k| pick(&ast.size[k], sizes[k])),
            justify: SelfAlign::of(lay.justify_self, ast.center & 1 != 0),
            align: SelfAlign::of(lay.align_self, ast.center & 2 != 0),
            area: ast.area,
            anchor: ast.default,
            flips: 0,
        };
        // the rules of the named fallbacks, read with the node's units
        let env = self.len_env(cs.text.font_size, self.root_font, (w, h));
        let rules: Vec<Option<TryPlace>> = ast
            .tries
            .iter()
            .map(|t| {
                let rule = inputs.position_tries.get(&**t.rule.as_ref()?)?;
                Some(TryPlace::read(rule.declarations.iter().map(|d| (d.name.as_str(), d.value.as_str())), &env, cs.layout.rtl))
            })
            .collect();
        let mut places: Vec<(u32, Place)> = vec![(0, own)];
        for (k, (t, rule)) in ast.tries.iter().zip(&rules).enumerate() {
            let mut p = own;
            match (&t.rule, rule) {
                (Some(_), None) => continue, // no such rule
                (_, Some(r)) => p = p.with(r),
                _ => {}
            }
            if let Some(a) = t.area {
                p.area = Some(a);
            }
            p.flip(t.flips);
            places.push((k as u32 + 1, p));
        }
        // each place with its default anchor and its axes
        let mut tried: Vec<Tried> = places
            .iter()
            .map(|(k, p)| {
                let anchor = self.default_anchor(&sc, p.anchor);
                let default = anchor.and_then(|a| self.anchor_box(&sc, a));
                (*k, anchor, default, self.axes(&sc, p, lay, default))
            })
            .collect();
        match ast.order {
            TryOrder::Normal => {}
            TryOrder::MostWidth => rf_util::sort::sort_by(&mut tried, |a, b| (b.3[0].imcb.1 - b.3[0].imcb.0).total_cmp(&(a.3[0].imcb.1 - a.3[0].imcb.0))),
            TryOrder::MostHeight => rf_util::sort::sort_by(&mut tried, |a, b| (b.3[1].imcb.1 - b.3[1].imcb.0).total_cmp(&(a.3[1].imcb.1 - a.3[1].imcb.0))),
        }
        // the option kept from before (when its values did not change)
        let last = match self.anchor_last.get(&node) {
            Some(l) if !ast.tries.is_empty() && l.holds(&ast, &rules) => Some(l.option),
            Some(_) => {
                self.anchor_last.remove(&node);
                None
            }
            None => None,
        };
        // the kept option while it fits; else the first place where the box
        // fits; else the kept option, or the first one
        let parent_size = L::Size { width: Some((cb.x1 - cb.x0).max(0.0)), height: Some((cb.y1 - cb.y0).max(0.0)) };
        let try_one = |t: &Tried| {
            let (bw, bh) = self.box_size(ctx, inputs, fonts, font_set, types, node, &t.3, parent_size);
            let (x, y) = (t.3[0].start(bw, was.static_at.0), t.3[1].start(bh, was.static_at.1));
            let fits = t.3[0].fits(x, bw) && t.3[1].fits(y, bh);
            (t.0, t.1, L::Rect { x, y, width: bw, height: bh }, fits)
        };
        let kept = last.and_then(|o| tried.iter().position(|t| t.0 == o));
        let mut chosen = kept.map(|i| try_one(&tried[i])).filter(|c| c.3);
        if chosen.is_none() {
            let mut first = None;
            for (i, t) in tried.iter().enumerate() {
                if Some(i) == kept {
                    continue;
                }
                let c = try_one(t);
                if c.3 || tried.len() == 1 {
                    chosen = Some(c);
                    break;
                }
                first.get_or_insert(c);
            }
            if chosen.is_none() {
                chosen = match kept {
                    Some(i) => Some(try_one(&tried[i])),
                    None => first,
                };
            }
        }
        let Some((option, anchor, rect, fits)) = chosen else { return };
        if fits && !ast.tries.is_empty() && last != Some(option) {
            self.anchor_last.insert(node, LastTry { option, style: ast.clone(), rules });
        }
        self.set_local_box(ctx, fonts, font_set, inputs, types, root, node, rect, parent_size);
        let placed = self.local.get_mut().rects[i].map(|l| l.rect);
        let snap = anchor.map_or((0.0, 0.0), |a| self.scroll_between(ctx, scroll, a, node, 0));
        let overflows = !fits && ast.visibility & VISIBLE_NO_OVERFLOW != 0;
        let watch = ast.visibility & VISIBLE_ANCHORS != 0;
        let used = if tries {
            let mut list: Vec<NodeId> = sc.found.borrow().iter().filter_map(|e| e.1).chain(tried.iter().filter_map(|t| t.1)).collect();
            rf_util::sort::sort(&mut list);
            list.dedup();
            list.into_iter().map(|a| (a, self.scroll_between(ctx, scroll, a, node, 0))).collect()
        } else {
            Box::default()
        };
        let now = Anchored { anchor, snap, used, overflows, watch, tries, option, placed, static_at: was.static_at };
        if was.overflows != overflows {
            // drawn or not: the picture changes
            self.kept.touch(node);
            self.touch(ctx, node, true);
        }
        self.anchors.insert(node, now);
    }

    /// Lay out `node` at the size of `rect` (`parent`: the size its
    /// percentages are of; the cache does nothing when the size and the
    /// room are the ones of before), put its local box at the place of
    /// `rect` and give what changed its place in the window.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn set_local_box(&mut self, ctx: &Context, fonts: &FontCollection, font_set: Option<FontSet>, inputs: &StyleInputs, types: TextTypes, root: NodeId, node: NodeId, rect: L::Rect, parent_size: L::Size<Option<f32>>) {
        let (w, h) = (f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2));
        // lay out what is inside at that size (the cache does nothing when
        // the size and the room are the ones of before)
        let mut redo = Vec::new();
        {
            let adapter = Adapter::new(ctx, &self.layouts, &self.vars, &self.sheets, &self.text_cache, self.pixel_scale, fonts, font_set, inputs, types, &self.local, &self.scratch, (w, h), &self.skips, &self.first);
            L::compute_layout_sized(&mut &adapter, node, L::Size { width: rect.width, height: rect.height }, parent_size, L::Size { width: w, height: h }, &mut self.cache);
            // text with boxes and widgets that place their children, inside:
            // their boxes for this size (the layout above wrote the node's
            // own content size, which a widget that places children sets)
            if !self.boxed.is_empty() {
                redo = by_depth(ctx, self.boxed.iter().copied().filter(|&t| t == node || is_below(ctx, t, node)));
                for &t in &redo {
                    adapter.final_text(t);
                }
            }
            if !self.placing.is_empty() {
                let placers = by_depth(ctx, self.placing.iter().copied().filter(|&p| p == node || is_below(ctx, p, node)));
                redo.extend(adapter.place_all(&placers, &self.boxed));
            }
            self.inline.extend(adapter.inline.into_inner());
        }
        self.local.get_mut().edit(node, |l| (l.rect.x, l.rect.y) = (rect.x, rect.y));
        // places in the window for what changed
        let changed = std::mem::take(&mut self.local.get_mut().changed);
        if !changed.is_empty() || !redo.is_empty() {
            // (text laid out again with its boxes is built again)
            let mut rebuild: FastSet<NodeId> = changed.iter().filter(|c| c.1).map(|c| c.0).chain(redo.iter().copied()).collect();
            let mut todo: Vec<NodeId> = changed.iter().map(|c| c.0).chain(redo.iter().copied()).collect();
            rf_util::sort::sort(&mut todo);
            todo.dedup();
            for k in 0..todo.len() {
                if let Some(p) = ctx.node(todo[k]).and_then(|n| n.parent).filter(|&p| text_leaf(ctx, p, types, &self.layouts))
                    && rebuild.insert(p)
                {
                    todo.push(p);
                }
            }
            if !self.skips.is_empty() {
                for &(n, _) in &changed {
                    if let Some(p) = ctx.node(n).and_then(|n| n.parent) {
                        self.skips.moved(p);
                    }
                }
            }
            if !self.chunks.is_empty() {
                for &id in &todo {
                    self.touch(ctx, id, rebuild.contains(&id));
                }
            }
            let env = PlaceEnv { ctx, fonts, font_set, inputs, types, svg_type: ctx.registry().find(atoms::SVG) };
            self.place_nodes(&env, root, &todo, &mut rebuild);
        }
    }

    /// The border-box size of `node` for the axes of a place: set sizes
    /// and stretched ones as they are, the others from the content in the
    /// room the place leaves; then the min and max sizes.
    #[allow(clippy::too_many_arguments)]
    fn box_size(&self, ctx: &Context, inputs: &StyleInputs, fonts: &FontCollection, font_set: Option<FontSet>, types: TextTypes, node: NodeId, axes: &[Axis; 2], parent: L::Size<Option<f32>>) -> (f32, f32) {
        let fixed = |a: &Axis| match (a.size, a.align) {
            (Some(s), _) => Some(a.clamp(s)),
            (None, SelfAlign::Stretch) => Some(a.clamp(a.room())),
            _ => None,
        };
        let (mut bw, mut bh) = (fixed(&axes[0]), fixed(&axes[1]));
        if bw.is_none() || bh.is_none() {
            let (w, h) = (f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2));
            let adapter = Adapter::new(ctx, &self.layouts, &self.vars, &self.sheets, &self.text_cache, self.pixel_scale, fonts, font_set, inputs, types, &self.local, &self.scratch, (w, h), &self.skips, &self.first);
            let room = L::Size { width: L::AvailableSpace::Definite(axes[0].room()), height: L::AvailableSpace::Definite(axes[1].room()) };
            // (measured on the side: the kept cache stays as the layout left it)
            if bw.is_none() {
                let m = adapter.side(|cache| L::measure_node_known(&&adapter, node, L::Size { width: None, height: bh }, parent, room, cache));
                bw = Some(axes[0].clamp(m.width));
            }
            if bh.is_none() {
                let m = adapter.side(|cache| L::measure_node_known(&&adapter, node, L::Size { width: bw, height: None }, parent, room, cache));
                bh = Some(axes[1].clamp(m.height));
            }
        }
        (bw.unwrap_or(0.0), bh.unwrap_or(0.0))
    }
}
