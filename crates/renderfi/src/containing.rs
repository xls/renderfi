//! The containing block of an absolute box on a web page (the HTML preset).
//!
//! rf-layout places every absolute box against its parent's padding box:
//! in renderfi markup any parent is the containing block. On the web it is
//! the nearest positioned ancestor (`position` other than `static`, a
//! transform), else the root. An HTML element without a `position` (a
//! `div`, a `span` that is a flex row) is not one.
//!
//! How it works:
//!
//! - The style pass keeps the absolute nodes of a web page that have an
//!   inset (`top`, `left`, ...): `FrameState::cb_nodes`.
//! - After the places of all boxes are known, `place_in_containing_blocks`
//!   looks at each, in tree order: after a change of the window all of
//!   them, else those with a box laid out or moved in this update (a new
//!   node, the children of a parent whose list changed) on their way up to
//!   their containing block (the node, its
//!   parent, the nodes between, the block). A node that starts or stops
//!   being a containing block (`position`, a transform, a `filter` ...)
//!   counts as moved: the style pass notes it (`FrameState::cb_moved`)
//!   whatever changed its style, a class or a `:has()` rule (gap 590). A feed of cards with a
//!   picture placed in each pays for the cards that changed. When its parent is an HTML element that
//!   is not positioned, it finds the containing block above and places the
//!   node again: on each axis with an inset against that block's padding
//!   box (a box with both insets and an `auto` size is as large as the room
//!   between them); an axis without insets keeps its static position (where
//!   its parent's flow puts it). The node's local box is changed, so its
//!   place holds until the next layout of its parent.
//!
//! A page without such nodes pays a test of an empty set per update.

use super::*;

