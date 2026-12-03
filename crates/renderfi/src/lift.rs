//! The lists of lifted nodes, kept from update to update.
//!
//! A lifted node (a `z-index`, `position: fixed` or `sticky`, an absolute
//! box that is drawn after its in-flow siblings) is drawn from its
//! stacking context: `FrameState::layers` has, per context, its lifted
//! nodes in paint order. `lift_path` has every lifted node and every node
//! above one: the display list does not cull these. A lifted node in a
//! `display: none` box is in no list.
//!
//! The lists follow the changes. An update looks only at:
//! - the nodes that came into `lifted` or left it (`lift_log`);
//! - the nodes on `lift_path` that were put under another parent (the
//!   tree marks them `SELECTORS`) or taken out;
//! - the nodes on `lift_path` that were styled again, laid out, placed
//!   or no longer placed (`lift_touch`). A node keeps what the lists read
//!   of it (`lift_key`): when that changed, the lifted nodes below it are
//!   made again;
//! - the top layer, and the nodes whose escape (gap 560) changed.
//!
//! So a row that lands in a long feed of cards with a badge each costs its
//! own badges, not every badge of the feed.
//!
//! Each list is cut into chunks of nodes that share a frame: the nearest
//! scroll container above them, or their context, with nothing between
//! them and it that moves them. The display list tests the ink of a whole
//! chunk against the clip first, and passes over a chunk that is far from
//! the view; the hit test does the same with the point. A node that the
//! boxes above it do not clip (gap 560) has a frame too: those boxes do
//! not scroll it, the frame is above them. In tests each update checks
//! that the lists are the ones made from all lifted nodes.

use super::*;
use std::cell::Cell;
use std::cmp::Ordering;

/// A node of a [`PathMap`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PathNode {
    /// The parent the node is counted in: its parent when it came on the
    /// path, or when it was found moved.
    parent: Option<NodeId>,
    /// 1 when the node is one of the set, and 1 for each of its children
    /// on the path.
    count: u32,
    /// What a walk reads of the node (`lift_key`, `abs_key`).
    key: u64,
}

/// A set of nodes and every node above them, kept as the set changes:
/// each node counts the nodes of the set and the children on the path
/// that it holds. Adding or taking out a node costs its way up to the
/// first node that stays.
#[derive(Default)]
pub(crate) struct PathMap {
    nodes: FastMap<NodeId, PathNode>,
}

impl PathMap {
    #[inline]
    pub(crate) fn contains(&self, n: &NodeId) -> bool {
        !self.nodes.is_empty() && self.nodes.contains_key(n)
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
    }

    pub(crate) fn bytes(&self) -> usize {
        self.nodes.capacity() * (std::mem::size_of::<(NodeId, PathNode)>() + 1)
    }

    /// Count `n` once more (as a node of the set). A node that comes on the
    /// path is counted in its parent. Returns the nodes that came.
    pub(crate) fn add(&mut self, ctx: &Context, n: NodeId, key: &dyn Fn(NodeId) -> u64) -> u64 {
        let (mut cur, mut came) = (n, 0);
        loop {
            if let Some(e) = self.nodes.get_mut(&cur) {
                e.count += 1;
                return came;
            }
            let parent = ctx.node(cur).and_then(|x| x.parent);
            self.nodes.insert(cur, PathNode { parent, count: 1, key: key(cur) });
            came += 1;
            match parent {
                Some(p) => cur = p,
                None => return came,
            }
        }
    }

    /// Count `n` once less. A node that holds nothing more leaves the
    /// path, and the parent it was counted in counts it no more.
    pub(crate) fn sub(&mut self, n: NodeId) {
        let mut cur = Some(n);
        while let Some(c) = cur {
            let Some(e) = self.nodes.get_mut(&c) else { return };
            e.count -= 1;
            if e.count > 0 {
                return;
            }
            cur = e.parent;
            self.nodes.remove(&c);
        }
    }

    /// `n`, on the path, is counted in the parent it has now. True when
    /// that is another one (it was moved, or taken out).
    fn reparent(&mut self, ctx: &Context, n: NodeId, key: &dyn Fn(NodeId) -> u64) -> bool {
        let now = ctx.node(n).and_then(|x| x.parent);
        let Some(e) = self.nodes.get_mut(&n) else { return false };
        if e.parent == now {
            return false;
        }
        let old = std::mem::replace(&mut e.parent, now);
        if let Some(p) = old {
            self.sub(p);
        }
        if let Some(p) = now {
            self.add(ctx, p, key);
        }
        true
    }

    /// The nodes of the path at and below `top`: `f` for each. Returns how
    /// many there were.
    pub(crate) fn below(&self, ctx: &Context, top: NodeId, mut f: impl FnMut(NodeId)) -> u64 {
        if !self.contains(&top) {
            return 0;
        }
        let (mut stack, mut seen) = (vec![top], 0);
        while let Some(n) = stack.pop() {
            seen += 1;
            f(n);
            stack.extend(ctx.node(n).map_or(&[][..], |x| &x.children).iter().filter(|c| self.nodes.contains_key(c)));
        }
        seen
    }

