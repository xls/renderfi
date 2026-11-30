//! Kept pieces of the display list.
//!
//! The frame's display list is built from pieces. A piece is the commands
//! of one node and everything below it, in a list of its own; the list
//! around it refers to it with one `Cmd::List`. A piece is used again as
//! long as nothing in its subtree changed and the values it got from above
//! (opacity, offset, snapping, the clip around it) are the same. So a new list costs what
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
//!
//! # When a piece is made
//!
//! A piece costs an allocation and a copy of its commands, so it must be
//! used again to pay. What changed for one list mostly changes for the
//! next too (a row being typed in, a playhead, a list that scrolls). So:
//!
//! - A subtree becomes a piece when it is recorded **a second time** with
//!   nothing changed in it and the same values from above. The first time
//!   only those values are noted (`Piece::list` is `None`).
//! - A subtree that was recorded for other values before (it scrolls, or
//!   fades with a node above) is moving: everything below it moves the
//!   same way, so nothing is looked up or noted below it (`Reuse::Moved`).
//!   The same holds for the nodes below a scroll container whose offset
//!   changed; only runs of children are still looked up there (see below).
//! - When every node is styled again, or most of the tree changed, the
//!   list is built in one piece.
//!
//! With these rules a frame where everything changes costs what a list in
//! one piece costs, and after a change the tree gets its pieces back
//! within two lists.
//!
//! # Runs of children
//!
//! A node with many children (a list) has them in runs of `RUN` children
//! in a row, and a run is a piece too, with the same rules. A row is
//! often too small for a piece of its own. Without runs a change in one
//! row records every row on the screen again; with runs it records the
//! run of that row, and the other runs are one command each. A change in
//! a row out of view records no row at all.
//!
//! A run is not dropped when something in it changes: that would need the
//! place of the child among its parent's children. It is checked when it
//! is about to be used. Each list has a round number, and `begin` notes
//! for each node the last round in which something in its subtree changed
//! (`dropped_at`) and the last round in which the node itself changed
//! (`own_at`, also when its list of children changed). A run holds while
//! none of its children has a round later than the run's, nor its parent
//! an own round later than it.
//!
//! A run whose children were all in view when it was recorded, and are
//! all in view now, may also have moved: when only the offset from above
//! changed, by a whole number of pixels (a list that scrolls), the run is
//! used again with that offset (`Cmd::List::offset`). The offset is
//! always from where the run was recorded, so moves do not add up. A run
//! that moved is made a piece the second time it is recorded, as if it
//! had not moved. So a scroll step records only the rows that come into
//! view and the runs at the edges. `RF_PAINT_MOVES=0` turns it off.
//! The rows need not be children of the scroll container: a run moves at
//! any depth below it (a table in a page that scrolls), as long as
//! nothing between them changes the clip or moves in another way.
//!
//! It is exact: the run drawn at the offset is bit for bit the run a new
//! recording makes there. Boxes snapped to the pixel grid land on the same
//! pixels. A glyph run keeps its glyph places and only its origin moves
//! (`Cmd::Glyphs`, `textfield::TextAt`). The scale is a power of two and
//! the offsets are on the pixel grid (`Above::moved_to`), so these numbers
//! are exact: the origin plus the move is the origin of a new recording.
//! At other scales (1.25, 1.5) a run that moved is recorded again. "All in view" means the ink of each child is
//! inside the clip: a child only partly in view may have parts left out
//! of the list, and those would be missing at the new place.

use rf_core::{Context, NodeId};
use rf_render::{Cmd, DisplayList};
use rf_util::{FastMap, FastSet};
use std::collections::HashMap;
use std::sync::Arc;

/// A subtree gets a list of its own from this weight on (see `weight`).
/// Smaller subtrees stay in the list of the node above: a piece costs an
/// allocation, and the backends follow a pointer for it.
const MIN_WEIGHT: usize = 12;

/// Children in a run (see the module's docs). A divisor of the groups of
/// the ink bounds (`frame.rs`, `GROUP`), so a group out of view leaves out
/// whole runs.
pub(crate) const RUN: usize = if cfg!(test) { 3 } else { 4 };
/// A node gets runs from this many children on.
pub(crate) const RUN_MIN: usize = if cfg!(test) { 3 } else { 16 };