impl FrameState {
    /// Place the absolute nodes of a web page whose containing block is not
    /// their parent (see the module docs).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_in_containing_blocks(&mut self, ctx: &Context, fonts: &FontCollection, font_set: Option<FontSet>, inputs: &StyleInputs, types: TextTypes, root: NodeId, moved: &FastSet<NodeId>) {
        rf_trace::zone!("ui.containing");
        // (a new node, one taken out or moved changes the boxes of its
        // parent's children: those boxes are in `moved`)
        let key = Some((self.layout_key.1, self.layout_key.2));
        let all = key != self.cb_key;
        if ctx.structure_version() != self.cb_tree {
            self.cb_nodes.retain(|&n| ctx.node(n).is_some());
            self.cb_tree = ctx.structure_version();
        }
        self.cb_key = key;
        let todo: Vec<NodeId> = match all {
            true => self.cb_nodes.iter().copied().collect(),
            false => self.cb_nodes.iter().copied().filter(|&n| self.block_moved(ctx, n, moved)).collect(),
        };
        for n in tree_order(ctx, todo.into_iter()) {
            self.place_in_block(ctx, fonts, font_set, inputs, types, root, n);
        }
        // an absolute node in a text: the text places it when it is built;
        // when its containing block changed (another node, another box),
        // the text is built again
        if !self.cb_text.is_empty() {
            self.cb_text.retain(|&n, _| ctx.node(n).is_some());
            let mut texts: Vec<NodeId> = Vec::new();
            for (&n, &(text, block, at)) in &self.cb_text {
                let Some(tl) = self.layout(text).filter(|l| l.placed && !l.is_span) else { continue };
                // (in the flow now, or in another text: nothing to do)
                if !self.out_of_line.contains(&n) || !is_below(ctx, n, text) {
                    continue;
                }
                let now = self.text_block(ctx, text, &tl.style, types);
                if now != block || now.and_then(|b| self.layout(b)).map(|l| l.rect) != at {
                    texts.push(text);
                }
            }
            if !texts.is_empty() {
                rf_util::sort::sort(&mut texts);
                texts.dedup();
                let mut rebuild: FastSet<NodeId> = texts.iter().copied().collect();
                let env = PlaceEnv { ctx, fonts, font_set, inputs, types, svg_type: ctx.registry().find(atoms::SVG) };
                self.place_nodes(&env, root, &texts, &mut rebuild);
            }
        }
        for n in self.local.get_mut().side.drain(..) {
            self.cache.forget(n.index().unwrap());
        }
    }

    /// The nodes that started or stopped being a containing block in this
    /// update (`cb_moved`), when one is on the way of an absolute node up
    /// to its containing block; else none. A card that turns on a hover
    /// over a badge that its own positioned box holds stays paint only.
    pub(super) fn cb_moved_reaching(&mut self, ctx: &Context) -> FastSet<NodeId> {
        let moved: FastSet<NodeId> = self.cb_moved.drain(..).collect();
        if moved.is_empty() || !self.cb_nodes.iter().chain(self.cb_text.keys()).any(|&n| ctx.node(n).is_some() && self.block_moved(ctx, n, &moved)) {
            return FastSet::default();
        }
        moved
    }

    /// Was a box laid out or moved (`moved`) on the way from the absolute
    /// node `node` up to its containing block, the block included?
    fn block_moved(&self, ctx: &Context, node: NodeId, moved: &FastSet<NodeId>) -> bool {
        let mut cur = node;
        loop {
            if moved.contains(&cur) {
                return true;
            }
            if cur != node && self.holds_absolute(ctx, cur) == Some(true) {
                return false;
            }
            match ctx.node(cur).and_then(|n| n.parent) {
                Some(p) => cur = p,
                None => return false,
            }
        }
    }

    /// Is `node` a box that is the containing block of the absolute boxes
    /// below it: a positioned box, one with a transform, the root, or a box
    /// that is no HTML element (in renderfi markup every box is one).
    /// `None`: the node has no box (`display: contents`, a `<show>`).
    fn holds_absolute(&self, ctx: &Context, node: NodeId) -> Option<bool> {
        let l = self.layout(node)?;
        if l.is_span || l.style.contents_box || l.style.layout.display == L::Display::Contents {
            return None;
        }
        let root = ctx.node(node).is_none_or(|n| n.parent.is_none());
        if root || holds_absolute_style(&l.style) || self.placing.contains(&node) {
            return Some(true);
        }
        let ty = ctx.node(node).map(|n| n.ty)?;
        let name = ctx.registry().get(ty).and_then(|t| ctx.atom_name(t.name));
        Some(!name.is_some_and(|n| crate::html::is_element(&n)))
    }

    /// The containing block of the absolute boxes in the lines of text
    /// node `text` (style `style`), when it is not the text itself: on a
    /// web page the nearest positioned ancestor (None in renderfi markup).
    pub(super) fn text_block(&self, ctx: &Context, text: NodeId, style: &ComputedStyle, types: TextTypes) -> Option<NodeId> {
        let holds = holds_absolute_style(style);
        if types.anonymous.is_none() || holds {
            return None;
        }
        ctx.node(text).and_then(|n| n.parent).and_then(|p| self.containing_block(ctx, p))
    }

    /// The containing block of an absolute box whose parent is `from`:
    /// `from` or the nearest ancestor that holds absolute boxes.
    pub(super) fn containing_block(&self, ctx: &Context, from: NodeId) -> Option<NodeId> {
        let mut block = from;
        loop {
            if self.holds_absolute(ctx, block) == Some(true) {
                return Some(block);
            }
            block = ctx.node(block)?.parent?;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn place_in_block(&mut self, ctx: &Context, fonts: &FontCollection, font_set: Option<FontSet>, inputs: &StyleInputs, types: TextTypes, root: NodeId, node: NodeId) {
        let i = node.index().unwrap();
        let Some(nl) = self.layout(node).filter(|l| l.placed && !l.is_span && l.style.layout.display != L::Display::None && l.style.layout.position == L::Position::Absolute) else { return };
        let cs = nl.style.clone();
        let Some(parent) = ctx.node(node).and_then(|n| n.parent) else { return };
        // (a widget that places its children places this one too, and a
        // text node the boxes in its lines)
        if self.placing.contains(&parent) || text_leaf(ctx, parent, types, &self.layouts) {
            return;
        }
        let Some(pl) = self.layout(parent).filter(|l| !l.is_span && l.placed) else { return };
        let prect = pl.rect;
        let pb = &pl.style.layout.border;
        let parent_room = L::Size { width: Some((prect.width - pb.left - pb.right).max(0.0)), height: Some((prect.height - pb.top - pb.bottom).max(0.0)) };
        let Some(block) = self.containing_block(ctx, parent) else { return };
        let Some(local) = self.local.borrow().rects.get(i).copied().flatten() else { return };
        // rf-layout's box of the node (a box placed here before has its
        // place in the parent from rf-layout kept in `cb_static`)
        let from_layout = match self.cb_static.get(&node) {
            Some(&(r, placed)) if placed == local.rect => r,
            _ => local.rect,
        };
        if block == parent {
            // the parent is the containing block: rf-layout's box holds
            if from_layout != local.rect {
                self.cb_static.remove(&node);
                self.set_local_box(ctx, fonts, font_set, inputs, types, root, node, from_layout, parent_room);
            }
            return;
        }
        let Some(bl) = self.layout(block) else { return };
        let b = &bl.style.layout.border;
        let pad = Rect::new(bl.rect.x + b.left, bl.rect.y + b.top, (bl.rect.width - b.left - b.right).max(0.0), (bl.rect.height - b.top - b.bottom).max(0.0));
        let lay = &cs.layout;
        let len = inset_len;
        // the box on one axis: (start, size) in the window. `insets` the
        // start and end insets, `m` the margins, `room` the padding box of
        // the containing block on that axis, `at` and `own` rf-layout's
        // start and the size (measured again where it depends on the
        // block), `k`: with both insets and a size of its own, where the
        // alignment puts it between them (0 the start, 1 the end; CSS
        // Align 3), `end_wins`: right to left (the end inset wins)
        // (`keep`: a replaced element is not stretched by its insets,
        // unless it is `stretch` on that axis, CSS 2 10.3.8)
        let replaced = replaced(ctx, node);
        let axis = |insets: (L::Dimension, L::Dimension), m: (L::Dimension, L::Dimension), size: L::Dimension, min: L::Dimension, max: L::Dimension, k: Option<f32>, room: (f32, f32), at: f32, own: f32, end_wins: bool, keep: bool, across: bool| {
            let (s, e) = (len(insets.0, room.1), len(insets.1, room.1));
            let (ms, me) = (px(m.0), px(m.1));
            let mut w = own;
            if let (Some(s), Some(e), L::Dimension::Auto, None, false) = (s, e, size, k, keep) {
                w = (room.1 - s - e - ms - me).max(0.0);
                if let Some(max) = len(max, room.1) {
                    w = w.min(max);
                }
                if let Some(min) = len(min, room.1) {
                    w = w.max(min);
                }
            }
            let start = match (s, e) {
                (Some(s), Some(e)) if let Some(k) = k => {
                    // (a box larger than the room stays in the block if it can, start first)
                    let at = room.0 + s + ms + k * (room.1 - s - e - ms - me - w);
                    if room.1 - s - e - ms - me < w { at.min(room.0 + room.1 - me - w).max(room.0 + ms) } else { at }
                }
                // (an auto margin takes the room left; both: half each, with
                // too little room across the start keeps its margin, CSS 2
                // 10.3.7; down both stay equal, 10.6.4)
                (Some(s), Some(e)) if m.0 == L::Dimension::Auto || m.1 == L::Dimension::Auto => {
                    let free = room.1 - s - e - ms - me - w;
                    let extra = match (m.0 == L::Dimension::Auto, m.1 == L::Dimension::Auto) {
                        (true, true) if across && free < 0.0 => if end_wins { free } else { 0.0 },
                        (true, true) => free / 2.0,
                        (true, false) => free,
                        _ => 0.0,
                    };
                    room.0 + s + ms + extra
                }
                (Some(s), Some(_)) if !end_wins => room.0 + s + ms,
                (Some(s), None) => room.0 + s + ms,
                (_, Some(e)) => room.0 + room.1 - e - me - w,
                (None, None) => at,
            };
            (start, w)
        };
        let both = |a: L::Dimension, b: L::Dimension| a != L::Dimension::Auto && b != L::Dimension::Auto;
        let aligned = |a: L::AlignSelf| !matches!(a, L::AlignSelf::Auto | L::AlignSelf::Stretch);
        // (`k` of `axis`: both insets, an alignment)
        let kx = (both(lay.inset.left, lay.inset.right) && aligned(lay.justify_self)).then(|| self_side(lay.justify_self, lay.rtl));
        let ky = (both(lay.inset.top, lay.inset.bottom) && aligned(lay.align_self)).then(|| self_side(lay.align_self, false));
        // rf-layout sized the box in the parent: a size that is a percent,
        // or one as large as the content between both insets, is measured
        // again in the containing block (CSS: a percent is of the block)
        let of_block = |size: L::Dimension, min: L::Dimension, max: L::Dimension| [size, min, max].iter().any(|d| matches!(d, L::Dimension::Percent(_) | L::Dimension::Calc(..) | L::Dimension::Expr(_)));
        let fits = |k: Option<f32>, size: L::Dimension| k.is_some() && size == L::Dimension::Auto;
        let measure_w = of_block(lay.size.width, lay.min_size.width, lay.max_size.width) || fits(kx, lay.size.width);
        let measure_h = of_block(lay.size.height, lay.min_size.height, lay.max_size.height) || fits(ky, lay.size.height);
        let block_room = L::Size { width: Some(pad.width), height: Some(pad.height) };
        let between = |insets: (L::Dimension, L::Dimension), m: (L::Dimension, L::Dimension), room: f32| (room - len(insets.0, room).unwrap_or(0.0) - len(insets.1, room).unwrap_or(0.0) - px(m.0) - px(m.1)).max(0.0);
        let avail = L::Size {
            width: L::AvailableSpace::Definite(between((lay.inset.left, lay.inset.right), (lay.margin.left, lay.margin.right), pad.width)),
            height: L::AvailableSpace::Definite(between((lay.inset.top, lay.inset.bottom), (lay.margin.top, lay.margin.bottom), pad.height)),
        };
        let measure = |known: L::Size<Option<f32>>| {
            let (w, h) = (f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2));
            let adapter = Adapter::new(ctx, &self.layouts, &self.vars, &self.sheets, &self.text_cache, self.pixel_scale, fonts, font_set, inputs, types, &self.local, &self.scratch, (w, h), &self.skips, &self.first);
            // (measured on the side: the kept cache stays as the layout left it)
            adapter.side(|cache| L::measure_node_known(&&adapter, node, known, block_room, avail, cache))
        };
        let own_w = match measure_w {
            true => measure(L::Size { width: None, height: (!measure_h).then_some(from_layout.height) }).width,
            false => from_layout.width,
        };
        let (x, w) = axis((lay.inset.left, lay.inset.right), (lay.margin.left, lay.margin.right), lay.size.width, lay.min_size.width, lay.max_size.width, kx, (pad.x, pad.width), prect.x + from_layout.x, own_w, lay.rtl, replaced && lay.justify_self == L::AlignSelf::Auto, true);
        // (a height from the content follows a new width)
        let stretched_h = both(lay.inset.top, lay.inset.bottom) && ky.is_none() && lay.size.height == L::Dimension::Auto && !(replaced && lay.align_self == L::AlignSelf::Auto);
        let own_h = match measure_h || (w != from_layout.width && !stretched_h) {
            true => measure(L::Size { width: Some(w), height: None }).height,
            false => from_layout.height,
        };
        let (y, h) = axis((lay.inset.top, lay.inset.bottom), (lay.margin.top, lay.margin.bottom), lay.size.height, lay.min_size.height, lay.max_size.height, ky, (pad.y, pad.height), prect.y + from_layout.y, own_h, false, replaced && lay.align_self == L::AlignSelf::Auto, false);
        let want = L::Rect { x: x - prect.x, y: y - prect.y, width: w, height: h };
        if want != local.rect {
            let room = L::Size { width: Some(pad.width), height: Some(pad.height) };
            self.set_local_box(ctx, fonts, font_set, inputs, types, root, node, want, room);
        }
        let placed = self.local.borrow().rects.get(i).copied().flatten().map_or(want, |l| l.rect);
        self.cb_static.insert(node, (from_layout, placed));
    }

    /// Gap 560: make `escapes` follow the tree and the styles, after the
    /// styles and before the layout (`restyled`: the nodes styled in this
    /// update). CSS clips a box by the boxes on its containing block
    /// chain only: an absolute box whose containing block is above a box
    /// that clips (`overflow`) shows outside that box and does not scroll
    /// with it. A node that comes in or leaves goes into `restyled` with a
    /// new layout style (its parent's scroll size changes: `placed_later`)
    /// and is lifted again (`lift_positioned`).
    ///
    /// Only these absolute boxes are looked at again: the ones that came
    /// or left (`abs_log`), were styled, or have a node on their way up
    /// that was moved or whose key (`abs_key`: what `escaped_from` reads)
    /// changed. `abs_path` has the absolute boxes and every node above
    /// them. A row that lands in a feed of cards with a badge each costs
    /// its own badges.
    pub(super) fn find_escapes(&mut self, ctx: &Context, restyled: &mut Vec<(NodeId, Option<bool>)>) {
        let version = ctx.structure_version();
        if restyled.is_empty() && version == self.escapes_tree {
            return;
        }
        self.escapes_tree = version;
        let log = std::mem::take(&mut self.abs_log);
        let touch = std::mem::take(&mut self.abs_touch);
        if self.abs_web.is_empty() && self.escapes.is_empty() && self.abs_path.is_empty() {
            self.abs_counted.clear();
            return;
        }
        // the absolute boxes to look at again
        let mut look: Vec<NodeId> = Vec::new();
        let mut path = std::mem::take(&mut self.abs_path);
        if std::mem::take(&mut self.abs_full) {
            path = super::lift::PathMap::of(ctx, self.abs_web.iter().copied(), &|p| self.abs_key(ctx, p));
            self.abs_counted = self.abs_web.clone();
            look.extend(self.abs_web.iter().copied());
            look.extend(self.escapes.keys().copied());
            self.totals.lifted += look.len() as u64;
        } else {
            let mut work = 0u64;
            // (the boxes below a node that was put under another parent:
            // before the boxes that came, whose new nodes are not moved ones)
            let key = |p: NodeId| self.abs_key(ctx, p);
            path.follow_moves(ctx, &key, |path, n, moved| {
                if moved {
                    work += path.below(ctx, n, |c| if self.abs_counted.contains(&c) { look.push(c) });
                }
            });
            let key = |p: NodeId| self.abs_key(ctx, p);
            let counted = &self.abs_counted;
            // (the boxes styled, and those below a node whose key changed)
            for n in restyled.iter().map(|r| r.0).chain(touch) {
                if counted.contains(&n) {
                    look.push(n);
                }
                if path.contains(&n) {
                    work += 1;
                    if path.rekey(n, key(n)) {
                        work += path.below(ctx, n, |c| if counted.contains(&c) { look.push(c) });
                    }
                }
            }
            // (the boxes that came or left: after the keys, the new nodes
            // on the path have new keys)
            let mut log = log;
            log.sort_unstable();
            log.dedup();
            for n in log {
                let (now, was) = (self.abs_web.contains(&n), self.abs_counted.contains(&n));
                if now && !was {
                    self.abs_counted.insert(n);
                    work += path.add(ctx, n, &|p| self.abs_key(ctx, p));
                } else if was && !now {
                    self.abs_counted.remove(&n);
                    path.sub(n);
                }
                look.push(n);
            }
            self.totals.lifted += work + look.len() as u64;
        }
        self.abs_path = path;
        look.sort_unstable();
        look.dedup();
        let mut flipped: Vec<NodeId> = Vec::new();
        for n in look {
            let now = if self.abs_web.contains(&n) { self.escaped_from(ctx, n) } else { None };
            if self.escapes.get(&n) == now.as_ref() {
                continue;
            }
            if self.escapes.contains_key(&n) != now.is_some() {
                flipped.push(n);
            }
            match now {
                Some(found) => self.escapes.insert(n, found),
                None => self.escapes.remove(&n),
            };
            self.escapes_changed.push(n);
            // (which boxes do not clip a lifted node is found with the layers)
            self.layers_key = None;
        }
        // (tests: the same as from all the absolute boxes)
        #[cfg(test)]
        {
            let mut all: FastMap<NodeId, (NodeId, Vec<NodeId>)> = FastMap::default();
            for &n in &self.abs_web {
                if let Some(found) = self.escaped_from(ctx, n) {
                    all.insert(n, found);
                }
            }
            assert!(all == self.escapes, "find_escapes: the boxes with a change gave {:?}, all the boxes give {all:?}", self.escapes);
            let made = super::lift::PathMap::of(ctx, self.abs_web.iter().copied(), &|p| self.abs_key(ctx, p));
            if let Some(d) = self.abs_path.differs(&made) {
                panic!("find_escapes: the path that followed the changes differs: {d}");
            }
        }
        for n in flipped {
            if let Some(l) = n.index().and_then(|i| self.layouts.get_mut(i)).and_then(|l| l.as_mut()).filter(|l| l.id == n) {
                let later = self.escapes.contains_key(&n) || l.style.anchor.as_ref().is_some_and(|a| a.places());
                if l.style.layout.placed_later != later {
                    Arc::make_mut(&mut l.style).layout.placed_later = later;
                    restyled.push((n, Some(false)));
                }
            }
            self.positioned_dirty = true;
            self.lift_changed.push(n);
            self.kept.touch(n);
        }
    }

    /// What `escaped_from` reads of a node above an absolute box: it has
    /// a style, is a span or no box, is positioned, holds fixed boxes, is
    /// placed by a widget, clips, is a root. One bit each.
    pub(super) fn abs_key(&self, ctx: &Context, p: NodeId) -> u64 {
        let Some(l) = p.index().and_then(|i| self.layouts.get(i)).and_then(|l| l.as_ref()).filter(|l| l.id == p) else { return 0 };
        let s = &l.style;
        let bits = [
            true,
            l.is_span,
            s.contents_box,
            s.layout.display == L::Display::Contents,
            s.positioned,
            s.layout.position != L::Position::Relative,
            holds_fixed(s),
            self.placing.contains(&p),
            clips(s),
            ctx.node(p).is_none_or(|n| n.parent.is_none()),
        ];
        bits.iter().enumerate().fold(0u64, |k, (i, &b)| k | (b as u64) << i)
    }

    /// The containing block of the absolute box `node` of a web page and
    /// the boxes between them that clip, when there are any (see
    /// `escapes`). A fixed box under a transform (placed as an absolute
    /// one) has the nearest box that holds fixed boxes as its block.
    fn escaped_from(&self, ctx: &Context, node: NodeId) -> Option<(NodeId, Vec<NodeId>)> {
        // (the styles of this update: a new node has no place yet)
        let styled = |n: NodeId| n.index().and_then(|i| self.layouts.get(i)).and_then(|l| l.as_ref()).filter(|l| l.id == n);
        let fixed = !self.declared_fixed.is_empty() && self.declared_fixed.contains(&node);
        let mut clippers = Vec::new();
        let mut cur = ctx.node(node)?.parent;
        while let Some(p) = cur {
            let parent = ctx.node(p)?.parent;
            let l = styled(p)?;
            let no_box = l.is_span || l.style.contents_box || l.style.layout.display == L::Display::Contents;
            // (as `holds_absolute`)
            let holds = parent.is_none()
                || match fixed {
                    true => holds_fixed(&l.style),
                    false => {
                        !no_box && (l.style.positioned || l.style.layout.position != L::Position::Relative || holds_fixed(&l.style) || self.placing.contains(&p) || !ctx.registry().get(ctx.node(p)?.ty).and_then(|t| ctx.atom_name(t.name)).is_some_and(|n| crate::html::is_element(&n)))
                    }
                };
            if holds {
                return (!clippers.is_empty()).then_some((p, clippers));
            }
            if !no_box && clips(&l.style) {
                clippers.push(p);
            }
            cur = parent;
        }
        None
    }
}

/// Where `justify-self` or `align-self` value `a` puts an absolute box
/// between its two insets: 0 the start (left or top), 1 the end, 0.5 the
/// middle. `rtl`: the box's direction (on the inline axis).
fn self_side(a: L::AlignSelf, rtl: bool) -> f32 {
    use L::AlignSelf::*;
    match a {
        Center => 0.5,
        Left => 0.0,
        Right => 1.0,
        FlexEnd | SelfEnd | LastBaseline => !rtl as u8 as f32,
        _ => rtl as u8 as f32,
    }
}

/// Does a box with this style clip what is inside it (`overflow` other
/// than `visible`, on one axis or both)?
pub(super) fn clips(cs: &ComputedStyle) -> bool {
    cs.paint.clip || cs.scroll.axes & (style::ScrollStyle::CLIP_X | style::ScrollStyle::CLIP_Y) != 0
}
