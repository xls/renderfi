//! The layout cache: what each node answered under which constraints.
//!
//! A result depends only on the node's subtree (styles, children, measured
//! content) and on the exact constraints, so a cached result stays right
//! until something in the subtree changes. Kept between layouts, the cache
//! makes the next layout incremental:
//!
//! - The caller reports every changed node ([`LayoutCache::mark`], then
//!   [`LayoutCache::propagate`]). Its results are dropped, and those of its
//!   ancestors, because their sizes may come from it.
//! - Going up stops at a *relayout boundary*: a node whose size never came
//!   from its content (every cached answer was fixed by the constraints and
//!   its own style, like a box with a set width and height), or the parent
//!   of an absolutely positioned node (which never sizes its parent). Such
//!   a node is laid out again with the constraints it had; nothing above it
//!   is touched.
//! - Where no such boundary is known, the results are not dropped at once.
//!   The node is *checked* before the next layout: every size it gave
//!   before is worked out again, for the same constraints. When all of
//!   them are the same as before, nothing above the node can change (the
//!   nodes above read nothing of it but these sizes and its style): the
//!   node is laid out again where it is, and the walk up ends there. Else
//!   its parent is checked in the same way, and so on. So a change stops
//!   at the first node whose size it does not change: a label with new
//!   text of the same height, a row of a list. A node that changed only in
//!   what is inside it ([`LayoutCache::mark_content`]) is checked itself.
//! - The layout then skips every node that kept its result and gets the
//!   same constraints again: its whole subtree keeps its layout.
//! - A subgrid keeps no results: it is laid out with the tracks of its
//!   parent, which are no part of its constraints. A change below it goes
//!   on to the parent grid, as through a box with `display: contents`.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use super::{AvailableSpace, Display, Framed, Inputs, LayoutTree, Mode, Output, Size};
use AvailableSpace::{Definite, MaxContent, MinContent};

// ---------------------------------------------------------------------------
// Small fast hasher (FxHash-style) so the cache stays cheap. Zero deps.
// ---------------------------------------------------------------------------

#[derive(Default, Clone, Copy)]
pub(super) struct FxHasher {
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

/// Exact constraints (the bits of each number):
/// [known w, known h, avail w, avail h, parent w, parent h, flags].
/// Exact, not rounded: a cached result is then the same as a new one, so
/// an incremental layout gives the very same numbers as a full one.
pub(super) type Key = [u32; 7];

/// No value. A NaN pattern: real lengths are finite.
const NO: u32 = u32::MAX;

fn k(v: f32) -> u32 {
    (v + 0.0).to_bits() // -0.0 and 0.0 are one key
}
fn k_opt(v: Option<f32>) -> u32 {
    v.map_or(NO, k)
}
fn k_avail(a: AvailableSpace) -> u32 {
    match a {
        Definite(v) => k(v),
        MinContent => NO,
        MaxContent => NO - 1,
    }
}

pub(super) fn key(inp: &Inputs) -> Key {
    [
        k_opt(inp.known.width),
        k_opt(inp.known.height),
        k_avail(inp.avail.width),
        k_avail(inp.avail.height),
        k_opt(inp.parent.width),
        k_opt(inp.parent.height),
        inp.ignore_size as u32 | (inp.indefinite as u32) << 4 | (inp.collapse as u32) << 8 | (inp.baseline as u32) << 9,
    ]
}

/// The constraints of a key (the inverse of `key`), for a layout. The key
/// keeps every bit of them, except the sign of a zero (which the cache
/// does not tell apart anyway).
pub(super) fn inputs(key: &Key) -> Inputs {
    let opt = |b: u32| (b != NO).then(|| f32::from_bits(b));
    let avail = |b: u32| match b {
        NO => MinContent,
        b if b == NO - 1 => MaxContent,
        b => Definite(f32::from_bits(b)),
    };
    Inputs {
        known: Size { width: opt(key[0]), height: opt(key[1]) },
        avail: Size { width: avail(key[2]), height: avail(key[3]) },
        parent: Size { width: opt(key[4]), height: opt(key[5]) },
        ignore_size: (key[6] & 0xF) as u8,
        indefinite: ((key[6] >> 4) & 0xF) as u8,
        collapse: (key[6] >> 8) & 1 != 0,
        baseline: (key[6] >> 9) & 1 != 0,
        mode: Mode::Layout,
    }
}

/// Measured sizes kept per node in a list in `LayoutCache::more` (many
/// nodes are never measured, most once or twice: a slot of its own for
/// each would cost more); more than this many go to
/// `LayoutCache::overflow`, so nothing is ever evicted.
const SLOTS: usize = 4;

/// `LayoutCache::overflow` is not looked through for dead entries while it
/// holds fewer than this.
const OVERFLOW_MIN: usize = 256;

/// One measured size: the constraints and the answer.
type Entry = (Key, Output);

/// What a slot knows about the node's last layout (as opposed to measuring).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    /// Never laid out, or dropped.
    None,
    /// `lay_out` is the result for `lay`, and the subtree has its layout.
    Valid,
    /// Something below changed: lay out again, `lay` are the constraints.
    Stale,
    /// Under `display: none`: the whole subtree has a zero layout.
    Hidden,
}

