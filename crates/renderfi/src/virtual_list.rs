//! Virtual lists: a `<repeat>` that builds only the rows near the view.
//!
//! [`Virtualizer`] is the math, with no nodes: where every row starts and
//! how long it is (one length for all rows, or lengths measured one by
//! one, kept in a Fenwick tree so that a lookup costs log n), and which
//! rows a stretch of the view holds. A widget with rows of its own (the
//! data grid) uses it too.
//!
//! The rest of this file puts it on a `<repeat>` with `item-size`,
//! `virtual` or `estimate-size`:
//!
//! - The repeat is as long as all its rows, so the scroll container
//!   around it scrolls as if every row were there. Only the rows in the
//!   view and `overscan` lines beyond it have nodes; they are placed with
//!   `position: absolute` at their offset.
//! - After each layout (`Ui::sync_virtual`) the built rows are measured
//!   (not with `item-size`), the window follows the scroll offset, and the
//!   scroll offset follows the row it showed when rows above it changed
//!   their length or came and went (scroll anchoring, `overflow-anchor`).
//! - Rows are keyed. A row that leaves the view is kept, out of the tree,
//!   with its nodes and their state (`keep-rows`), and comes back without
//!   a build. Its nodes always show the same row, so no binding ever
//!   changes and no state can show on another row.
//! - The row with the focus, the rows next to it, the header of the group
//!   at the top (`sticky-field`) and the row `Ui::scroll_to_index` goes to
//!   are always built.

use crate::data::{ListChange, Repeat};
use crate::scroll::{ScrollAlign, ScrollBehavior, ScrollOptions};
use crate::{Action, NodeId, Ui, Value, atoms};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

// ---- the math ---------------------------------------------------------------

/// The geometry of a long list of rows along one axis, without nodes.
///
/// Every row has a length: one length for all (`new`), or a length of
/// its own once [`Virtualizer::set_size`] gave it one (the others keep
/// the estimate). Rows are `gap` apart. Offsets are f64, so a list of
/// millions of rows stays exact to the pixel.
///
/// All lookups are O(1) while every row has the same length, and O(log n)
/// with lengths of their own. A splice costs O(n) once rows have lengths
/// of their own.
#[derive(Clone, Debug, Default)]
pub struct Virtualizer {
    count: usize,
    /// The length of a row that has none of its own.
    size: f32,
    gap: f32,
    /// Empty while every row is `size` long; else one length per row
    /// (NaN: `size`).
    sizes: Vec<f32>,
    /// Fenwick tree over `length + gap` of every row, 1-based; empty
    /// with `sizes`.
    tree: Vec<f64>,
}

fn sane(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

impl Virtualizer {
    /// `count` rows, each `size` long, `gap` apart.
    pub fn new(count: usize, size: f32, gap: f32) -> Virtualizer {
        Virtualizer { count, size: sane(size), gap: sane(gap), sizes: Vec::new(), tree: Vec::new() }
    }

    /// How many rows there are.
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// True while every row has the estimate's length.
    pub fn is_uniform(&self) -> bool {
        self.sizes.is_empty()
    }

    /// The length of a row that has none of its own.
    pub fn estimate(&self) -> f32 {
        self.size
    }

    pub fn gap(&self) -> f32 {
        self.gap
    }

    /// A new length for the rows that have none of their own.
    pub fn set_estimate(&mut self, size: f32) {
        let size = sane(size);
        if size != self.size {
            self.size = size;
            self.rebuild();
        }
    }

    pub fn set_gap(&mut self, gap: f32) {
        let gap = sane(gap);
        if gap != self.gap {
            self.gap = gap;
            self.rebuild();
        }
    }

    /// A new number of rows: rows added at the end have no length of their own.
    pub fn set_len(&mut self, count: usize) {
        if count == self.count {
            return;
        }
        self.count = count;
        if !self.sizes.is_empty() {
            self.sizes.resize(count, f32::NAN);
            self.rebuild();
        }
    }

    /// Take out `remove` rows at `index` and put in rows with these
    /// lengths (None: the estimate).
    pub fn splice(&mut self, index: usize, remove: usize, insert: impl IntoIterator<Item = Option<f32>>) {
        let index = index.min(self.count);
        let end = index.saturating_add(remove).min(self.count);
        let new: Vec<f32> = insert.into_iter().map(|s| s.map_or(f32::NAN, sane)).collect();
        if self.sizes.is_empty() && new.iter().all(|s| s.is_nan()) {
            self.count = self.count - (end - index) + new.len();
            return;
        }
        self.materialize();
        self.sizes.splice(index..end, new);
        self.count = self.sizes.len();
        self.rebuild();
    }

    /// The length of row `i` (the estimate past the end).
    pub fn size(&self, i: usize) -> f32 {
        match self.sizes.get(i) {
            Some(s) if !s.is_nan() => *s,
            _ => self.size,
        }
    }

    /// Give row `i` a length of its own (None: the estimate again).
    /// Returns true when its length changed.
    pub fn set_size(&mut self, i: usize, size: Option<f32>) -> bool {
        if i >= self.count {
            return false;
        }
        let new = size.map_or(f32::NAN, sane);
        let old = self.size(i);
        let now = if new.is_nan() { self.size } else { new };
        if self.sizes.is_empty() {
            if new.is_nan() || new == self.size {
                return false;
            }
            self.materialize();
        }
        self.sizes[i] = new;
        if old == now {
            return false;
        }
        // (point update of the tree)
        let d = now as f64 - old as f64;
        let mut k = i + 1;
        while k <= self.count {
            self.tree[k] += d;
            k += k.isolate_lowest_one();
        }
        true
    }

    fn materialize(&mut self) {
        if self.sizes.is_empty() {
            self.sizes = vec![f32::NAN; self.count];
            self.rebuild();
        }
    }

    /// Build the tree again (O(n)).
    fn rebuild(&mut self) {
        if self.sizes.is_empty() {
            self.tree.clear();
            return;
        }
        let n = self.sizes.len();
        self.tree.clear();
        self.tree.reserve(n + 1);
        self.tree.push(0.0);
        let (size, gap) = (self.size, self.gap as f64);
        self.tree.extend(self.sizes.iter().map(|&s| if s.is_nan() { size } else { s } as f64 + gap));
        for i in 1..=n {
            let j = i + i.isolate_lowest_one();
            if j <= n {
                let v = self.tree[i];
                self.tree[j] += v;
            }
        }
    }

    /// Where row `i` starts (`i` = the row count: past the last gap).
    pub fn start(&self, i: usize) -> f64 {
        let i = i.min(self.count);
        if self.sizes.is_empty() {
            return i as f64 * (self.size as f64 + self.gap as f64);
        }
        let (mut k, mut sum) = (i, 0.0);
        while k > 0 {
            sum += self.tree[k];
            k &= k - 1;
        }
        sum
    }

    /// Where row `i` ends.
    pub fn end(&self, i: usize) -> f64 {
        self.start(i) + self.size(i) as f64
    }

    /// The length of all rows with the gaps between them.
    pub fn total(&self) -> f64 {
        if self.count == 0 { 0.0 } else { self.start(self.count) - self.gap as f64 }
    }

    /// The row at `offset` (with the gap after it): 0 before the first,
    /// the last one past the end.
    pub fn index_at(&self, offset: f64) -> usize {
        if self.count == 0 || offset.is_nan() || offset <= 0.0 {
            return 0;
        }
        if self.sizes.is_empty() {
            let step = self.size as f64 + self.gap as f64;
            if step <= 0.0 {
                return 0;
            }
            return ((offset / step) as usize).min(self.count - 1);
        }
        // the most rows whose sum is <= offset (binary lifting)
        let n = self.count;
        let (mut pos, mut rest) = (0usize, offset);
        let mut step = 1usize << (usize::BITS - 1 - n.leading_zeros());
        while step > 0 {
            if pos + step <= n && self.tree[pos + step] <= rest {
                pos += step;
                rest -= self.tree[pos];
            }
            step >>= 1;
        }
        pos.min(n - 1)
    }

    /// The rows `[first, last)` that something from `from` to `to` overlaps.
    pub fn range(&self, from: f64, to: f64) -> (usize, usize) {
        if self.count == 0 || to.is_nan() || from.is_nan() {
            return (0, 0);
        }
        let first = self.index_at(from);
        let l = self.index_at(to);
        let last = if self.start(l) < to { l + 1 } else { l };
        (first, last.min(self.count).max(first))
    }

    /// Bytes on the heap.
    pub fn heap_bytes(&self) -> usize {
        self.sizes.capacity() * 4 + self.tree.capacity() * 8
    }
}

// ---- the public facts ---------------------------------------------------------

/// What a virtual repeat shows after the last update ([`Ui::virtual_range`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VirtualRange {
    /// All rows of the list.
    pub count: usize,
    /// The rows in view: `[first, last)`.
    pub first: usize,
    pub last: usize,
    /// The rows that have nodes: the view and the overscan, `[built_first, built_last)`.
    /// Rows outside it may have nodes too: the one with the focus, a sticky header.
    pub built_first: usize,
    pub built_last: usize,
    /// How far the view is scrolled into the list along its axis.
    pub offset: f32,
    /// The length of all rows: measured rows with their length, the others with the estimate.
    pub total_size: f32,
}