    /// The key kept for `n`, made new: true when it changed (`n` on the path).
    pub(crate) fn rekey(&mut self, n: NodeId, key: u64) -> bool {
        match self.nodes.get_mut(&n) {
            Some(e) if e.key != key => {
                e.key = key;
                true
            }
            _ => false,
        }
    }

    /// The path of `nodes`, made from nothing.
    pub(crate) fn of(ctx: &Context, nodes: impl Iterator<Item = NodeId>, key: &dyn Fn(NodeId) -> u64) -> PathMap {
        let mut path = PathMap::default();
        for n in nodes {
            path.add(ctx, n, key);
        }
        path
    }

    /// The moved nodes that were on the path, counted in their new parents
    /// now: the nodes of `tree.changed()` with the bit `SELECTORS` (put
    /// under a parent) and those taken out (`tree.detached()`). `f` for
    /// each that is still on the path, with true when it has another
    /// parent (else it may have another place among its siblings).
    pub(crate) fn follow_moves(&mut self, ctx: &Context, key: &dyn Fn(NodeId) -> u64, mut f: impl FnMut(&PathMap, NodeId, bool)) {
        if self.is_empty() {
            return;
        }
        let tree = ctx.tree();
        let put = tree.changed().iter().filter(|&&n| ctx.node(n).is_some_and(|x| x.dirty & rf_core::tree::dirty::SELECTORS != 0));
        for &n in put.chain(tree.detached()) {
            if self.contains(&n) && ctx.node(n).is_some() {
                let moved = self.reparent(ctx, n, key);
                // (a root that is a child now reads as another node)
                if let Some(e) = self.nodes.get_mut(&n) {
                    e.key = key(n);
                }
                f(self, n, moved);
            }
        }
    }

    /// For tests: the same nodes, counts, parents and keys as `other`.
    #[cfg(test)]
    pub(crate) fn differs(&self, other: &PathMap) -> Option<String> {
        if self.nodes.len() != other.nodes.len() {
            let more: Vec<_> = self.nodes.keys().filter(|n| !other.nodes.contains_key(n)).collect();
            let less: Vec<_> = other.nodes.keys().filter(|n| !self.nodes.contains_key(n)).collect();
            return Some(format!("{} nodes, made new {}: more {more:?}, less {less:?}", self.nodes.len(), other.nodes.len()));
        }
        self.nodes.iter().find(|(n, e)| other.nodes.get(n) != Some(e)).map(|(n, e)| format!("{n:?} is {e:?}, made new {:?}", other.nodes.get(n)))
    }
}

/// Lifted nodes in a chunk at most (few in tests, so that they split).
const CHUNK: usize = if cfg!(test) { 3 } else { 32 };

/// A run of a context's list whose nodes share a frame.
pub(crate) struct LiftChunk {
    /// A number no other chunk has (`FrameState::lift_at`).
    id: u32,
    /// The nearest scroll container above each node, or the context: none
    /// of the nodes between moves the node or fades (`lift_entry`). The
    /// display list tests the chunk as one there. `NodeId::NULL`: each
    /// node is tested on its own.
    frame: NodeId,
    pub(crate) entries: Vec<Lifted>,
    /// The ink of all nodes, in layout coordinates; `None`: to be made.
    ink: Cell<Option<Bounds>>,
}

/// The lifted nodes of one stacking context, in paint order: by top
/// layer, `z-index`, then tree order.
#[derive(Default)]
pub(crate) struct LiftList {
    pub(crate) chunks: Vec<LiftChunk>,
    /// The fixed nodes among them.
    pub(crate) fixed: u32,
}

impl LiftList {
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &Lifted> {
        self.chunks.iter().flat_map(|c| c.entries.iter())
    }
}

/// Where a lifted node is kept: its context and chunk (`NodeId::NULL`: in
/// no list, it is not drawn).
#[derive(Clone, Copy)]
pub(crate) struct LiftAt {
    context: NodeId,
    chunk: u32,
}

const NOWHERE: LiftAt = LiftAt { context: NodeId::NULL, chunk: 0 };

/// Paint order in a list: top layer, `z-index`, then tree order.
fn lift_cmp(ctx: &Context, a: &Lifted, b: &Lifted) -> Ordering {
    (a.top, a.z).cmp(&(b.top, b.z)).then_with(|| tree_cmp(ctx, a.node, b.node))
}

/// The order of two nodes in the tree (a parent before what is under it).
/// Costs their ways up to the node where they meet, and the children of
/// that node up to the first of the two.
fn tree_cmp(ctx: &Context, a: NodeId, b: NodeId) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let parent = |n: NodeId| ctx.node(n).and_then(|x| x.parent);
    let depth = |n: NodeId| std::iter::successors(parent(n), |&p| parent(p)).count();
    let (da, db) = (depth(a), depth(b));
    let (mut x, mut y) = (a, b);
    for _ in db..da {
        x = parent(x).unwrap_or(x);
    }
    for _ in da..db {
        y = parent(y).unwrap_or(y);
    }
    // (one is above the other)
    if x == y {
        return da.cmp(&db);
    }
    loop {
        match (parent(x), parent(y)) {
            (Some(p), Some(q)) if p == q => {
                let first = ctx.node(p).and_then(|p| p.children.iter().find(|&&c| c == x || c == y).copied());
                return if first == Some(x) { Ordering::Less } else { Ordering::Greater };
            }
            (Some(p), Some(q)) => (x, y) = (p, q),
            _ => {
                // (two trees: as `tree_order_by_paths`)
                let order = tree_order_by_paths(ctx, vec![a, b]);
                return if order[0] == a { Ordering::Less } else { Ordering::Greater };
            }
        }
    }
}

