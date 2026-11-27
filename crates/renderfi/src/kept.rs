//! Kept pieces of the display list.
//!
//! The frame's display list is built from pieces. A piece is the commands
//! of one node and everything below it, in a list of its own; the list
//! around it refers to it with one `Cmd::List`. A piece is used again as
//! long as nothing in its subtree changed and the values it got from above
//! (opacity, offset, snapping) are the same. So a new list costs what
//! changed, plus the path from there to the root.
//!
//! A piece always has offset zero: its commands are the very commands a
//! full build makes, so a list built from pieces is equal to a full one,
//! command for command (`DisplayList::flatten`).
//!
//! What can change a node's commands:
//! - its style, box, text or image: `update` touches the node;
//! - a scroll offset: compared with the offsets of the last list;
//! - the edited text field (caret, selection), the container whose scroll
//!   bar is hovered or held, and sticky nodes (their place follows the
//!   scrolling): recorded for every list;
//! - pixels or a drawing replaced from outside (`Ui::set_image`,
//!   `Ui::set_drawing`): the nodes that show such things are remembered;
//! - a native widget that asks for a repaint: touched;
//! - anything else (`FrameState::invalidate_paint`): no piece is kept.

use rf_core::{Context, NodeId};
use rf_render::{Cmd, DisplayList};
use rf_util::FastSet;
use std::collections::HashMap;
use std::sync::Arc;

/// A subtree gets a list of its own from this weight on (see `weight`).
/// Smaller subtrees stay in the list of the node above: a piece costs an
/// allocation, and the backends follow a pointer for it.
const MIN_WEIGHT: usize = 12;

/// One kept piece: the commands of `id` and its subtree.
struct Piece {
    id: NodeId,
    list: Arc<DisplayList>,
    /// The values from above the commands were made with.
    opacity: f32,
    off: (f32, f32),
    snapping: bool,
    /// Commands in the list and in the pieces nested in it.
    total: usize,
}

#[derive(Default)]
pub(crate) struct Kept {
    /// By node index.
    pieces: Vec<Option<Piece>>,
    /// Nodes that changed since the last list.
    touched: Vec<NodeId>,
    /// Per node index: the round (`round`, one per list) in which the node
    /// last changed: its piece and the ones of every node above it were
    /// dropped, or its piece was made for other values from above.
    dropped_at: Vec<u32>,
    round: u32,
    /// Nothing kept holds (set by changes whose reach is unknown).
    all: bool,
    /// Nodes whose commands show pixels or a drawing that can be replaced
    /// without a change in the tree.
    outside: FastSet<NodeId>,
    outside_changed: bool,
    /// The scroll offsets of the last list.
    scroll: HashMap<NodeId, (f32, f32)>,
    /// The nodes that were recorded for the last list whatever changed:
    /// the edited text field and the container of the active scroll bar
    /// (their looks are not in the tree) and sticky nodes.
    always: Vec<NodeId>,
    /// Commands in the pieces the list being built refers to, less one for
    /// each reference.
    nested: usize,
    /// Open subtrees of the list being built (see `open`).
    open: Vec<Open>,
    /// Most nodes changed for the list being built: every node counts as
    /// changed (see `changed`).
    most_changed: bool,
    /// Tests make pieces of smaller subtrees: 0 stands for `MIN_WEIGHT`.
    min_weight: usize,
}

/// A subtree whose commands are being recorded: it may become a piece.
struct Open {
    id: NodeId,
    start: usize,
    nested: usize,
    opacity: f32,
    off: (f32, f32),
    snapping: bool,
}

/// How much work recording `cmds` again is, about in commands: a glyph run
/// is copied glyph by glyph.
fn weight(cmds: &[Cmd], enough: usize) -> usize {
    let mut w = 0;
    for c in cmds {
        w += match c {
            Cmd::Glyphs { glyphs, .. } => 1 + glyphs.len() / 16,
            _ => 1,
        };
        if w >= enough {
            break;
        }
    }
    w
}

impl Kept {
    /// `node` shows something else now.
    #[inline]
    pub(crate) fn touch(&mut self, node: NodeId) {
        if !self.all {
            self.touched.push(node);
        }
    }

    /// No piece holds any more.
    pub(crate) fn drop_all(&mut self) {
        self.all = true;
    }

    /// Pixels or a drawing were replaced from outside.
    pub(crate) fn outside_changed(&mut self) {
        self.outside_changed = true;
    }

    /// `node` shows pixels or a drawing from outside.
    pub(crate) fn shows_outside(&mut self, node: NodeId) {
        self.outside.insert(node);
    }

    /// `node` left the tree.
    pub(crate) fn forget(&mut self, node: NodeId) {
        if let Some(p) = node.index().and_then(|i| self.pieces.get_mut(i)) {
            *p = None;
        }
    }