/// How [`Ui::scroll_to_index`] shows a row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollToIndex {
    /// Where the row goes in the view. `Nearest`: move as little as possible.
    pub align: ScrollAlign,
    pub behavior: ScrollBehavior,
    /// Give the focus to the first node of the row that can take it, once
    /// the row is built and the view rests.
    pub focus: bool,
}

// ---- the state of one virtual repeat --------------------------------------------

/// What a virtual repeat reads from its properties.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Config {
    /// `item-size`: every row this long, nothing is measured.
    fixed: f32,
    /// `estimate-size` (0: from the first measured row).
    estimate: f32,
    /// `axis: x`
    x: bool,
    lanes: usize,
    lane_size: f32,
    overscan: usize,
    keep: i64,
    stick: bool,
    threshold: usize,
}

/// Where a built row was put last.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    index: usize,
    count: usize,
    main: f32,
    cross: f32,
    width: f32,
    header: bool,
}

/// A row that `scroll_to_index` goes to.
#[derive(Clone, Debug)]
struct Goal {
    key: String,
    index: usize,
    align: ScrollAlign,
    behavior: ScrollBehavior,
    focus: bool,
    /// The scroll offset asked for last.
    asked: Option<f32>,
    tries: u8,
}

/// The state of a virtual repeat.
pub(crate) struct Virt {
    /// The lines (a line holds `lanes` rows).
    lines: Virtualizer,
    lanes: usize,
    /// Measured lengths of rows, by key.
    measured: HashMap<String, f32>,
    /// The estimate is known (given, or from the first measured row).
    estimated: bool,
    /// Rows `[first, last)` the view and the overscan want.
    window: (usize, usize),
    /// The rows in view.
    seen: (usize, usize),
    placed: HashMap<String, Placed>,
    /// Rows out of the tree, kept with their nodes; the oldest first.
    kept: VecDeque<(String, Vec<NodeId>)>,
    /// The indexes of the header rows (`sticky-field`), in order.
    headers: Vec<usize>,
    sticky: Option<Arc<str>>,
    /// The first row in view before the list changed: its key, its index
    /// then and where it started (scroll anchoring follows it).
    anchor: Option<(String, usize, f64)>,
    /// The view is at the end (stick-to-end follows it).
    at_end: bool,
    /// The scroll offset along the axis at the last sync.
    last_scroll: f32,
    goal: Option<Goal>,
    focus_row: Option<usize>,
    focus_seen: Option<NodeId>,
    /// Where the view is: its start in the list and its length; and the
    /// list's width across.
    view: Option<(f64, f64)>,
    cross: f32,
    total: f32,
    sent_range: Option<(usize, usize)>,
    sent_end: Option<usize>,
    sent_start: Option<String>,
}