impl FrameState {
    /// Lifted nodes in a chunk at most (`CHUNK`; a test may ask for another number).
    fn chunk_cap(&self) -> usize {
        #[cfg(test)]
        if self.chunk_size > 0 {
            return self.chunk_size;
        }
        CHUNK
    }

    /// What the lists of lifted nodes read of a node above a lifted node
    /// (and of a lifted node itself) that the style pass and the layout
    /// change: it has a style and a place, is a span, makes a stacking
    /// context or a frame, fades, moves. Each bit is one of these, the
    /// opacity is the high half.
    pub(super) fn lift_key(&self, p: NodeId) -> u64 {
        let Some(s) = self.layout_style(p) else { return 0 };
        let l = self.layout(p);
        let ps = &s.paint;
        let bits = [
            true,
            l.is_some(),
            l.is_some_and(|l| l.is_span),
            self.lifted.contains(&p) && (self.auto_lifted.is_empty() || !self.auto_lifted.contains(&p)),
            ps.transform.is_some(),
            ps.effects.is_some(),
            ps.clip,
            s.layout.contain & CONTAINS_ORDER != 0,
            s.layout.display == L::Display::None,
            !self.fixed.is_empty() && self.fixed.contains(&p),
            !self.sticky.is_empty() && self.sticky.contains(&p),
            l.is_some_and(|l| l.placing().is_some()),
            l.is_some_and(|l| l.child_space().is_some()),
            s.layout.overflow == L::Overflow::Scroll,
            l.is_some_and(|l| l.transform_animating),
            l.is_some_and(|l| l.layout_animating),
        ];
        let bits = bits.iter().enumerate().fold(0u64, |k, (i, &b)| k | (b as u64) << i);
        bits | (ps.opacity.to_bits() as u64) << 32
    }

    /// Is `p` the frame of the lifted nodes below it: a scroll container
    /// (`overflow: scroll` or `auto`)? Its scroll offset moves them.
    fn is_frame(&self, l: &NodeLayout) -> bool {
        l.style.paint.clip && l.style.layout.overflow == L::Overflow::Scroll
    }

    /// The list entry of the lifted node `n`: its stacking context and its
    /// place there (None: it is not drawn), with its frame (see
    /// `LiftChunk::frame`). Reads `lift_skips` of `n`.
    fn lift_entry(&self, ctx: &Context, root: NodeId, n: NodeId) -> Option<(NodeId, Lifted, NodeId)> {
        let l = self.layout(n).filter(|l| l.style.layout.display != L::Display::None)?;
        let fixed = l.style.layout.position == L::Position::Fixed;
        // (a node that a box above it does not clip is drawn from a
        // stacking context above that box: one between would draw it
        // inside that box's clip)
        let skips = self.lift_skips.get(&n);
        let mut past_skips = skips.and_then(|s| s.last().copied());
        let top = if self.top.is_empty() { 0 } else { self.top.get(&n).copied().unwrap_or(0) };
        // (the top layer is above every z-index)
        let z = if top > 0 { i32::MAX } else { l.style.z_index.unwrap_or(0) };
        // A sticky node without a z-index stays in its scroll container
        // (the nearest clipping node above it): drawn above the rest of
        // the container's content, but below the container's scroll
        // bar, which is drawn when the container is left.
        let in_scroller = l.style.z_index.is_none() && self.sticky.contains(&n);
        let (mut context, mut opacity, mut shown) = (root, 1.0, n != root);
        // the frame: found on the way up (NULL: tested on its own). The
        // boxes that do not clip the node (gap 560) do not scroll it
        // either: they are no frame of it, the walk goes past them.
        let (mut frame, mut framing) = (NodeId::NULL, !fixed);
        let skipped = |p: NodeId| skips.is_some_and(|s| s.contains(&p));
        let mut cur = ctx.node(n).and_then(|x| x.parent);
        while let Some(p) = cur {
            let Some(pl) = self.layout_style(p) else {
                shown = false;
                break;
            };
            // (a node in a `display: none` box is in no list: no repaint
            // walks toward it. The key of each node on the path has its
            // display, so the lists follow when it changes.)
            if pl.layout.display == L::Display::None {
                shown = false;
                break;
            }
            if fixed {
                // nothing above a fixed node holds it, but it fades and
                // hides with them (a node in the top layer only hides)
                // (the root's opacity is applied where the node is drawn:
                // by the root's layer when it has one, else there)
                if top == 0 && p != root {
                    opacity *= pl.paint.opacity;
                }
            } else if past_skips.is_some() && p != root {
                if past_skips == Some(p) {
                    past_skips = None;
                }
            } else if p == root
                // (a span, or a node with no box in a text, is drawn by
                // its text: it holds no layer, the walk goes past it)
                || (!self.layout(p).is_some_and(|l| l.is_span)
                    && ((self.lifted.contains(&p) && !self.auto_lifted.contains(&p)) || pl.paint.opacity < 1.0 || pl.paint.transform.is_some() || pl.paint.effects.is_some() || (in_scroller && pl.paint.clip) || pl.layout.contain & CONTAINS_ORDER != 0))
            {
                context = p;
                break;
            }
            if framing {
                // (what `lifted_far` steps over: a node that moves what is
                // in it, or fades, makes the node one to test on its own)
                match self.layout(p) {
                    Some(pl) if self.is_frame(pl) && !skipped(p) => {
                        frame = p;
                        framing = false;
                    }
                    Some(pl) if !(pl.transform_animating || pl.layout_animating || pl.style.paint.opacity < 1.0 || pl.style.paint.effects.is_some() || pl.style.paint.transform.is_some() || pl.placing().is_some() || pl.child_space().is_some() || self.fixed.contains(&p) || self.sticky.contains(&p)) => {}
                    _ => framing = false,
                }
            }
            cur = ctx.node(p).and_then(|x| x.parent);
        }
        if framing && cur.is_some() {
            frame = context;
        }
        shown.then_some((context, Lifted { node: n, z, fixed, opacity, top }, frame))
    }