/// The values from above that the commands of a subtree are made with.
#[derive(Clone, Copy)]
pub(crate) struct Above {
    pub opacity: f32,
    pub off: (f32, f32),
    pub snapping: bool,
    /// The clip around it (x0, y0, x1, y1): the nodes inside that are all
    /// outside it are left out of the list.
    pub clip: [f32; 4],
}

impl Above {
    /// The same bits (so `-0.0` is not `0.0`: the commands may differ).
    fn same(&self, o: &Above) -> bool {
        self.opacity.to_bits() == o.opacity.to_bits()
            && self.off.0.to_bits() == o.off.0.to_bits()
            && self.off.1.to_bits() == o.off.1.to_bits()
            && self.snapping == o.snapping
            && self.clip.iter().zip(&o.clip).all(|(a, b)| a.to_bits() == b.to_bits())
    }

    /// The move from `self` to `o` when it is all that differs and it is
    /// a whole number of pixels at `scale`: commands made with `self`,
    /// moved by it, are the commands made with `o`, bit for bit.
    ///
    /// That needs numbers on the pixel grid that are exact: the scale is a
    /// power of two (1, 2, 4: a pixel of the grid is 1, 1/2, 1/4), and both
    /// offsets are on the grid and below 2^16. Then a box snapped to the
    /// grid and moved (`frame::snap_off`) has the edges of the box snapped
    /// at the new place, and a glyph run, which keeps its places and moves
    /// only its origin (`Cmd::Glyphs`, `textfield::TextAt`), has the origin
    /// a new recording makes.
    fn moved_to(&self, o: &Above, scale: f32) -> Option<(f32, f32)> {
        // (no scale given: 1, as for snapping)
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let grid = |v: f32| {
            let px = v * scale;
            px == px.round() && v.abs() < 65536.0
        };
        let exact = scale.to_bits() & 0x007F_FFFF == 0 && (1.0..=4.0).contains(&scale);
        let d = (self.off.0 - o.off.0, self.off.1 - o.off.1);
        let same = self.opacity.to_bits() == o.opacity.to_bits() && self.snapping == o.snapping && self.clip.iter().zip(&o.clip).all(|(a, b)| a.to_bits() == b.to_bits());
        (same && exact && grid(self.off.0) && grid(self.off.1) && grid(o.off.0) && grid(o.off.1)).then_some(d)
    }
}

/// What is kept of a subtree that is big enough for a piece.
struct Piece {
    /// The node; for a run its first child.
    id: NodeId,
    /// The piece. None: the subtree was recorded once with `above`; it
    /// becomes a piece when it is recorded again unchanged.
    list: Option<Arc<DisplayList>>,
    above: Above,
    /// Commands in the list and in the pieces nested in it.
    total: u32,
    /// Its commands, moved by an offset, are the commands made at the new
    /// place: nothing in it is drawn in a transform, a layer, a backdrop
    /// or at a fixed place (`Kept::unmovable`).
    movable: bool,
}

/// What is kept of a run of children (see the module's docs).
struct Run {
    piece: Piece,
    /// Its last child.
    last: NodeId,
    /// The round it was recorded or noted in.
    made: u32,
    /// Every child was in view when it was recorded (see [`Whole`]).
    whole: Whole,
}

/// Every child of a run is drawn, and the ink of each is inside the clip
/// across (`[0]`) and down (`[1]`). A run moved down is the run recorded
/// at the new place only when nothing of it was left out of the list for
/// the clip, at the old place and at the new one, down (a child partly in
/// view may have parts left out); across nothing changed.
pub(crate) type Whole = [bool; 2];

/// The run may move by `d` with nothing left out (see [`Whole`]).
fn fits(whole: Whole, d: (f32, f32)) -> bool {
    (d.0 == 0.0 || whole[0]) && (d.1 == 0.0 || whole[1])
}

/// What `Kept::reuse` found for a node.
pub(crate) enum Reuse {
    /// Its piece holds: this command stands for the whole subtree.
    Piece(Cmd),
    /// It was recorded for other values from above: it is moving, and so
    /// is everything below it.
    Moved,
    /// Nothing to use: record it.
    Record,
}