impl Virt {
    fn new(cfg: &Config) -> Virt {
        let size = if cfg.fixed > 0.0 { cfg.fixed } else if cfg.estimate > 0.0 { cfg.estimate } else { DEFAULT_ESTIMATE };
        Virt {
            lines: Virtualizer::new(0, size, 0.0),
            lanes: cfg.lanes.max(1),
            measured: HashMap::new(),
            estimated: cfg.fixed > 0.0 || cfg.estimate > 0.0,
            window: (0, 0),
            seen: (0, 0),
            placed: HashMap::new(),
            kept: VecDeque::new(),
            headers: Vec::new(),
            sticky: None,
            anchor: None,
            at_end: cfg.stick,
            last_scroll: 0.0,
            goal: None,
            focus_row: None,
            focus_seen: None,
            view: None,
            cross: 0.0,
            total: -1.0,
            sent_range: None,
            sent_end: None,
            sent_start: None,
        }
    }

    /// The nodes of the rows kept out of the tree.
    pub(crate) fn into_kept(self) -> impl Iterator<Item = NodeId> {
        self.kept.into_iter().flat_map(|(_, nodes)| nodes)
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.lines.heap_bytes() + self.measured.capacity() * 40 + self.placed.capacity() * 64 + self.headers.capacity() * 8
    }
}

/// The length a row counts as before anything was measured.
const DEFAULT_ESTIMATE: f32 = 40.0;
/// The most updates in a row that the measuring may ask for.
const MAX_PASSES: u8 = 12;
/// Rows built before the first layout, when the view is not known.
const FIRST_LINES: usize = 32;

/// The index of `key` in `keys`: at `guess`, near it, or anywhere.
fn find_index(keys: &[String], key: &str, guess: usize) -> Option<usize> {
    if keys.get(guess).is_some_and(|k| k == key) {
        return Some(guess);
    }
    let lo = guess.saturating_sub(64);
    let hi = (guess + 64).min(keys.len());
    if lo < hi
        && let Some(i) = keys[lo..hi].iter().position(|k| k == key)
    {
        return Some(lo + i);
    }
    keys.iter().position(|k| k == key)
}

impl Ui {
    /// The settings of a virtual repeat; None when the repeat is not virtual.
    pub(crate) fn virt_config(&self, node: NodeId) -> Option<Config> {
        if !cfg!(feature = "virtual-lists") {
            return None; // (a repeat builds every row; the code below is left out)
        }
        let f = |p| self.ctx.get(node, p).ok().and_then(|v| v.as_f32()).filter(|v| v.is_finite()).unwrap_or(0.0);
        let i = |p, d: i64| match self.ctx.get(node, p) {
            Ok(Value::Int(i)) => i,
            Ok(v) => v.as_f32().map_or(d, |f| f as i64),
            Err(_) => d,
        };
        let fixed = f(atoms::ITEM_SIZE).max(0.0);
        let estimate = f(atoms::ESTIMATE_SIZE).max(0.0);
        let on = self.ctx.get(node, atoms::VIRTUAL).is_ok_and(|v| v == Value::Bool(true));
        if fixed <= 0.0 && estimate <= 0.0 && !on {
            return None;
        }
        Some(Config {
            // (a length below a hundredth of a pixel would make millions of rows)
            fixed: if fixed > 0.0 { fixed.max(0.01) } else { 0.0 },
            estimate: if estimate > 0.0 { estimate.max(0.01) } else { 0.0 },
            x: self.ctx.get(node, atoms::AXIS).is_ok_and(|v| v == Value::Atom(atoms::X)),
            lanes: i(atoms::LANES, 1).clamp(1, 1000) as usize,
            lane_size: f(atoms::LANE_SIZE).max(0.0),
            overscan: i(atoms::OVERSCAN, 4).clamp(0, 1000) as usize,
            keep: i(atoms::KEEP_ROWS, -1),
            stick: self.ctx.get(node, atoms::STICK_TO_END).is_ok_and(|v| v == Value::Bool(true)),
            threshold: i(atoms::THRESHOLD, 5).clamp(0, 1 << 20) as usize,
        })
    }

    fn virt_string(&self, node: NodeId, prop: crate::Atom) -> Option<Arc<str>> {
        match self.ctx.get(node, prop) {
            Ok(Value::String(s)) if !s.is_empty() => Some(s),
            _ => None,
        }
    }

    /// A list changed or a repeat is new: bring the virtual repeat `r` up
    /// to date. `changes`: the splices and moves since the last time, in
    /// order; None: anything may have changed (the rows are matched by key).
    pub(crate) fn virt_follow(&mut self, path: &str, r: &mut Repeat, cfg: Config, changes: Option<&[ListChange]>) {
        let mut v = r.virt.take().unwrap_or_else(|| Box::new(Virt::new(&cfg)));
        if v.anchor.is_none() && v.view.is_some() {
            // (the keys are new already; the built rows know their old places)
            v.anchor = self.virt_anchor(path, r.node, &v, &cfg, true);
        }
        let sticky = self.virt_string(r.node, atoms::STICKY_FIELD);
        let lines_of = |n: usize, lanes: usize| n.div_ceil(lanes);
        match changes {
            Some(changes) if v.lanes == 1 && sticky == v.sticky => {
                for c in changes {
                    match c {
                        ListChange::Splice { index, removed, gone, added } => {
                            for k in gone {
                                v.measured.remove(k);
                                self.virt_forget(r, &mut v, k);
                            }
                            let sizes: Vec<Option<f32>> = added.iter().map(|k| v.measured.get(k).copied()).collect();
                            v.lines.splice(*index, *removed, sizes);
                            if let Some(field) = &v.sticky {
                                let shift = added.len() as isize - *removed as isize;
                                let end = index + removed;
                                v.headers.retain(|&h| h < *index || h >= end);
                                for h in v.headers.iter_mut().filter(|h| **h >= end) {
                                    *h = (*h as isize + shift) as usize;
                                }
                                let field = field.clone();
                                for (j, k) in added.iter().enumerate() {
                                    if self.virt_is_header(path, k, &field) {
                                        v.headers.push(index + j);
                                    }
                                }
                                v.headers.sort_unstable();
                            }
                        }
                        ListChange::Move { from, to, key } => {
                            let s = v.measured.get(key).copied();
                            v.lines.splice(*from, 1, []);
                            v.lines.splice(*to, 0, [s]);
                            if v.sticky.is_some() {
                                v.headers.clear();
                                v.sticky = None; // rebuilt below
                            }
                        }
                    }
                }
                if sticky.is_some() && v.sticky.is_none() {
                    v.sticky = sticky;
                    self.virt_headers(path, &mut v);
                }
                let count = self.list_keys(path).len();
                if v.lines.len() != count {
                    // (should not happen; be safe)
                    self.virt_rebuild(path, r, &mut v);
                }
            }
            _ => {
                v.sticky = sticky;
                self.virt_rebuild(path, r, &mut v);
            }
        }
        let count = self.list_keys(path).len();
        debug_assert_eq!(v.lines.len(), lines_of(count, v.lanes));
        if v.view.is_none() {
            // not laid out yet: a first guess of the window
            let lanes = v.lanes;
            let n = (FIRST_LINES * lanes).min(count);
            v.window = if v.at_end && cfg.stick { (count - n, count) } else { (0, n) };
        } else {
            v.window = (v.window.0.min(count), v.window.1.min(count));
        }
        self.virt_place(path, r, &mut v, &cfg);
        r.virt = Some(v);
    }