    /// Put the entry of `n` into the list of `context`, at its place in
    /// paint order, in a chunk of its frame. `hint`: where the entry
    /// before it in paint order went (`layers_follow` puts the entries of a
    /// list in in that order). Gives back where the entry went: the next
    /// new row of a landing comes after it, one test of the place.
    fn lift_insert(&mut self, ctx: &Context, context: NodeId, e: Lifted, frame: NodeId, hint: Option<(usize, usize)>) -> (usize, usize) {
        let cap = self.chunk_cap();
        let list = self.layers.entry(context).or_default();
        list.fixed += e.fixed as u32;
        let next = &mut self.lift_next;
        let mut new_chunk = |frame: NodeId, entries: Vec<Lifted>| {
            *next += 1;
            LiftChunk { id: *next, frame, entries, ink: Cell::new(None) }
        };
        let chunks = &mut list.chunks;
        if chunks.is_empty() {
            chunks.push(new_chunk(frame, vec![e]));
            self.lift_at.insert(e.node, LiftAt { context, chunk: chunks[0].id });
            return (0, 0);
        }
        // the place: in chunk `ci`, before entry `k`. Right after the hint
        // when the entries around it say so, else found by halves.
        let less = |a: &Lifted, b: &Lifted| lift_cmp(ctx, a, b) == Ordering::Less;
        // (the entry at the hint comes before: the entries come in paint order)
        let at_hint = hint.map(|(ci, k)| (ci, k + 1)).filter(|&(ci, k)| {
            let Some(c) = chunks.get(ci).filter(|c| k > 0 && k <= c.entries.len()) else { return false };
            let after = c.entries.get(k).or_else(|| chunks.get(ci + 1).and_then(|n| n.entries.first()));
            after.is_none_or(|a| less(&e, a))
        });
        let (mut ci, mut k) = match at_hint {
            Some(at) => at,
            None => {
                let last = chunks.len() - 1;
                if chunks[last].entries.last().is_some_and(|l| less(l, &e)) {
                    (last, chunks[last].entries.len())
                } else {
                    let ci = chunks.partition_point(|c| c.entries.last().is_some_and(|l| less(l, &e)));
                    (ci, chunks[ci].entries.partition_point(|x| less(x, &e)))
                }
            }
        };
        // (at the start of a chunk: the end of the one before, when that
        // has the frame)
        if k == 0 && ci > 0 && chunks[ci].frame != frame && chunks[ci - 1].frame == frame {
            ci -= 1;
            k = chunks[ci].entries.len();
        }
        // (at the end of a chunk: the start of the next, when that has it)
        if k == chunks[ci].entries.len() && chunks[ci].frame != frame && chunks.get(ci + 1).is_some_and(|c| c.frame == frame) {
            ci += 1;
            k = 0;
        }
        let mut moved: Vec<(NodeId, u32)> = Vec::new();
        let went = if chunks[ci].frame == frame {
            let c = &mut chunks[ci];
            c.entries.insert(k, e);
            c.ink.set(None);
            moved.push((e.node, c.id));
            if c.entries.len() > cap {
                let h = c.entries.len() / 2;
                let half = c.entries.split_off(h);
                let fresh = new_chunk(frame, half);
                moved.extend(fresh.entries.iter().map(|x| (x.node, fresh.id)));
                chunks.insert(ci + 1, fresh);
                if k < h { (ci, k) } else { (ci + 1, k - h) }
            } else {
                (ci, k)
            }
        } else {
            let at = if k == 0 {
                ci
            } else if k == chunks[ci].entries.len() {
                ci + 1
            } else {
                // (in the middle of a chunk of another frame: it is cut there)
                let c = &mut chunks[ci];
                c.ink.set(None);
                let rest = c.entries.split_off(k);
                let f = c.frame;
                let fresh = new_chunk(f, rest);
                moved.extend(fresh.entries.iter().map(|x| (x.node, fresh.id)));
                chunks.insert(ci + 1, fresh);
                ci + 1
            };
            let one = new_chunk(frame, vec![e]);
            moved.push((e.node, one.id));
            chunks.insert(at, one);
            (at, 0)
        };
        for (n, chunk) in moved {
            self.lift_at.insert(n, LiftAt { context, chunk });
        }
        went
    }