/// The node's size came from its content at least once since the slot was
/// emptied (so a change below can change an answer given to its parent).
const CONTENT_SIZED: u8 = 1;
/// Last laid out as an absolutely positioned child.
const ABS: u8 = 2;
/// Emptied by `propagate`, which went on to the parent from here.
const WALKED: u8 = 4;
/// Listed in `LayoutCache::used`.
const USED: u8 = 8;
/// Waiting for its check (listed in `LayoutCache::checks`): the results
/// are still there, to compare the new ones with.
const CHECK: u8 = 16;
/// Some measured size of the node is in `LayoutCache::overflow`.
const MANY: u8 = 32;
/// What the node was when its results were made: a leaf, and one with
/// content of its own (`shape`). The constraints it is asked with are
/// made simpler for a leaf, so results of another shape are not compared.
const LEAF: u8 = 64;
const CONTENT: u8 = 128;

/// The shape bits of a node, for `set_measured` and `set_laid_out`.
pub(super) fn shape(leaf: bool, content: bool) -> u8 {
    if !leaf {
        0
    } else if content {
        LEAF | CONTENT
    } else {
        LEAF
    }
}

/// The results a node had before its check (see `LayoutCache::take_check`).
pub(super) struct Old {
    pub(super) measured: [(Key, Output); SLOTS],
    pub(super) len: usize,
    /// The constraints and the result of its layout.
    pub(super) lay: (Key, Output),
    /// The shape it had (see `shape`).
    pub(super) shape: u8,
    /// It was laid out as an absolutely positioned child.
    pub(super) abs: bool,
}

/// Counts of the work done with a cache, for tests and benches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutCounters {
    /// Nodes laid out (not the ones that kept their layout).
    pub laid_out: u64,
    /// Sizes worked out (not the ones the cache had).
    pub measured: u64,
    /// Nodes checked: their sizes were worked out again and compared.
    pub checked: u64,
    /// Checks that found every size the same: the change ended there.
    pub stopped: u64,
}

#[derive(Clone, Copy)]
struct Slot {
    /// 1 + the index in `LayoutCache::more` of the list of measured sizes
    /// (up to `SLOTS`); 0 for none.
    more: u32,
    len: u8,
    flags: u8,
    state: State,
    /// Bumped when the slot is emptied: older `overflow` entries are dead.
    generation: u32,
    /// The constraints of the last layout (with `state` Valid or Stale).
    lay_key: Key,
    lay_out: Output,
}

impl Slot {
    const EMPTY: Slot = Slot { more: 0, len: 0, flags: 0, state: State::None, generation: 0, lay_key: [0; 7], lay_out: Output::ZERO };
}