    /// The first row in view now: its key, index and start. `old`: the
    /// list changed after the rows were placed, so the key comes from the
    /// built rows.
    fn virt_anchor(&self, path: &str, node: NodeId, v: &Virt, cfg: &Config, old: bool) -> Option<(String, usize, f64)> {
        let (_, rel, _, _, scroll, _) = self.virt_view(node, cfg.x)?;
        // (at the start of its scroll range a box has no anchor: rows put
        // in above the view show, as in CSS Scroll Anchoring 2.1, step 2.
        // A list that sticks to its end (a chat) keeps what it shows when
        // older rows come in at its start: that is what it is for.)
        if scroll <= 0.0 && !cfg.stick {
            return None;
        }
        let line = v.lines.index_at(rel.max(0.0));
        let i = line * v.lanes;
        let key = if old { v.placed.iter().find(|(_, p)| p.index == i).map(|(k, _)| k)? } else { self.list_keys(path).get(i)? };
        Some((key.clone(), i, v.lines.start(line)))
    }

    /// The row `key` left the list: its nodes go (kept rows too).
    fn virt_forget(&mut self, r: &mut Repeat, v: &mut Virt, key: &str) {
        v.placed.remove(key);
        if let Some(i) = v.kept.iter().position(|(k, _)| k == key)
            && let Some((_, nodes)) = v.kept.remove(i)
        {
            for n in nodes {
                let _ = self.ctx.destroy(n);
            }
        }
        for n in r.rows.remove(key).unwrap_or_default() {
            let _ = self.ctx.destroy(n);
        }
    }

    fn virt_is_header(&self, path: &str, key: &str, field: &str) -> bool {
        let mut name = String::with_capacity(path.len() + key.len() + field.len() + 2);
        name.push_str(path);
        name.push('.');
        name.push_str(key);
        name.push('.');
        name.push_str(field);
        self.data(&name).is_some_and(crate::expr::truthy)
    }

    fn virt_headers(&self, path: &str, v: &mut Virt) {
        v.headers.clear();
        let Some(field) = v.sticky.clone() else { return };
        for (i, k) in self.list_keys(path).iter().enumerate() {
            if self.virt_is_header(path, k, &field) {
                v.headers.push(i);
            }
        }
    }

    /// The lengths of all lines again from the keys (O(n)); rows that are
    /// gone lose their nodes and their measures.
    fn virt_rebuild(&mut self, path: &str, r: &mut Repeat, v: &mut Virt) {
        let keys = self.list_keys(path);
        let count = keys.len();
        let lanes = v.lanes.max(1);
        let nlines = count.div_ceil(lanes);
        // rows that are gone: their nodes, measures and places
        if !v.measured.is_empty() || !v.kept.is_empty() || !r.rows.is_empty() {
            let live: HashSet<&str> = keys.iter().map(String::as_str).collect();
            let gone_rows: Vec<String> = r.rows.keys().filter(|k| !live.contains(k.as_str())).cloned().collect();
            let gone_kept: Vec<String> = v.kept.iter().filter(|(k, _)| !live.contains(k.as_str())).map(|(k, _)| k.clone()).collect();
            v.measured.retain(|k, _| live.contains(k.as_str()));
            v.placed.retain(|k, _| live.contains(k.as_str()));
            for k in gone_rows.iter().chain(&gone_kept) {
                self.virt_forget(r, v, k);
            }
        }
        let keys = self.list_keys(path);
        let mut lines = Virtualizer::new(nlines, v.lines.estimate(), v.lines.gap());
        if !v.measured.is_empty() {
            let sizes = (0..nlines).map(|l| {
                let items = &keys[l * lanes..((l + 1) * lanes).min(count)];
                items.iter().filter_map(|k| v.measured.get(k).copied()).reduce(f32::max)
            });
            lines.splice(0, nlines, sizes);
        }
        v.lines = lines;
        self.virt_headers(path, v);
    }

    /// The scroll container of a virtual repeat and its view: (container,
    /// the start of the view in the list, the view's length, the list's
    /// width across, the scroll offset along the axis, its largest value).
    fn virt_view(&self, node: NodeId, x: bool) -> Option<(Option<NodeId>, f64, f64, f32, f32, f32)> {
        let rl = self.frame.layout(node)?;
        let (start, cross) = if x { (rl.rect.x, rl.rect.height) } else { (rl.rect.y, rl.rect.width) };
        let mut cur = self.ctx.node(node).and_then(|n| n.parent);
        while let Some(c) = cur {
            if let Some(l) = self.frame.layout(c)
                && l.style.layout.overflow == rf_layout::Overflow::Scroll
            {
                let (sx, sy) = self.scroll_offset(c);
                let (mx, my) = self.frame.max_scroll(c);
                let (s, len, max) = if x { (sx, l.rect.width, mx) } else { (sy, l.rect.height, my) };
                // (past an edge while a rubber band is pulled)
                let s = if s.is_finite() { s } else { 0.0 };
                let view_start = (if x { l.rect.x } else { l.rect.y }) + s.max(0.0);
                return Some((Some(c), (view_start - start) as f64, len as f64, cross, s, max));
            }
            cur = self.ctx.node(c).and_then(|n| n.parent);
        }
        // no scroll container: the window
        let len = if x { self.viewport.0 } else { self.viewport.1 };
        Some((None, (-start).max(0.0) as f64, len as f64, cross, 0.0, 0.0))
    }