    /// Take the entries of `nodes` out of their lists.
    fn lift_remove(&mut self, nodes: &[NodeId]) {
        let cap = self.chunk_cap();
        // (by chunk: each chunk is looked through once)
        let mut by_chunk: Vec<(NodeId, u32, NodeId)> = nodes.iter().filter_map(|n| self.lift_at.get(n).filter(|a| !a.context.is_null()).map(|a| (a.context, a.chunk, *n))).collect();
        by_chunk.sort_unstable_by_key(|e| (e.0, e.1));
        let mut emptied: Vec<NodeId> = Vec::new();
        let mut i = 0;
        while i < by_chunk.len() {
            let (context, chunk) = (by_chunk[i].0, by_chunk[i].1);
            let mut j = i;
            while j < by_chunk.len() && (by_chunk[j].0, by_chunk[j].1) == (context, chunk) {
                j += 1;
            }
            let gone = &by_chunk[i..j];
            if let Some(list) = self.layers.get_mut(&context)
                && let Some(c) = list.chunks.iter_mut().find(|c| c.id == chunk)
            {
                let before = c.entries.len();
                let fixed = c.entries.iter().filter(|e| e.fixed && gone.iter().any(|g| g.2 == e.node)).count() as u32;
                c.entries.retain(|e| !gone.iter().any(|g| g.2 == e.node));
                #[cfg(test)]
                assert!(before - c.entries.len() == gone.len(), "lift_remove: a node was not in its chunk");
                let _ = before;
                c.ink.set(None);
                list.fixed -= fixed;
                if c.entries.is_empty() && emptied.last() != Some(&context) {
                    emptied.push(context);
                }
            }
            for g in gone {
                if let Some(a) = self.lift_at.get_mut(&g.2) {
                    *a = NOWHERE;
                }
            }
            i = j;
        }
        // the lists with a chunk that is empty now: it goes, and two chunks
        // of one frame that meet are one, when they are small
        for context in emptied {
            let Some(list) = self.layers.get_mut(&context) else { continue };
            let mut kept: Vec<LiftChunk> = Vec::with_capacity(list.chunks.len());
            let mut gap = false;
            for c in std::mem::take(&mut list.chunks) {
                if c.entries.is_empty() {
                    gap = true;
                    continue;
                }
                match kept.last_mut() {
                    Some(last) if gap && last.frame == c.frame && last.entries.len() + c.entries.len() <= cap => {
                        for e in &c.entries {
                            self.lift_at.insert(e.node, LiftAt { context, chunk: last.id });
                        }
                        last.entries.extend(c.entries);
                        last.ink.set(None);
                    }
                    _ => kept.push(c),
                }
                gap = false;
            }
            if kept.is_empty() {
                self.layers.remove(&context);
            } else {
                list.chunks = kept;
            }
        }
    }

    /// Make or follow the lists of lifted nodes (see the module docs).
    pub(super) fn build_layers(&mut self, ctx: &Context, root: NodeId) {
        let full = self.lift_full || self.lift_root != Some(root);
        if full {
            self.layers_from_all(ctx, root, false);
        } else {
            self.layers_follow(ctx, root);
        }
        // (the chunks whose ink is to be made again: the numbers of chunks
        // that went stay there; a long list of them goes, with every ink)
        if self.ink.get_mut().stale.len() > 4096 {
            Self::lift_ink_all(&self.layers);
            self.ink.get_mut().stale.clear();
        }
        self.lift_full = false;
        self.lift_root = Some(root);
        self.lift_tree = ctx.structure_version();
        self.lift_log.clear();
        self.lift_touch.clear();
        self.escapes_changed.clear();
        if self.layers_top != self.top {
            self.layers_top = self.top.clone();
        }
        #[cfg(test)]
        self.layers_check(ctx, root);
    }