#[derive(Default)]
pub(crate) struct Kept {
    /// By node index.
    pieces: Vec<Option<Piece>>,
    /// The runs of children, by their first child (few: the runs in view).
    runs: FastMap<NodeId, Run>,
    /// Per node index: the round in which the node itself changed last.
    own_at: Vec<u32>,
    /// Nodes that changed since the last list.
    touched: Vec<NodeId>,
    /// Per node index: the round (`round`, one per list) in which the
    /// pieces of the node and of every node above it were dropped.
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
    /// The scroll containers whose offset changed for the list being built.
    scrolled: Vec<NodeId>,
    /// The nodes that were recorded for the last list whatever changed:
    /// the edited text field and the container of the active scroll bar
    /// (their looks are not in the tree) and sticky nodes.
    always: Vec<NodeId>,
    /// Commands in the pieces the list being built refers to, less one for
    /// each reference.
    nested: usize,
    /// Open subtrees of the list being built (see `open`).
    open: Vec<Open>,
    /// The commands of the kept runs found for the list being built, until
    /// their place comes (`hold`, `held`).
    held: Vec<Cmd>,
    /// Tests make pieces of smaller subtrees: 0 stands for `MIN_WEIGHT`.
    min_weight: usize,
    /// No runs of children (`RF_PAINT_RUNS=0`, for measuring).
    no_runs: bool,
    /// Runs may be used again at an offset (on unless `RF_PAINT_MOVES=0`).
    moves: bool,
    /// The pixel scale of the last `reuse_run` that found a run moved.
    scale: f32,
    /// Counts what the list being built draws that does not move with an
    /// offset (see `Piece::movable`).
    unmovable: u32,
    /// Nodes that changed since the ink bounds were last brought up to
    /// date (`FrameState::ink_sync`): the same nodes as `touched`, kept on
    /// their own because the bounds are also used without a new list.
    changed: Vec<NodeId>,
    /// No ink bounds hold any more.
    changed_all: bool,
}

/// More changed nodes than this are not listed one by one: all ink bounds
/// are dropped (the list cannot grow without end when no list is built).
const CHANGED_MAX: usize = 1 << 16;

/// A subtree whose commands are being recorded: it may become a piece.
struct Open {
    id: NodeId,
    start: usize,
    nested: usize,
    above: Above,
    /// For a run: its last child. `NodeId::NULL` for a node.
    last: NodeId,
    /// For a run: every child is in view (see [`Whole`]).
    whole: Whole,
    /// `Kept::unmovable` when it was opened.
    unmovable: u32,
}

