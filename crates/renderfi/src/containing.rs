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
        // the containing block on that axis, `at` and `size` rf-layout's,
        // `end_wins`: right to left (the end inset wins)
        let axis = |insets: (L::Dimension, L::Dimension), m: (L::Dimension, L::Dimension), size: L::Dimension, min: L::Dimension, max: L::Dimension, aligned: bool, room: (f32, f32), at: f32, own: f32, end_wins: bool| {
            let (s, e) = (len(insets.0, room.1), len(insets.1, room.1));
            let (ms, me) = (px(m.0), px(m.1));
            let mut w = own;
            if let (Some(s), Some(e), L::Dimension::Auto, false) = (s, e, size, aligned) {
                w = (room.1 - s - e - ms - me).max(0.0);
                if let Some(max) = len(max, room.1) {
                    w = w.min(max);
                }
                if let Some(min) = len(min, room.1) {
                    w = w.max(min);
                }
            }
            let start = match (s, e) {
                (Some(s), Some(_)) if !end_wins => room.0 + s + ms,
                (Some(s), None) => room.0 + s + ms,
                (_, Some(e)) => room.0 + room.1 - e - me - w,
                (None, None) => at,
            };
            (start, w)
        };
        let aligned = |a: L::AlignSelf| !matches!(a, L::AlignSelf::Auto | L::AlignSelf::Stretch);
        let (x, w) = axis((lay.inset.left, lay.inset.right), (lay.margin.left, lay.margin.right), lay.size.width, lay.min_size.width, lay.max_size.width, aligned(lay.justify_self), (pad.x, pad.width), prect.x + from_layout.x, from_layout.width, lay.rtl);
        let (y, h) = axis((lay.inset.top, lay.inset.bottom), (lay.margin.top, lay.margin.bottom), lay.size.height, lay.min_size.height, lay.max_size.height, aligned(lay.align_self), (pad.y, pad.height), prect.y + from_layout.y, from_layout.height, false);
        let want = L::Rect { x: x - prect.x, y: y - prect.y, width: w, height: h };
        if want != local.rect {
            let room = L::Size { width: Some(pad.width), height: Some(pad.height) };
            self.set_local_box(ctx, fonts, font_set, inputs, types, root, node, want, room);
        }
        let placed = self.local.borrow().rects.get(i).copied().flatten().map_or(want, |l| l.rect);
        self.cb_static.insert(node, (from_layout, placed));
    }

    /// Gap 560: make `escapes` again, after the styles and before the
    /// layout, when the tree or a style changed (`restyled`). CSS clips a
    /// box by the boxes on its containing block chain only: an absolute
    /// box whose containing block is above a box that clips (`overflow`)
    /// shows outside that box and does not scroll with it. A node that
    /// comes in or leaves goes into `restyled` with a new layout style
    /// (its parent's scroll size changes: `placed_later`) and is lifted
    /// again (`lift_positioned`). Costs the absolute boxes of a web page,
    /// each up to its containing block (nearly always its parent).
    pub(super) fn find_escapes(&mut self, ctx: &Context, restyled: &mut Vec<(NodeId, Option<bool>)>) {
        let version = ctx.structure_version();
        if restyled.is_empty() && version == self.escapes_tree {
            return;
        }
        if version != self.escapes_tree {
            self.abs_web.retain(|&n| ctx.node(n).is_some());
            self.escapes_tree = version;
        }
        if self.abs_web.is_empty() && self.escapes.is_empty() {
            return;
        }
        let mut now: FastMap<NodeId, (NodeId, Vec<NodeId>)> = FastMap::default();
        for &n in &self.abs_web {
            if let Some(found) = self.escaped_from(ctx, n) {
                now.insert(n, found);
            }
        }
        if now == self.escapes {
            return;
        }
        let flipped: Vec<NodeId> = now.keys().filter(|n| !self.escapes.contains_key(n)).chain(self.escapes.keys().filter(|n| !now.contains_key(n))).copied().collect();
        self.escapes = now;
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
        // (which boxes do not clip a lifted node is found with the layers)
        self.layers_key = None;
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

/// Does a box with this style clip what is inside it (`overflow` other
/// than `visible`, on one axis or both)?
pub(super) fn clips(cs: &ComputedStyle) -> bool {
    cs.paint.clip || cs.scroll.axes & (style::ScrollStyle::CLIP_X | style::ScrollStyle::CLIP_Y) != 0
}