    /// The lists, the path and the skips of gap 560, made from all lifted
    /// nodes.
    /// `check`: for `layers_check`, which compares and puts back what was
    /// there (nothing kept is dropped).
    fn layers_from_all(&mut self, ctx: &Context, root: NodeId, check: bool) {
        let cap = self.chunk_cap();
        self.layers.clear();
        self.lift_at.clear();
        self.lift_path = PathMap::of(ctx, self.lifted.iter().copied(), &|p| self.lift_key(p));
        self.totals.lifted += self.lifted.len() as u64;
        // the boxes above each lifted node that do not clip it (gap 560)
        let mut skips = std::mem::take(&mut self.lift_skips);
        skips.clear();
        if !self.escapes.is_empty() {
            for &n in &self.lifted {
                let found = self.skips_above(ctx, n);
                if !found.is_empty() {
                    skips.insert(n, found);
                }
            }
        }
        self.lift_skips = skips;
        self.skips_made(ctx, check);
        // (tree order, so that equal z-indexes keep it)
        let mut lists: FastMap<NodeId, Vec<(Lifted, NodeId)>> = FastMap::default();
        for n in tree_order(ctx, self.lifted.iter().copied()) {
            self.lift_at.insert(n, NOWHERE);
            if let Some((context, e, frame)) = self.lift_entry(ctx, root, n) {
                lists.entry(context).or_default().push((e, frame));
            }
        }
        for (context, mut list) in lists {
            // (stable; the top layer last, the newest on top)
            list.sort_by_key(|(e, _)| (e.top, e.z));
            let mut out = LiftList::default();
            for (e, frame) in list {
                out.fixed += e.fixed as u32;
                let fits = out.chunks.last().is_some_and(|c| c.frame == frame && c.entries.len() < cap);
                if !fits {
                    self.lift_next += 1;
                    out.chunks.push(LiftChunk { id: self.lift_next, frame, entries: Vec::new(), ink: Cell::new(None) });
                }
                let c = out.chunks.last_mut().unwrap();
                c.entries.push(e);
                self.lift_at.insert(e.node, LiftAt { context, chunk: c.id });
            }
            self.layers.insert(context, out);
        }
    }

    /// `skip_path` and `skip_clippers` from `lift_skips`.
    fn skips_made(&mut self, ctx: &Context, check: bool) {
        let clippers: FastSet<NodeId> = self.lift_skips.values().flatten().copied().collect();
        if clippers != self.skip_clippers && !check {
            // (their ink is another now; what is drawn in another order)
            self.kept.drop_all();
            self.skip_clippers = clippers;
        }
        self.skip_path.clear();
        for &n in self.lift_skips.keys() {
            let mut cur = Some(n);
            while let Some(p) = cur {
                if !self.skip_path.insert(p) {
                    break;
                }
                cur = ctx.node(p).and_then(|x| x.parent);
            }
        }
    }

    /// The lists follow the changes since the last update (see the module docs).
    fn layers_follow(&mut self, ctx: &Context, root: NodeId) {
        let mut path = std::mem::take(&mut self.lift_path);
        let log = std::mem::take(&mut self.lift_log);
        let mut touch = std::mem::take(&mut self.lift_touch);
        touch.sort_unstable();
        touch.dedup();
        let mut marked: Vec<NodeId> = Vec::new();
        let mut work = 0u64;
        // 1. nodes that left `lifted`
        let mut gone: Vec<NodeId> = log.iter().copied().filter(|n| !self.lifted.contains(n) && self.lift_at.contains_key(n)).collect();
        gone.sort_unstable();
        gone.dedup();
        self.lift_remove(&gone);
        let mut skips_gone = false;
        for &n in &gone {
            self.lift_at.remove(&n);
            skips_gone |= self.lift_skips.remove(&n).is_some();
            path.sub(n);
        }
        work += gone.len() as u64;
        let mut came: Vec<NodeId> = log.iter().copied().filter(|n| self.lifted.contains(n) && !self.lift_at.contains_key(n)).collect();
        came.sort_unstable();
        came.dedup();
        // (a large part of the lifted nodes is new: made from all, in one walk)
        if came.len() > 64 && came.len() * 2 > self.lifted.len() {
            self.lift_path = path;
            self.layers_from_all(ctx, root, false);
            return;
        }
        for &n in &came {
            self.lift_at.insert(n, NOWHERE);
        }
        let key = |p: NodeId| self.lift_key(p);
        // 2. nodes on the path put under another parent, or taken out
        let lifted = &self.lifted;
        path.follow_moves(ctx, &key, |path, n, _| work += path.below(ctx, n, |c| if lifted.contains(&c) { marked.push(c) }));
        // 3. nodes styled or laid out: a key that changed makes the lifted
        // nodes below again (before the nodes that came: their new nodes on
        // the path have their keys made new)
        for &n in touch.iter().chain(&log).chain(&self.escapes_changed) {
            if !path.contains(&n) {
                continue;
            }
            work += 1;
            if path.rekey(n, key(n)) || self.escapes_changed.contains(&n) {
                work += path.below(ctx, n, |c| if lifted.contains(&c) { marked.push(c) });
            } else if lifted.contains(&n) {
                marked.push(n);
            }
        }
        // 4. nodes that came into `lifted`
        for &n in &came {
            work += path.add(ctx, n, &key);
            marked.push(n);
        }
        // 5. the top layer
        if self.top != self.layers_top {
            let (now, was) = (&self.top, &self.layers_top);
            marked.extend(now.iter().filter(|(n, t)| was.get(n) != Some(t)).map(|(n, _)| *n).chain(was.keys().filter(|n| !now.contains_key(n)).copied()).filter(|n| lifted.contains(n)));
        }
        self.lift_path = path;
        marked.sort_unstable();
        marked.dedup();
        work += marked.len() as u64;
        self.totals.lifted += work;
        if marked.is_empty() && gone.is_empty() {
            return;
        }
        // (most of the lists to make again: made from all lifted nodes, in one walk)
        if marked.len() > 64 && marked.len() * 2 > self.lift_at.len() {
            self.layers_from_all(ctx, root, false);
            return;
        }
        // 6. the marked nodes: out of their lists, their skips, back in
        self.lift_remove(&marked);
        let mut changed = skips_gone;
        if !self.escapes.is_empty() || !self.lift_skips.is_empty() {
            for &n in &marked {
                let found = if self.escapes.is_empty() { Vec::new() } else { self.skips_above(ctx, n) };
                let was = match found.is_empty() {
                    true => self.lift_skips.remove(&n),
                    false => self.lift_skips.insert(n, found.clone()),
                };
                changed |= was.unwrap_or_default() != found;
            }
        }
        if changed {
            self.skips_made(ctx, false);
        }
        // (in paint order, list by list: each entry is put in after the
        // one before it, so that the rows of a landing cost a test each)
        let mut entries: Vec<(NodeId, Lifted, NodeId, usize)> = Vec::with_capacity(marked.len());
        let order = if marked.len() > 1 { tree_order(ctx, marked.iter().copied()) } else { marked.clone() };
        for (rank, n) in order.into_iter().enumerate() {
            if let Some((context, e, frame)) = self.lift_entry(ctx, root, n) {
                entries.push((context, e, frame, rank));
            }
        }
        entries.sort_unstable_by_key(|x| (x.0, x.1.top, x.1.z, x.3));
        let mut hint: Option<(NodeId, (usize, usize))> = None;
        for (context, e, frame, _) in entries {
            let at = hint.filter(|h| h.0 == context).map(|h| h.1);
            hint = Some((context, self.lift_insert(ctx, context, e, frame, at)));
        }
    }