/// Layout results by node, see the module docs. `N` is the tree's node id.
pub struct LayoutCache<N> {
    slots: Vec<Slot>,
    /// The measured sizes of the nodes that have them (see `SLOTS`), each
    /// with the next of its node (1 + index; 0 ends the list), and the
    /// places free for reuse.
    more: Vec<(Entry, u32)>,
    free: Vec<u32>,
    /// Slots that hold something, for a cheap `clear`.
    used: Vec<u32>,
    overflow: HashMap<(u32, u32, Key), Output, FxBuild>,
    /// `overflow` may hold this many entries before its dead ones are
    /// taken out (see `trim`).
    overflow_limit: usize,
    /// Relayout boundaries found by `propagate`.
    pub(super) roots: Vec<N>,
    /// Nodes to check before the next layout (flag `CHECK`).
    pub(super) checks: Vec<N>,
    pub(super) counters: LayoutCounters,
    /// Checks are on (see `set_checks`).
    checking: bool,
    /// The space the root was given last (0 where it was not definite):
    /// what `Position::Fixed` nodes are placed against.
    viewport: Size<f32>,
    /// A fixed node was laid out since the cache was last empty: results
    /// below the root then depend on `viewport`.
    has_fixed: bool,
}

impl<N> Default for LayoutCache<N> {
    fn default() -> Self {
        LayoutCache { slots: Vec::new(), more: Vec::new(), free: Vec::new(), used: Vec::new(), overflow: HashMap::default(), overflow_limit: OVERFLOW_MIN, roots: Vec::new(), checks: Vec::new(), counters: LayoutCounters::default(), checking: true, viewport: Size { width: 0.0, height: 0.0 }, has_fixed: false }
    }
}

impl<N: Copy> LayoutCache<N> {
    /// About the bytes the cache holds (for memory reports).
    pub fn heap_bytes(&self) -> usize {
        fn vec_bytes<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        let overflow = self.overflow.capacity() * (size_of::<(u32, u32, Key)>() + size_of::<Output>() + 1);
        vec_bytes(&self.slots) + vec_bytes(&self.more) + vec_bytes(&self.free) + vec_bytes(&self.used) + overflow + vec_bytes(&self.roots) + vec_bytes(&self.checks)
    }

    /// Turn the checks off or on (on at the start). Off, a change drops
    /// the results of every node above it up to a relayout boundary, and
    /// [`LayoutCache::mark_content`] is [`LayoutCache::mark`]: for
    /// measuring what the checks save, and for finding a wrong layout.
    pub fn set_checks(&mut self, on: bool) {
        self.checking = on;
    }