/// How much work recording `cmds` again is, about in commands (a glyph run
/// is copied glyph by glyph), counted up to `enough`.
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
    /// For memory reports: the bytes of the kept pieces and their tables,
    /// and how many pieces there are. The pieces' lists go into `seen`.
    pub(crate) fn memory(&self, seen: &mut rf_util::FastSet<usize>) -> (usize, usize) {
        use rf_util::mem::{map_bytes, set_bytes, vec_bytes};
        let mut bytes = vec_bytes(&self.pieces) + map_bytes(&self.runs) + vec_bytes(&self.own_at) + vec_bytes(&self.touched) + vec_bytes(&self.changed) + vec_bytes(&self.dropped_at) + set_bytes(&self.outside) + map_bytes(&self.scroll);
        let mut count = 0;
        for list in self.pieces.iter().flatten().chain(self.runs.values().map(|r| &r.piece)).filter_map(|p| p.list.as_ref()) {
            count += 1;
            if seen.insert(Arc::as_ptr(list) as usize) {
                bytes += size_of::<DisplayList>() + list.heap_bytes(seen);
            }
        }
        (bytes, count)
    }

    /// `node` shows something else now.
    #[inline]
    pub(crate) fn touch(&mut self, node: NodeId) {
        if !self.all {
            self.touched.push(node);
        }
        self.changed(node);
    }

    /// No piece holds any more.
    pub(crate) fn drop_all(&mut self) {
        self.all = true;
        self.changed_all = true;
        self.changed.clear();
    }

    /// Note `node` for the ink bounds.
    #[inline]
    fn changed(&mut self, node: NodeId) {
        if self.changed_all {
            return;
        }
        if self.changed.len() >= CHANGED_MAX {
            self.changed_all = true;
            self.changed.clear();
            return;
        }
        self.changed.push(node);
    }

    /// For the ink bounds: (drop them all, the nodes that changed). The
    /// caller clears both.
    pub(crate) fn ink_changes(&mut self) -> (&mut bool, &mut Vec<NodeId>) {
        (&mut self.changed_all, &mut self.changed)
    }

    /// True when no change waits for `ink_changes`.
    #[inline]
    pub(crate) fn ink_clean(&self) -> bool {
        !self.changed_all && self.changed.is_empty()
    }

    /// Pixels or a drawing were replaced from outside.
    pub(crate) fn outside_changed(&mut self) {
        self.outside_changed = true;
    }

    /// `node` shows pixels or a drawing from outside.
    pub(crate) fn shows_outside(&mut self, node: NodeId) {
        self.outside.insert(node);
    }

    /// The nodes that show pixels or a drawing from outside.
    pub(crate) fn outside(&self) -> impl Iterator<Item = &NodeId> {
        self.outside.iter()
    }

    /// `node` left the tree.
    pub(crate) fn forget(&mut self, node: NodeId) {
        if let Some(p) = node.index().and_then(|i| self.pieces.get_mut(i)) {
            *p = None;
        }
        if !self.runs.is_empty() {
            self.runs.remove(&node);
        }
        if !self.outside.is_empty() {
            self.outside.remove(&node);
        }
        self.changed(node);
    }

    /// Before a list is built: drop the pieces that show something that
    /// changed. `fresh` is false when the tree changed after the last
    /// update (then nothing is known about what changed). `always`: nodes
    /// to record whatever changed.
    ///
    /// False: build this list in one piece (nothing is kept, and nothing
    /// in this list is worth keeping).
    pub(crate) fn begin(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, always: impl Iterator<Item = NodeId>, fresh: bool) -> bool {
        let recorded = std::mem::take(&mut self.always);
        self.nested = 0;
        self.open.clear();
        self.held.clear();
        self.scrolled.clear();
        if self.all || !fresh {
            self.all = false;
            self.pieces.clear();
            self.runs.clear();
            self.touched.clear();
            // (`outside` stays: a node inside a layer whose kept picture is
            // used again is not visited, so it is not noted again)
            self.outside_changed = false;
            self.always = recorded;
            self.always.clear();
            self.always.extend(always);
            if self.scroll != *scroll {
                self.scroll.clone_from(scroll);
            }
            return false;
        }
        // (what changed itself; a scroll container that scrolled did not:
        // its children's offset is part of `Above`)
        let own = self.touched.len();
        if self.scroll != *scroll {
            for (n, at) in scroll {
                if self.scroll.get(n) != Some(at) {
                    self.scrolled.push(*n);
                }
            }
            self.scrolled.extend(self.scroll.keys().filter(|n| !scroll.contains_key(n)));
            self.touched.extend(&self.scrolled);
            self.scroll.clone_from(scroll);
        }
        let past = self.touched.len();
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
            return true;
        }
        // Most of the tree changed (a terminal that scrolls): nothing is
        // worth keeping, now or for the next list, and finding the pieces
        // to drop would cost more than it saves. (A node is touched up to
        // three times: changed, styled, placed. Tests that ask for small
        // pieces want them in every case.)
        if self.touched.len() > 2 * ctx.tree().len() && self.min_weight == 0 {
            self.pieces.clear();
            self.runs.clear();
            self.touched.clear();
            return false;
        }
        let cap = ctx.tree().capacity();
        if self.dropped_at.len() < cap {
            self.dropped_at.resize(cap, 0);
            self.own_at.resize(cap, 0);
        }
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.dropped_at.fill(0);
            self.own_at.fill(0);
            self.runs.clear();
            self.round = 1;
        }
        for k in (0..own).chain(past..self.touched.len()) {
            if let Some(i) = self.touched[k].index()
                && let Some(r) = self.own_at.get_mut(i)
            {
                *r = self.round;
            }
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
        true
    }

    /// True when the scroll offset of `node` changed for this list: what
    /// is below it moves.
    #[inline]
    pub(crate) fn scrolled(&self, node: NodeId) -> bool {
        !self.scrolled.is_empty() && self.scrolled.contains(&node)
    }

    /// What is kept of `node` for these values from above.
    #[inline]
    pub(crate) fn reuse(&mut self, node: NodeId, above: Above) -> Reuse {
        let Some(Some(p)) = node.index().and_then(|i| self.pieces.get_mut(i)) else { return Reuse::Record };
        if p.id != node {
            return Reuse::Record;
        }
        if !p.above.same(&above) {
            // it moves: note where it is now, to see when it has come to rest
            (p.list, p.above, p.total) = (None, above, 0);
            return Reuse::Moved;
        }
        match &p.list {
            Some(list) => {
                self.nested += p.total as usize - 1;
                self.unmovable += !p.movable as u32;
                Reuse::Piece(Cmd::List { list: list.clone(), offset: (0.0, 0.0) })
            }
            None => Reuse::Record,
        }
    }

    /// The commands of `node` and its subtree are in `dl` from `start` on,
    /// until `close`. Subtrees nest.
    #[inline]
    pub(crate) fn open(&mut self, node: NodeId, start: usize, above: Above) {
        self.open.push(Open { id: node, start, nested: self.nested, above, last: NodeId::NULL, whole: [false; 2], unmovable: self.unmovable });
    }

    /// What is kept of the run of children `kids` of `parent` (in tree
    /// order) for these values from above. `Moved`: everything in it moves
    /// (it is noted where it is now).
    ///
    /// A kept run that only moved by whole pixels, with every child in view
    /// then and now (`whole`), is used again at an offset: a list that
    /// scrolls records only the rows that come into view.
    pub(crate) fn reuse_run(&mut self, parent: NodeId, kids: &[NodeId], above: Above, whole: impl FnOnce() -> Whole, scale: f32) -> Reuse {
        let (Some(&first), Some(&last)) = (kids.first(), kids.last()) else { return Reuse::Record };
        let Some(r) = self.runs.get_mut(&first) else { return Reuse::Record };
        let round = |v: &Vec<u32>, n: NodeId| n.index().and_then(|i| v.get(i)).copied().unwrap_or(0);
        let made = r.made;
        let holds = r.last == last && round(&self.own_at, parent) <= made && kids.iter().all(|&c| round(&self.dropped_at, c) <= made);
        if !holds {
            self.runs.remove(&first);
            return Reuse::Record;
        }
        let p = &mut r.piece;
        if !p.above.same(&above) {
            // Moved by whole pixels, with every child in view (asked only
            // then: a fling by parts of a pixel pays nothing for it)
            let moved = p.above.moved_to(&above, scale).filter(|_| self.moves);
            if let Some(offset) = moved
                && fits(whole(), offset)
            {
                // (its commands stay made for the old values: the offset
                // is always from there, so moves do not add up)
                match &p.list {
                    Some(list) if fits(r.whole, offset) && p.movable => {
                        self.nested += p.total as usize - 1;
                        return Reuse::Piece(Cmd::List { list: list.clone(), offset });
                    }
                    // recorded once, and it only moved: record it again,
                    // as a piece (`recorded` sees the move)
                    None if fits(r.whole, offset) => self.scale = scale,
                    // recorded again: it may move by whole pixels next
                    _ => {
                        self.runs.remove(&first);
                    }
                }
                return Reuse::Record;
            }
            (p.list, p.above, p.total, r.made) = (None, above, 0, self.round);
            return Reuse::Moved;
        }
        match &p.list {
            Some(list) => {
                self.nested += p.total as usize - 1;
                self.unmovable += !p.movable as u32;
                Reuse::Piece(Cmd::List { list: list.clone(), offset: (0.0, 0.0) })
            }
            None => Reuse::Record,
        }
    }

    /// The commands of the run of children from `first` to `last` are in
    /// `dl` from `start` on, until `close`.
    #[inline]
    pub(crate) fn open_run(&mut self, first: NodeId, last: NodeId, start: usize, above: Above, whole: Whole) {
        self.open.push(Open { id: first, start, nested: self.nested, above, last, whole, unmovable: self.unmovable });
    }

    /// The list being built draws something that does not move with an
    /// offset (a transform, a layer, a backdrop, a node at a fixed place):
    /// a run that holds it is not used again at an offset.
    #[inline]
    pub(crate) fn unmovable(&mut self) {
        self.unmovable = self.unmovable.wrapping_add(1);
    }

    /// Keep the piece of a run until its place in the list comes: the
    /// pieces come back last first (`held`), as the walk's stack gives them.
    #[inline]
    pub(crate) fn hold(&mut self, piece: Cmd) {
        self.held.push(piece);
    }

    /// The piece held last.
    #[inline]
    pub(crate) fn held(&mut self) -> Option<Cmd> {
        self.held.pop()
    }

    /// The subtree opened last is recorded.
    #[inline]
    pub(crate) fn close(&mut self, dl: &mut DisplayList) {
        if let Some(o) = self.open.pop() {
            self.recorded(dl, o);
        }
    }

    /// `open` and `close` in one, for a node with nothing below it.
    #[inline]
    pub(crate) fn leaf(&mut self, dl: &mut DisplayList, node: NodeId, start: usize, above: Above) {
        if dl.cmds.len() > start {
            self.recorded(dl, Open { id: node, start, nested: self.nested, above, last: NodeId::NULL, whole: [false; 2], unmovable: self.unmovable });
        }
    }

    /// A subtree was recorded. If it is big enough: the second time in a
    /// row with nothing changed it becomes a piece, the first time its
    /// values from above are noted (see the module's docs).
    fn recorded(&mut self, dl: &mut DisplayList, o: Open) {
        let Some(i) = o.id.index() else { return };
        let min = if self.min_weight == 0 { MIN_WEIGHT } else { self.min_weight };
        if weight(&dl.cmds[o.start..], min) < min {
            return;
        }
        let run = o.last != NodeId::NULL;
        let movable = self.unmovable == o.unmovable;
        // (an entry that is still there is this node's, for these values:
        // `reuse` saw it before the node was recorded, and a run that
        // `reuse_run` kept holds; a run may also have moved by whole pixels)
        let again = if run {
            self.runs.get(&o.id).is_some_and(|r| r.last == o.last && (r.piece.above.same(&o.above) || (movable && r.piece.above.moved_to(&o.above, self.scale).is_some_and(|d| fits(r.whole, d) && fits(o.whole, d)))))
        } else {
            self.pieces.get(i).and_then(Option::as_ref).is_some_and(|p| p.id == o.id && p.above.same(&o.above))
        };
        let mut piece = Piece { id: o.id, list: None, above: o.above, total: 0, movable };
        if again {
            let cmds: Vec<Cmd> = dl.cmds.drain(o.start..).collect();
            let total = cmds.len() + (self.nested - o.nested);
            piece.total = total as u32;
            let list = Arc::new(DisplayList { cmds });
            dl.cmds.push(Cmd::List { list: list.clone(), offset: (0.0, 0.0) });
            self.nested = o.nested + total - 1;
            piece.list = Some(list);
        }
        if run {
            self.runs.insert(o.id, Run { piece, last: o.last, made: self.round, whole: o.whole });
        } else {
            if self.pieces.len() <= i {
                self.pieces.resize_with(i + 1, || None);
            }
            self.pieces[i] = Some(piece);
        }
    }

    /// Commands in the kept pieces the built list refers to, less one for
    /// each reference: `list.len()` plus this is the size of the flat list.
    pub(crate) fn nested(&self) -> usize {
        self.nested
    }

    /// Keep runs of children (on unless `RF_PAINT_RUNS=0`).
    pub(crate) fn set_runs(&mut self, on: bool) {
        self.no_runs = !on;
    }

    /// Use runs again at an offset (on unless `RF_PAINT_MOVES=0`).
    pub(crate) fn set_moves(&mut self, on: bool) {
        self.moves = on;
    }

    /// True when runs may be used again at an offset.
    #[inline]
    pub(crate) fn moves(&self) -> bool {
        self.moves
    }

    /// True when children are kept in runs.
    #[inline]
    pub(crate) fn runs(&self) -> bool {
        !self.no_runs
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
        self.pieces.iter().flatten().chain(self.runs.values().map(|r| &r.piece)).filter(|p| p.list.is_some()).count()
    }
}