    /// For tests: the lists, the path and the skips are those made from
    /// all lifted nodes.
    #[cfg(test)]
    fn layers_check(&mut self, ctx: &Context, root: NodeId) {
        let path = std::mem::take(&mut self.lift_path);
        let layers = std::mem::take(&mut self.layers);
        let skips = self.lift_skips.clone();
        let at = std::mem::take(&mut self.lift_at);
        let (skip_path, clippers) = (self.skip_path.clone(), self.skip_clippers.clone());
        let lifted = self.totals.lifted;
        self.layers_from_all(ctx, root, true);
        self.totals.lifted = lifted;
        assert!(skip_path == self.skip_path, "build_layers: the skip path that followed the changes differs");
        let made: FastSet<NodeId> = self.lift_skips.values().flatten().copied().collect();
        assert!(clippers == made, "build_layers: the clippers that followed the changes differ");
        if let Some(d) = path.differs(&self.lift_path) {
            panic!("build_layers: the path that followed the changes differs: {d}");
        }
        assert!(skips == self.lift_skips, "build_layers: the skips that followed the changes are {skips:?}, made new {:?}", self.lift_skips);
        let flat = |l: &FastMap<NodeId, LiftList>| -> Vec<(NodeId, Vec<(Lifted, NodeId)>)> {
            let mut v: Vec<_> = l.iter().map(|(c, list)| (*c, list.chunks.iter().flat_map(|ch| ch.entries.iter().map(|e| (*e, ch.frame))).collect::<Vec<_>>())).collect();
            v.sort_by_key(|e| e.0);
            v
        };
        let (kept_lists, made) = (flat(&layers), flat(&self.layers));
        if kept_lists != made {
            let ctxs = |l: &Vec<(NodeId, Vec<(Lifted, NodeId)>)>| l.iter().map(|e| (e.0, e.1.len())).collect::<Vec<_>>();
            let first = kept_lists.iter().zip(&made).find(|(a, b)| a != b).map(|(a, b)| {
                let k = a.1.iter().zip(&b.1).position(|(x, y)| x != y).unwrap_or(a.1.len().min(b.1.len()));
                format!("context {:?}/{:?}, at {k}: {:?} made new {:?}", a.0, b.0, a.1.get(k), b.1.get(k))
            });
            let all = |l: &Vec<(NodeId, Vec<(Lifted, NodeId)>)>| l.iter().flat_map(|e| e.1.iter().map(|x| x.0.node)).collect::<FastSet<NodeId>>();
            let (a, b) = (all(&kept_lists), all(&made));
            let state = |n: &NodeId| (*n, self.lifted.contains(n), self.layout(*n).is_some(), ctx.node(*n).is_some(), ctx.node(*n).and_then(|x| x.parent));
            let more: Vec<_> = a.difference(&b).map(state).collect();
            let less: Vec<_> = b.difference(&a).map(state).collect();
            panic!("build_layers: the lists that followed the changes differ: contexts {:?}, made new {:?}; first {first:?}; more {more:?} less {less:?}", ctxs(&kept_lists), ctxs(&made));
        }
        // (the chunks: within their size, each node where `lift_at` says)
        for (context, list) in &layers {
            assert!(list.fixed as usize == list.iter().filter(|e| e.fixed).count(), "build_layers: the count of fixed nodes of {context:?}");
            for c in &list.chunks {
                assert!(!c.entries.is_empty() && c.entries.len() <= self.chunk_cap(), "build_layers: a chunk of {} nodes", c.entries.len());
                for e in &c.entries {
                    assert!(at.get(&e.node).is_some_and(|a| a.context == *context && a.chunk == c.id), "build_layers: {:?} is not where lift_at says", e.node);
                }
            }
        }
        assert!(at.len() == self.lift_at.len(), "build_layers: lift_at has {} nodes, made new {}", at.len(), self.lift_at.len());
        (self.lift_path, self.layers, self.lift_at) = (path, layers, at);
    }