    /// Move the scroll offset of `container` along the axis by `d`, with
    /// what moves it (scroll anchoring).
    fn virt_shift(&mut self, container: NodeId, x: bool, d: f32) {
        if x { self.scroll_shift(container, d, 0.0) } else { self.scroll_shift(container, 0.0, d) }
    }

    /// After layout: measure the built rows, follow the scroll offset, keep
    /// the anchor, stick to the end, go to a row, send the events. Returns
    /// true when rows were built, removed, moved or measured: the caller
    /// updates again.
    pub(crate) fn sync_virtual(&mut self, relayout: bool) -> bool {
        if !cfg!(feature = "virtual-lists") || !self.data.has_virtual || self.data.virtual_passes >= MAX_PASSES {
            return false;
        }
        let paths: Vec<String> = self.data.repeats.iter().filter(|(_, rs)| rs.iter().any(|r| r.virt.is_some())).map(|(p, _)| p.clone()).collect();
        let mut changed = false;
        for path in paths {
            let Some(mut repeats) = self.data.repeats.remove(&path) else { continue };
            self.drop_dead_repeats(&mut repeats);
            for r in repeats.iter_mut() {
                if r.virt.is_none() {
                    continue;
                }
                let Some(cfg) = self.virt_config(r.node) else { continue };
                changed |= self.virt_frame(&path, r, cfg, relayout);
            }
            self.put_repeats(&path, repeats);
        }
        if changed {
            self.data.virtual_passes += 1;
        }
        changed
    }

    /// One virtual repeat after layout (see `sync_virtual`).
    fn virt_frame(&mut self, path: &str, r: &mut Repeat, cfg: Config, relayout: bool) -> bool {
        let Some(mut v) = r.virt.take() else { return false };
        let Some((container, mut rel, len, cross, scroll, max)) = self.virt_view(r.node, cfg.x) else {
            r.virt = Some(v);
            return false;
        };
        let mut moved = false;
        let first_view = v.view.is_none();
        // the row in view now (or before the list changed): it stays in
        // place while rows above it change (scroll anchoring)
        let anchor = if first_view { None } else { v.anchor.take().or_else(|| self.virt_anchor(path, r.node, &v, &cfg, false)) };
        // lanes and gaps
        let gap = self.frame.layout(r.node).map_or((0.0, 0.0), |l| {
            let g = l.style.layout.gap;
            if cfg.x { (g.width, g.height) } else { (g.height, g.width) }
        });
        let lanes = if cfg.lane_size > 0.0 { (((cross + gap.1) / (cfg.lane_size + gap.1)).floor() as usize).max(1) } else { cfg.lanes };
        if lanes != v.lanes {
            v.lanes = lanes;
            self.virt_rebuild(path, r, &mut v);
            moved = true;
        }
        if v.lines.gap() != gap.0 {
            v.lines.set_gap(gap.0);
            moved = true;
        }
        if cross != v.cross {
            v.cross = cross;
            moved |= lanes > 1;
        }
        let keys_len = self.list_keys(path).len();
        // 1. measure the built rows
        if relayout && cfg.fixed <= 0.0 {
            moved |= self.virt_measure(path, r, &mut v, &cfg);
        } else if cfg.fixed > 0.0 && v.lines.estimate() != cfg.fixed {
            v.lines.set_estimate(cfg.fixed);
            moved = true;
        }
        // 2. the scroll offset: anchor, end, clamp
        let anchoring = container.is_some_and(|c| !matches!(self.cascaded(c, atoms::OVERFLOW_ANCHOR), Ok(Value::Atom(atoms::NONE))));
        let user_moved = (scroll - v.last_scroll).abs() > 0.5;
        if user_moved || first_view {
            v.at_end = if first_view && cfg.stick { true } else { scroll >= max - 1.0 };
        }
        if let Some(c) = container {
            if cfg.stick && v.at_end {
                if (max - scroll).abs() > 0.5 && !self.scroll_moving(c) {
                    self.virt_set_scroll(c, cfg.x, max);
                    rel += (max - scroll.max(0.0)) as f64;
                }
            } else if anchoring
                && let Some((key, guess, old)) = anchor
            {
                let keys = self.list_keys(path);
                if let Some(i) = find_index(keys, &key, guess) {
                    let d = (v.lines.start(i / v.lanes) - old) as f32;
                    if d.abs() > 0.01 {
                        self.virt_shift(c, cfg.x, d);
                        rel += d as f64;
                        // (a row being gone to moved with the content)
                        if let Some(a) = v.goal.as_mut().and_then(|g| g.asked.as_mut()) {
                            *a += d;
                        }
                    }
                }
            }
            // a list that got shorter: the offset comes back to the content
            let now = self.virt_scroll(c, cfg.x);
            if now > max + 0.5 && !self.scroll_moving(c) && !moved && max > 0.0 {
                self.virt_set_scroll(c, cfg.x, max);
                rel -= (now - max) as f64;
            }
        }
        let rel = rel.max(0.0);
        v.view = Some((rel, len));
        // 3. the focus: its row stays built, and comes into view when it is new
        let focused = self.input.focused;
        v.focus_row = None;
        if let Some(f) = focused
            && let Some(key) = self.virt_row_of(r, f)
        {
            let keys = self.list_keys(path);
            let guess = v.placed.get(&key).map_or(0, |p| p.index);
            if let Some(i) = find_index(keys, &key, guess) {
                v.focus_row = Some(i);
                if v.focus_seen != focused && v.goal.is_none() {
                    let (s, e) = (v.lines.start(i / v.lanes), v.lines.end(i / v.lanes));
                    if s < rel || e > rel + len {
                        v.goal = Some(Goal { key, index: i, align: ScrollAlign::Nearest, behavior: ScrollBehavior::Auto, focus: false, asked: None, tries: 0 });
                    }
                }
            }
        }
        v.focus_seen = focused;
        // 4. a row to go to
        if let Some(c) = container {
            moved |= self.virt_goal(path, r, &mut v, c, &cfg, rel, len);
        }
        // 5. the window
        let count = keys_len;
        let (fl, ll) = v.lines.range(rel, rel + len);
        let lanes = v.lanes;
        v.seen = ((fl * lanes).min(count), (ll * lanes).min(count));
        let a = (fl.saturating_sub(cfg.overscan) * lanes).min(count);
        let b = (ll.saturating_add(cfg.overscan).saturating_mul(lanes)).min(count);
        let window = (a, b);
        let sticky_moves = !v.headers.is_empty();
        if window != v.window || moved || sticky_moves || v.total != v.lines.total() as f32 {
            v.window = window;
            if self.virt_place(path, r, &mut v, &cfg) {
                moved = true;
            }
        }
        // 6. what the next frame compares with
        v.last_scroll = container.map_or(0.0, |c| self.virt_scroll(c, cfg.x));
        // 7. events
        self.virt_events(path, r.node, &mut v, &cfg);
        r.virt = Some(v);
        moved
    }