    /// Before a list is built: drop the pieces that show something that
    /// changed. `fresh` is false when the tree changed after the last
    /// update (then nothing is known about what changed).
    pub(crate) fn begin(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, always: impl Iterator<Item = NodeId>, fresh: bool) {
        let recorded = std::mem::take(&mut self.always);
        self.nested = 0;
        self.open.clear();
        // a new round: no node has changed for this list so far
        self.most_changed = false;
        let cap = ctx.tree().capacity();
        if self.dropped_at.len() < cap {
            self.dropped_at.resize(cap, 0);
        }
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.dropped_at.fill(0);
            self.round = 1;
        }
        if self.all || !fresh {
            self.all = false;
            self.pieces.clear();
            self.touched.clear();
            self.outside.clear();
            self.outside_changed = false;
            self.always = recorded;
            self.always.clear();
            self.always.extend(always);
            if self.scroll != *scroll {
                self.scroll.clone_from(scroll);
            }
            return;
        }
        if self.scroll != *scroll {
            for (n, at) in scroll {
                if self.scroll.get(n) != Some(at) {
                    self.touched.push(*n);
                }
            }
            self.touched.extend(self.scroll.keys().filter(|n| !scroll.contains_key(n)));
            self.scroll.clone_from(scroll);
        }
        if std::mem::take(&mut self.outside_changed) {
            self.outside.retain(|n| ctx.node(*n).is_some());
            self.touched.extend(self.outside.iter());
        }
        // The nodes recorded for every list: the ones of the last list
        // (the edited field may be another now) and the ones of this list.
        self.touched.extend(&recorded);
        self.always = recorded;
        self.always.clear();
        self.always.extend(always);
        self.touched.extend(&self.always);
        if self.touched.is_empty() {
            return;
        }
        // A big part of the tree changed (a terminal that scrolls, a list
        // that flings): nothing is worth keeping, now or for the next list,
        // and finding the pieces to drop would cost more than it saves.
        // (Tests that ask for small pieces want them in every case.)
        if self.touched.len() * 2 > ctx.tree().len() && self.min_weight == 0 {
            self.pieces.clear();
            self.touched.clear();
            self.most_changed = true;
            return;
        }
        for k in 0..self.touched.len() {
            let mut at = Some(self.touched[k]);
            while let Some(n) = at {
                let Some(i) = n.index() else { break };
                match self.dropped_at.get_mut(i) {
                    // done in this round, with every node above
                    Some(r) if *r == self.round => break,
                    Some(r) => *r = self.round,
                    None => {}
                }
                if let Some(p) = self.pieces.get_mut(i) {
                    *p = None;
                }
                at = ctx.node(n).and_then(|n| n.parent);
            }
        }
        self.touched.clear();
    }

    /// The kept piece of `node` for these values from above, as a command.
    #[inline]
    pub(crate) fn reuse(&mut self, node: NodeId, opacity: f32, off: (f32, f32), snapping: bool) -> Option<Cmd> {
        let i = node.index()?;
        let p = self.pieces.get(i)?.as_ref()?;
        if p.id != node || p.opacity.to_bits() != opacity.to_bits() || (p.off.0.to_bits(), p.off.1.to_bits()) != (off.0.to_bits(), off.1.to_bits()) || p.snapping != snapping {
            // made for other values (the node scrolls, or fades with a node
            // above): it changed, see `changed`
            self.pieces[i] = None;
            if let Some(r) = self.dropped_at.get_mut(i) {
                *r = self.round;
            }
            return None;
        }
        self.nested += p.total - 1;
        Some(Cmd::List { list: p.list.clone(), offset: (0.0, 0.0) })
    }

    /// True when `node`, or a node below it, changed for the list being
    /// built, or when it moved (its piece was made for another offset).
    /// Such a node gets no piece now: what changed once (a row being typed
    /// in, a playhead, a list that scrolls) mostly changes again for the
    /// next list, and a piece that is never used again only costs. Its commands go into the list around it; it gets a piece
    /// with the first list it did not change for.
    #[inline]
    pub(crate) fn changed(&self, node: NodeId) -> bool {
        self.most_changed || node.index().and_then(|i| self.dropped_at.get(i)) == Some(&self.round)
    }

    /// The commands of `node` and its subtree come next in `dl`; `close`
    /// ends them. Subtrees nest.
    #[inline]
    pub(crate) fn open(&mut self, dl: &DisplayList, node: NodeId, opacity: f32, off: (f32, f32), snapping: bool) {
        self.open.push(Open { id: node, start: dl.cmds.len(), nested: self.nested, opacity, off, snapping });
    }

    /// The subtree opened last is recorded: make it a piece if it is big
    /// enough.
    pub(crate) fn close(&mut self, dl: &mut DisplayList) {
        let Some(o) = self.open.pop() else { return };
        let Some(i) = o.id.index() else { return };
        let min = if self.min_weight == 0 { MIN_WEIGHT } else { self.min_weight };
        if weight(&dl.cmds[o.start..], min) < min {
            return;
        }
        let cmds: Vec<Cmd> = dl.cmds.drain(o.start..).collect();
        let total = cmds.len() + (self.nested - o.nested);
        let list = Arc::new(DisplayList { cmds });
        dl.cmds.push(Cmd::List { list: list.clone(), offset: (0.0, 0.0) });
        self.nested = o.nested + total - 1;
        if self.pieces.len() <= i {
            self.pieces.resize_with(i + 1, || None);
        }
        self.pieces[i] = Some(Piece { id: o.id, list, opacity: o.opacity, off: o.off, snapping: o.snapping, total });
    }

    /// Commands in the kept pieces the built list refers to, less one for
    /// each reference: `list.len()` plus this is the size of the flat list.
    pub(crate) fn nested(&self) -> usize {
        self.nested
    }

    /// Make pieces of subtrees from this weight on (for tests).
    #[cfg(test)]
    pub(crate) fn set_min_weight(&mut self, weight: usize) {
        self.min_weight = weight;
        self.all = true;
    }

    /// How many pieces are kept (for tests).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.pieces.iter().flatten().count()
    }
}