    /// The nodes above which no chunk of a list is tested as a whole in
    /// this display list: what moves a node between a chunk's nodes and
    /// their frame now. A glide, a motion pose, and a box that clips and
    /// was scrolled (by a script: it is no frame) on the path.
    pub(super) fn lift_unsettled(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>) -> FastSet<NodeId> {
        let mut out = FastSet::default();
        let mut above = |n: NodeId| {
            if !self.lift_path.contains(&n) {
                return;
            }
            let mut cur = ctx.node(n).and_then(|x| x.parent);
            while let Some(p) = cur {
                if !out.insert(p) {
                    break;
                }
                cur = ctx.node(p).and_then(|x| x.parent);
            }
        };
        self.glides.away().for_each(&mut above);
        self.poses.keys().copied().for_each(&mut above);
        for (&n, &s) in scroll {
            if s != (0.0, 0.0) && self.layout(n).is_some_and(|l| l.style.paint.clip && !self.is_frame(l)) {
                above(n);
            }
        }
        out
    }

    /// For the display list: is all that the lifted nodes of `chunk` draw
    /// outside the clip, when they are drawn from the layer of `from`?
    /// `off` and `clip` are those of the children of `from`. Tested at the
    /// chunk's frame: the nodes between a node and its frame neither move
    /// it nor fade it (`lift_entry`; `unsettled` has the frames above what
    /// moves now), and a clip between only makes the node's clip smaller.
    /// False when that is not known.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chunk_far(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, from: NodeId, off: (f32, f32), clip: Bounds, chunk: &LiftChunk, between: &mut Between, ink: &mut Vec<(u32, Bounds)>, unsettled: &FastSet<NodeId>) -> bool {
        if chunk.frame.is_null() || (!unsettled.is_empty() && unsettled.contains(&chunk.frame)) {
            return false;
        }
        self.far_tests.set(self.far_tests.get() + 1);
        let Some((off, clip)) = self.between_at(ctx, scroll, from, off, clip, chunk.frame, between) else { return false };
        let stale = !self.ink.borrow().stale.is_empty() && self.ink.borrow_mut().stale.remove(&chunk.id);
        let b = match chunk.ink.get().filter(|_| !stale) {
            Some(b) => b,
            None => {
                let b = chunk.entries.iter().fold(NO_INK, |b, e| union(b, self.ink_of(ctx, ink, e.node)));
                chunk.ink.set(Some(b));
                b
            }
        };
        // (tests: the kept ink is the ink made new)
        #[cfg(test)]
        {
            let made = chunk.entries.iter().fold(NO_INK, |b, e| union(b, self.ink_of(ctx, ink, e.node)));
            assert!(made == b, "chunk_far: the kept ink of a chunk is {b:?}, made new {made:?}");
        }
        outside(b, off, clip)
    }

    /// For tests: the entries in all lists.
    #[cfg(test)]
    pub(crate) fn lifted_listed(&self) -> usize {
        self.layers.values().map(|l| l.iter().count()).sum()
    }

    /// A widget places `n` now, or gives its children a space, without an
    /// update (`WidgetCx::move_child`): when `n` is on the path, the lists
    /// are made from all lifted nodes in the next update, and their chunks
    /// are not tested as one before that.
    pub(crate) fn lift_moved_by_widget(&mut self, n: NodeId) {
        if self.lift_path.contains(&n) {
            self.lift_touch.push(n);
            self.lift_full = true;
        }
    }

    /// For `ink_sync`: the bounds of the lifted node `n` are dropped, so
    /// is the ink of its chunk (`stale`: the chunks whose ink is to be made
    /// again). (`lift_at`: the field, so that `ink_sync` can call it while
    /// it holds the ink.)
    pub(super) fn lift_ink_dropped(lift_at: &FastMap<NodeId, LiftAt>, stale: &mut FastSet<u32>, n: NodeId) {
        if let Some(a) = lift_at.get(&n).filter(|a| !a.context.is_null()) {
            stale.insert(a.chunk);
        }
    }

    /// For `ink_sync`: no kept ink bounds hold, nor the ink of a chunk.
    pub(super) fn lift_ink_all(layers: &FastMap<NodeId, LiftList>) {
        layers.values().flat_map(|l| &l.chunks).for_each(|c| c.ink.set(None));
    }
}