    /// The scroll offset of `c` along the axis.
    fn virt_scroll(&self, c: NodeId, x: bool) -> f32 {
        let (sx, sy) = self.scroll_offset(c);
        if x { sx } else { sy }
    }

    fn virt_set_scroll(&mut self, c: NodeId, x: bool, to: f32) {
        let (sx, sy) = self.scroll_offset(c);
        let to = to.max(0.0);
        if x { self.scroll_hold(c, (to, sy)) } else { self.scroll_hold(c, (sx, to)) }
    }

    /// The key of the row of `r` that `node` is in.
    fn virt_row_of(&self, r: &Repeat, node: NodeId) -> Option<String> {
        let mut cur = node;
        loop {
            let parent = self.ctx.node(cur)?.parent?;
            if parent == r.node {
                break;
            }
            cur = parent;
        }
        r.rows.iter().find(|(_, ns)| ns.contains(&cur)).map(|(k, _)| k.clone())
    }

    /// Measure the built rows. True when a line got another length.
    fn virt_measure(&mut self, path: &str, r: &Repeat, v: &mut Virt, cfg: &Config) -> bool {
        let mut touched: Vec<usize> = Vec::new();
        for (key, nodes) in &r.rows {
            let Some(p) = v.placed.get(key) else { continue };
            let mut size: Option<f32> = None;
            for &n in nodes {
                if let Some(l) = self.frame.layout(n)
                    && l.style.layout.display != rf_layout::Display::None
                {
                    let s = if cfg.x { l.rect.width } else { l.rect.height };
                    size = Some(size.map_or(s, |m: f32| m.max(s)));
                }
            }
            let Some(size) = size.filter(|s| s.is_finite()) else { continue };
            let old = v.measured.insert(key.clone(), size);
            if old.is_none_or(|o| (o - size).abs() > 0.25) {
                touched.push(p.index / v.lanes);
            }
            if !v.estimated {
                // no estimate was given: the first row measured is one
                v.estimated = true;
                if size > 0.0 {
                    v.lines.set_estimate(size);
                }
            }
        }
        if touched.is_empty() {
            return false;
        }
        touched.sort_unstable();
        touched.dedup();
        let keys = self.list_keys(path);
        let lanes = v.lanes;
        let mut any = false;
        for line in touched {
            let items = &keys[(line * lanes).min(keys.len())..((line + 1) * lanes).min(keys.len())];
            let size = items.iter().filter_map(|k| v.measured.get(k).copied()).reduce(f32::max);
            any |= v.lines.set_size(line, size);
        }
        any
    }

    /// Follow a `scroll_to_index`: ask for the offset of the row, again
    /// while measured rows move it; give the focus at the end.
    #[allow(clippy::too_many_arguments)]
    fn virt_goal(&mut self, path: &str, r: &Repeat, v: &mut Virt, c: NodeId, cfg: &Config, rel: f64, len: f64) -> bool {
        let Some(mut g) = v.goal.take() else { return false };
        let keys = self.list_keys(path);
        let Some(i) = find_index(keys, &g.key, g.index) else { return false };
        g.index = i;
        let line = i / v.lanes;
        let (s, e) = (v.lines.start(line), v.lines.end(line));
        // the offset of the list in the container's content
        let scroll = self.virt_scroll(c, cfg.x) as f64;
        let base = scroll.max(0.0) - rel;
        let to = match g.align {
            ScrollAlign::Start => Some(s),
            ScrollAlign::End => Some(e - len),
            ScrollAlign::Center => Some((s + e - len) / 2.0),
            ScrollAlign::Nearest => {
                if s < rel {
                    Some(s)
                } else if e > rel + len {
                    Some((e - len).min(s))
                } else {
                    None
                }
            }
        };
        let to = to.map(|t| (base + t).max(0.0) as f32);
        let moving = self.scroll_moving(c);
        // a glide on the way: it comes to rest where the row is now
        if moving
            && let (Some(to), Some(a)) = (to, g.asked)
            && (a - to).abs() > 0.5
            && self.scroll_retarget(c, cfg.x, to)
        {
            g.asked = Some(to);
        }
        let mut asked = false;
        // (while it glides, the target moves with the content; it is
        // checked again when the glide rests)
        if let Some(to) = to
            && (g.asked.is_none() || !moving)
            && g.asked.is_none_or(|a| (a - to).abs() > 0.5)
            && g.tries < 16
        {
            let opts = if cfg.x { ScrollOptions { x: Some(to), y: None, behavior: g.behavior } } else { ScrollOptions { x: None, y: Some(to), behavior: g.behavior } };
            // (the container's content may not be as long yet: the offset is set as it is)
            let (mx, my) = self.frame.max_scroll(c);
            let max = if cfg.x { mx } else { my };
            if to > max + 0.5 {
                self.virt_set_scroll(c, cfg.x, to);
            } else {
                self.scroll_to(c, opts);
            }
            g.asked = Some(to);
            g.tries += 1;
            asked = true;
        }
        if asked || moving {
            v.goal = Some(g);
            return asked;
        }
        // at rest where it should be: the focus, then done
        if g.focus {
            let built = r.rows.get(&g.key).is_some_and(|ns| ns.iter().all(|&n| self.frame.layout(n).is_some()));
            if !built {
                v.goal = Some(g);
                return false;
            }
            let roots = r.rows.get(&g.key).cloned().unwrap_or_default();
            if let Some(f) = roots.iter().find_map(|&n| self.first_focusable(n)) {
                self.focus(Some(f));
                v.focus_seen = Some(f);
                v.focus_row = Some(i);
                return true; // (styled with :focus in the next pass)
            }
        }
        false
    }