    /// The work done with this cache so far.
    pub fn counters(&self) -> LayoutCounters {
        self.counters
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Forget everything: the next layout is a full one.
    pub fn clear(&mut self) {
        for i in self.used.drain(..) {
            self.slots[i as usize] = Slot::EMPTY;
        }
        self.more.clear();
        self.free.clear();
        self.overflow.clear();
        self.overflow_limit = OVERFLOW_MIN;
        self.roots.clear();
        self.checks.clear();
        self.has_fixed = false;
    }

    /// The root's space for this layout. Fixed nodes are placed against
    /// it: when some were laid out and the space is another one, nothing
    /// kept holds (no node says which fixed nodes are below it).
    pub(super) fn set_viewport(&mut self, viewport: Size<f32>) {
        if self.has_fixed && viewport != self.viewport {
            self.clear();
        }
        self.viewport = viewport;
    }

    /// The size of the window, for layouts that do not start at the root
    /// ([`crate::measure_node`]): boxes whose writing mode turns the axes
    /// wrap their lines at its height when nothing else gives the room.
    /// [`crate::compute_layout_cached`] and [`crate::compute_layout_sized`]
    /// set it themselves.
    pub fn set_window(&mut self, window: Size<f32>) {
        self.set_viewport(window);
    }

    /// The space a fixed node is placed against; notes that there is one.
    pub(super) fn fixed_viewport(&mut self) -> Size<f32> {
        self.has_fixed = true;
        self.viewport
    }

    /// Forget which layouts the tree has (the next layout writes them all
    /// again) but keep the measured sizes. For a cache that serves several
    /// layouts of parts of one unchanged tree.
    pub fn keep_measured(&mut self) {
        for &i in &self.used {
            let s = &mut self.slots[i as usize];
            s.state = State::None;
            s.flags &= !CHECK;
        }
        self.roots.clear();
        self.checks.clear();
    }

    fn slot(&mut self, i: usize) -> &mut Slot {
        if self.slots.len() <= i {
            self.slots.resize(i + 1, Slot::EMPTY);
        }
        let s = &mut self.slots[i];
        if s.flags & USED == 0 {
            s.flags |= USED;
            self.used.push(i as u32);
        }
        s
    }

    /// Drop every result of slot `i`. Only "was absolute" and "in use"
    /// are kept (a check that was waiting is off).
    fn empty(&mut self, i: usize) -> &mut Slot {
        let s = self.slot(i);
        s.len = 0;
        s.flags &= ABS | USED;
        s.state = State::None;
        s.generation = s.generation.wrapping_add(1);
        let mut next = std::mem::take(&mut s.more);
        while next != 0 {
            self.free.push(next - 1);
            next = self.more[next as usize - 1].1;
        }
        &mut self.slots[i]
    }

    /// The node with this index changed (its style, its content, its list
    /// of children), or is new: drop its results. Call this for every
    /// changed node first, then [`LayoutCache::propagate`] for each.
    pub fn mark(&mut self, index: usize) {
        self.empty(index);
    }

    /// Like [`LayoutCache::mark`], for a node whose style is the same as
    /// at the last layout: only what is inside it changed (what `measure`
    /// answers for it, its list of children). Its results are kept until
    /// the next layout, which works them out again and compares: when the
    /// node gives the same sizes as before, the change ends at the node
    /// (see the module docs). `node` is the node with this index.
    pub fn mark_content(&mut self, index: usize, node: N) {
        let checking = self.checking;
        let s = self.slot(index);
        if s.flags & CHECK != 0 {
            return;
        }
        if checking && matches!(s.state, State::Valid | State::Stale) && s.flags & (MANY | WALKED) == 0 {
            s.flags |= CHECK;
            self.checks.push(node);
        } else {
            self.empty(index);
        }
    }

    /// The node with this index was laid out without this cache (as the
    /// root of another layout, or under one): nothing kept about it holds.
    pub fn forget(&mut self, index: usize) {
        self.empty(index).flags &= USED;
    }

    /// Second step after [`LayoutCache::mark`]: drop the results that
    /// depend on `node` in the nodes above it, up to a relayout boundary
    /// or a node that is checked.
    pub fn propagate<T: LayoutTree<NodeId = N>>(&mut self, tree: &T, node: N) {
        // (a node that waits for its check: the walk starts there if its sizes changed)
        if self.slots.get(tree.index(node)).is_some_and(|s| s.flags & CHECK != 0) {
            return;
        }
        let checking = self.checking;
        let mut child = node;
        while let Some(parent) = tree.parent(child) {
            // (walked already in this round: so is everything above it; a
            // box with `display: contents` is never marked so)
            if self.slots.get(tree.index(parent)).is_some_and(|s| s.flags & WALKED != 0) {
                return;
            }
            // a box with `display: contents` keeps no results (its parent
            // lays out its children), but may be hidden with its subtree
            if crate::algo::lends(tree, parent) {
                self.show(tree.index(parent));
                self.empty(tree.index(parent));
                child = parent;
                continue;
            }
            // nor does a subgrid: its items size its parent's tracks, and
            // its parent lays it out
            if super::grid::is_subgrid(tree, parent) {
                self.empty(tree.index(parent));
                child = parent;
                continue;
            }
            let cs = tree.st(child);
            // An absolute child was and is out of the flow: it never sizes its
            // parent. (A parent that is a leaf for layout measures its
            // children itself, as content: then the flag is from another time.)
            let out_of_flow = self.slot(tree.index(child)).flags & ABS != 0
                && cs.position.out_of_flow()
                && cs.display != Display::None
                && !crate::algo::lends(tree, child)
                && tree.child_count(parent) > 0;
            let pi = tree.index(parent);
            let p = self.slot(pi);
            let has_inputs = matches!(p.state, State::Valid | State::Stale);
            if has_inputs && (out_of_flow || p.flags & CONTENT_SIZED == 0) {
                if p.state == State::Valid {
                    p.state = State::Stale;
                    self.roots.push(parent);
                }
                return;
            }
            if p.flags & (WALKED | CHECK) != 0 {
                return;
            }
            // The parent's sizes may come from the child. They are worked
            // out again before the layout: if they are the same, nothing
            // above the parent changes.
            if checking && has_inputs && p.flags & MANY == 0 {
                p.flags |= CHECK;
                self.checks.push(parent);
                return;
            }
            self.empty(pi).flags |= WALKED;
            child = parent;
        }
    }

    /// The results of a node that waits for its check, taken out of its
    /// slot (which is empty then). `None`: it does not wait (any more).
    pub(super) fn take_check(&mut self, i: usize) -> Option<Old> {
        let s = *self.slots.get(i)?;
        if s.flags & CHECK == 0 {
            return None;
        }
        let mut old = Old { measured: [([0; 7], Output::ZERO); SLOTS], len: 0, lay: (s.lay_key, s.lay_out), shape: s.flags & (LEAF | CONTENT), abs: s.flags & ABS != 0 };
        let mut next = s.more;
        while next != 0 && old.len < SLOTS {
            let (e, after) = self.more[next as usize - 1];
            old.measured[old.len] = e;
            old.len += 1;
            next = after;
        }
        self.empty(i);
        Some(old)
    }

    // ---- used by the algorithm ------------------------------------------

    pub(super) fn measured(&mut self, i: usize, key: &Key) -> Option<Output> {
        let s = self.slot(i);
        let (n, more, generation) = (s.len as usize, s.more, s.generation);
        let mut next = more;
        while next != 0 {
            let (e, after) = &self.more[next as usize - 1];
            if e.0 == *key {
                return Some(e.1);
            }
            next = *after;
        }
        if n < SLOTS {
            return None;
        }
        self.overflow.get(&(i as u32, generation, *key)).copied()
    }

    pub(super) fn set_measured(&mut self, i: usize, key: Key, out: Output, shape: u8) {
        self.counters.measured += 1;
        let s = self.slot(i);
        s.flags = s.flags & !(WALKED | LEAF | CONTENT) | shape;
        if !out.fixed {
            s.flags |= CONTENT_SIZED;
        }
        let n = s.len as usize;
        if n < SLOTS {
            s.len += 1;
            // (put first in the node's list)
            let item = ((key, out), s.more);
            let at = match self.free.pop() {
                Some(at) => {
                    self.more[at as usize] = item;
                    at
                }
                None => {
                    self.more.push(item);
                    self.more.len() as u32 - 1
                }
            };
            self.slots[i].more = at + 1;
        } else {
            s.flags |= MANY;
            let generation = s.generation;
            self.overflow.insert((i as u32, generation, key), out);
        }
    }

    /// The result of the last layout, if it is still right for `key`.
    pub(super) fn laid_out(&mut self, i: usize, key: &Key) -> Option<Output> {
        let s = self.slot(i);
        (s.state == State::Valid && s.lay_key == *key).then_some(s.lay_out)
    }

    /// Keep the result of a layout. `fixed`: the size was given by the
    /// constraints, the content had no say.
    pub(super) fn set_laid_out(&mut self, i: usize, key: Key, inp: Inputs, out: Output, fixed: bool, shape: u8) {
        self.counters.laid_out += 1;
        let s = self.slot(i);
        s.flags = s.flags & !(WALKED | ABS | LEAF | CONTENT) | shape;
        if !fixed {
            s.flags |= CONTENT_SIZED;
        }
        s.state = State::Valid;
        // (the key keeps the inputs: `inputs` gets them back)
        debug_assert!(key == super::cache::key(&inputs(&key)) && inp.mode == Mode::Layout);
        s.lay_key = key;
        s.lay_out = out;
    }

    pub(super) fn set_absolute(&mut self, i: usize) {
        self.slot(i).flags |= ABS;
    }

    /// Mark a node as hidden (zero layout). False if it already was: its
    /// subtree is hidden too and needs no visit.
    pub(super) fn hide(&mut self, i: usize) -> bool {
        if self.slot(i).state == State::Hidden {
            return false;
        }
        let s = self.empty(i);
        s.flags &= USED;
        s.state = State::Hidden;
        true
    }

    /// A `display: contents` node was laid out (its children as its
    /// parent's): a later `hide` must visit its subtree, and it is not out
    /// of the flow (its children were in it).
    pub(super) fn show(&mut self, i: usize) {
        let s = self.slot(i);
        s.flags &= !ABS;
        if s.state == State::Hidden {
            s.state = State::None;
        }
    }

    /// The constraints and result of a boundary waiting for its layout.
    pub(super) fn stale(&mut self, i: usize) -> Option<(Inputs, Output)> {
        let s = self.slot(i);
        if s.state != State::Stale {
            return None;
        }
        Some((inputs(&s.lay_key), s.lay_out))
    }

    /// Lay out a node with a kept layout again, with the same constraints
    /// (its content changed, not its size). False when it has no kept
    /// layout: then it is laid out from the root, or not at all.
    pub(super) fn restale(&mut self, i: usize) -> bool {
        let s = self.slot(i);
        if s.state != State::Valid {
            return false;
        }
        s.state = State::Stale;
        true
    }

    /// Take the dead entries out of `overflow` (the ones of slots that
    /// were emptied since) when it holds twice what was alive at the last
    /// time. So the map stays within twice its live entries, and the work
    /// is paid by the entries added since.
    pub(super) fn trim(&mut self) {
        if self.overflow.len() <= self.overflow_limit {
            return;
        }
        let slots = &self.slots;
        self.overflow.retain(|(i, generation, _), _| slots.get(*i as usize).is_some_and(|s| s.flags & MANY != 0 && s.generation == *generation));
        self.overflow_limit = (self.overflow.len() * 2).max(OVERFLOW_MIN);
        // (give back the room of a pile that is gone)
        if self.overflow.capacity() > self.overflow_limit * 4 {
            self.overflow.shrink_to(self.overflow_limit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node that is asked for more sizes than a slot's list holds, and
    /// that changes in every layout: the entries of its old results do not
    /// pile up in `overflow`, and the live ones stay.
    #[test]
    fn dead_overflow_entries_do_not_pile_up() {
        let mut cache: LayoutCache<usize> = LayoutCache::new();
        let key = |round: u32, n: u32| [round, n, 0, 0, 0, 0, 0];
        // (a node that never changes: its results must survive every trim)
        for n in 0..12 {
            cache.set_measured(7, key(u32::MAX, n), Output::ZERO, 0);
        }
        let mut most = 0;
        for round in 0..20_000 {
            cache.mark(3);
            for n in 0..12 {
                cache.set_measured(3, key(round, n), Output::ZERO, 0);
            }
            cache.trim();
            most = most.max(cache.overflow.len());
        }
        assert!(most <= 2 * OVERFLOW_MIN, "overflow held {most} entries");
        assert!(cache.heap_bytes() < 256 * 1024, "the cache holds {} bytes", cache.heap_bytes());
        for n in 0..12 {
            assert!(cache.measured(7, &key(u32::MAX, n)).is_some(), "a live result was dropped");
            assert!(cache.measured(3, &key(19_999, n)).is_some(), "a live result was dropped");
        }
        assert!(cache.measured(3, &key(19_998, 5)).is_none(), "an old result is still found");
    }
}