    /// The first node at or below `node` that Tab stops at.
    fn first_focusable(&self, node: NodeId) -> Option<NodeId> {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            if self.can_focus(n) {
                return Some(n);
            }
            if let Some(x) = self.ctx.node(n) {
                stack.extend(x.children.iter().rev());
            }
        }
        None
    }

    /// Build, keep, remove and place the rows the window and the pins want.
    /// True when a row was built, came back, left, or moved.
    fn virt_place(&mut self, path: &str, r: &mut Repeat, v: &mut Virt, cfg: &Config) -> bool {
        let count = self.list_keys(path).len();
        let lanes = v.lanes.max(1);
        let (a, b) = (v.window.0.min(count), v.window.1.min(count));
        // the rows wanted: the window and the pins
        let mut want: Vec<usize> = (a..b).collect();
        let mut pin = |i: usize| {
            if i < count && !(a..b).contains(&i) {
                want.push(i);
            }
        };
        if let Some(f) = v.focus_row {
            pin(f);
            pin(f + 1);
            if f > 0 {
                pin(f - 1);
            }
        }
        if let Some(g) = &v.goal {
            pin(g.index);
        }
        // the header of the group at the top of the view
        let top = v.view.map_or(0.0, |(rel, _)| rel);
        let first_seen = v.lines.index_at(top) * lanes;
        let header = match v.headers.partition_point(|&h| h <= first_seen) {
            0 => None,
            n => Some(n - 1),
        };
        if let Some(h) = header {
            pin(v.headers[h]);
        }
        want.sort_unstable();
        want.dedup();
        let keys: Vec<String> = want.iter().map(|&i| self.list_keys(path)[i].clone()).collect();
        let wanted: HashSet<&str> = keys.iter().map(String::as_str).collect();
        let mut changed = false;
        // 1. rows no longer wanted: kept out of the tree, or destroyed
        let cap = match cfg.keep {
            k if k < 0 => (3 * (b - a)).max(64),
            k => k as usize,
        };
        let leaving: Vec<String> = r.rows.keys().filter(|k| !wanted.contains(k.as_str())).cloned().collect();
        for k in leaving {
            let nodes = r.rows.remove(&k).unwrap_or_default();
            v.placed.remove(&k);
            changed = true;
            if cap > 0 {
                for &n in &nodes {
                    let _ = self.ctx.detach(n);
                }
                v.kept.push_back((k, nodes));
            } else {
                for n in nodes {
                    let _ = self.ctx.destroy(n);
                }
            }
        }
        while v.kept.len() > cap {
            if let Some((_, nodes)) = v.kept.pop_front() {
                for n in nodes {
                    let _ = self.ctx.destroy(n);
                }
            }
        }
        // 2. rows wanted: in place, back from the kept ones, or built
        for k in &keys {
            if r.rows.contains_key(k) {
                continue;
            }
            changed = true;
            if let Some(i) = v.kept.iter().position(|(x, _)| x == k) {
                let (_, nodes) = v.kept.remove(i).unwrap();
                r.rows.insert(k.clone(), nodes);
                continue;
            }
            let mut errs = Vec::new();
            let nodes = self.instantiate(&r.template, &format!("{path}.{k}"), &mut errs);
            for e in errs {
                self.frame.warn(format!("repeat {path}: {}:{}: {}", e.pos.line, e.pos.col, e.message));
            }
            r.rows.insert(k.clone(), nodes);
        }
        // 3. places
        // (the gap between lanes; the one between lines is in `lines`)
        let gap_cross = self.frame.layout(r.node).map_or(0.0, |l| if cfg.x { l.style.layout.gap.height } else { l.style.layout.gap.width });
        let lane_w = if lanes > 1 { ((v.cross - gap_cross * (lanes - 1) as f32) / lanes as f32).max(0.0) } else { 0.0 };
        let header_rows: HashSet<usize> = if v.headers.is_empty() { HashSet::new() } else { want.iter().copied().filter(|i| v.headers.binary_search(i).is_ok()).collect() };
        for (&i, k) in want.iter().zip(&keys) {
            let line = i / lanes;
            let lane = i % lanes;
            let mut main = v.lines.start(line) as f32;
            let is_header = header_rows.contains(&i);
            if let Some(h) = header
                && v.headers[h] == i
                && lanes == 1
            {
                // stuck at the top of the view, until the next header pushes it out
                let mut stuck = main.max(top as f32);
                if let Some(&next) = v.headers.get(h + 1) {
                    stuck = stuck.min(v.lines.start(next) as f32 - v.lines.size(line));
                }
                main = stuck.max(v.lines.start(line) as f32);
            }
            let cross = lane as f32 * (lane_w + gap_cross);
            let p = Placed { index: i, count, main, cross, width: lane_w, header: is_header };
            if v.placed.get(k) == Some(&p) {
                continue;
            }
            let old = v.placed.insert(k.clone(), p);
            if old.is_none_or(|o| o.main != p.main || o.cross != p.cross || o.width != p.width) {
                changed = true;
            }
            let nodes = r.rows.get(k).cloned().unwrap_or_default();
            if old.is_none() {
                for &n in &nodes {
                    let _ = self.ctx.set(n, atoms::POSITION, "absolute");
                }
            }
            let (along, start, end, across) = if cfg.x { (atoms::WIDTH, atoms::LEFT, atoms::TOP, atoms::HEIGHT) } else { (atoms::HEIGHT, atoms::TOP, atoms::LEFT, atoms::WIDTH) };
            for &n in &nodes {
                let _ = self.ctx.set(n, start, main);
                if lanes > 1 {
                    let _ = self.ctx.set(n, end, cross);
                    let _ = self.ctx.set(n, across, lane_w);
                } else {
                    let _ = self.ctx.set(n, end, 0.0);
                    let _ = self.ctx.set(n, if cfg.x { atoms::BOTTOM } else { atoms::RIGHT }, 0.0);
                }
                if cfg.fixed > 0.0 {
                    let _ = self.ctx.set(n, along, cfg.fixed);
                }
                if is_header {
                    let _ = self.ctx.set(n, atoms::Z_INDEX, "1");
                }
            }
            // screen readers: the place of the row in the whole list
            if let Some(&n) = nodes.first() {
                let _ = self.ctx.set(n, atoms::SET_SIZE, count as i64);
                let _ = self.ctx.set(n, atoms::POS_IN_SET, i as i64 + 1);
            }
        }
        // 4. tree order is list order (Tab, screen readers)
        let order: Vec<NodeId> = keys.iter().flat_map(|k| r.rows.get(k).into_iter().flatten().copied()).collect();
        let have = self.ctx.node(r.node).map(|n| n.children.clone()).unwrap_or_default();
        if have != order {
            for n in order {
                let _ = self.ctx.append_child(r.node, n);
            }
        }
        // 5. the list is as long as all rows
        let total = v.lines.total() as f32;
        if total != v.total {
            v.total = total;
            let _ = self.ctx.set(r.node, if cfg.x { atoms::WIDTH } else { atoms::HEIGHT }, total);
            let _ = self.ctx.set(r.node, atoms::FLEX_SHRINK, 0.0);
            changed = true;
        }
        changed
    }

    /// `range`, `end-reached` and `start-reached`.
    fn virt_events(&mut self, path: &str, node: NodeId, v: &mut Virt, cfg: &Config) {
        let count = self.list_keys(path).len();
        let (first, last) = v.seen;
        let send = |ui: &mut Ui, prop, event: &'static str, payload: Value| {
            if let Some(name) = ui.virt_string(node, prop) {
                ui.input.pending.push(Action { name, event, node, target: node, payload, ..Default::default() });
            }
        };
        if v.sent_range != Some((first, last)) && count > 0 {
            v.sent_range = Some((first, last));
            send(self, atoms::ON_RANGE, "range", Value::from(format!("{first} {}", last.saturating_sub(1))));
        }
        if count > 0 && last + cfg.threshold >= count && v.sent_end != Some(count) {
            v.sent_end = Some(count);
            send(self, atoms::ON_END_REACHED, "end-reached", Value::Int(count as i64));
        }
        let head = self.list_keys(path).first().cloned();
        if count > 0 && first <= cfg.threshold && v.sent_start != head {
            v.sent_start = head;
            send(self, atoms::ON_START_REACHED, "start-reached", Value::Int(count as i64));
        }
    }

    // ---- the API --------------------------------------------------------------

    /// Scroll the view of a virtual repeat (`item-size`, `virtual` or
    /// `estimate-size`) so that row `index` shows, also a row that has no
    /// nodes yet. Rows measured on the way move the target, and the scroll
    /// follows them until it rests. With `options.focus` the row gets the
    /// focus once it is built. Returns false when `repeat` is not a
    /// virtual repeat or `index` is past the last row. Works before the
    /// first update too: it is done after the first layout.
    pub fn scroll_to_index(&mut self, repeat: NodeId, index: usize, options: ScrollToIndex) -> bool {
        let found = self.data.repeats.iter().find_map(|(p, rs)| rs.iter().any(|r| r.node == repeat && r.virt.is_some()).then(|| p.clone()));
        let Some(path) = found else { return false };
        let Some(key) = self.list_keys(&path).get(index).cloned() else { return false };
        let Some(r) = self.data.repeats.get_mut(&path).and_then(|rs| rs.iter_mut().find(|r| r.node == repeat)) else { return false };
        let Some(v) = r.virt.as_mut() else { return false };
        v.goal = Some(Goal { key, index, align: options.align, behavior: options.behavior, focus: options.focus, asked: None, tries: 0 });
        // (going to a row leaves the end)
        v.at_end = false;
        self.frame.repaint();
        true
    }

    /// The rows a virtual repeat shows and has built after the last
    /// update. None: `repeat` is not a virtual repeat, or not laid out.
    pub fn virtual_range(&self, repeat: NodeId) -> Option<VirtualRange> {
        let (path, r) = self.data.repeats.iter().find_map(|(p, rs)| rs.iter().find(|r| r.node == repeat).map(|r| (p, r)))?;
        let v = r.virt.as_ref()?;
        let (rel, _) = v.view?;
        Some(VirtualRange {
            count: self.list_keys(path).len(),
            first: v.seen.0,
            last: v.seen.1,
            built_first: v.window.0,
            built_last: v.window.1,
            offset: rel as f32,
            total_size: v.lines.total() as f32,
        })
    }

    /// The first node of row `index` of a repeat, if the row is built.
    pub fn repeat_row(&self, repeat: NodeId, index: usize) -> Option<NodeId> {
        let (path, r) = self.data.repeats.iter().find_map(|(p, rs)| rs.iter().find(|r| r.node == repeat).map(|r| (p, r)))?;
        let key = self.list_keys(path).get(index)?;
        r.rows.get(key)?.first().copied()
    }
}
