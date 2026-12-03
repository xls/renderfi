//! CSS counters (CSS Lists 3): `counter-reset`, `counter-increment`,
//! `counter-set`, and `counter()` and `counters()` in the `content` of
//! `::before` and `::after`. The HTML preset numbers its list items with
//! the same counters (the `list-item` counter, html.rs).
//!
//! The values of counters follow the order of the tree, so they cannot be
//! worked out with the styles. After an update, a walk goes over the
//! nodes that take part, in tree order:
//! - the nodes whose style names a counter (`counter-*` set, from a rule
//!   or on the node),
//! - the nodes that show counters (the hosts and the nodes of `::before`
//!   and `::after` with `counter()`, the list items of the preset), and
//! - the lists and list items of the preset.
//!
//! The set of these nodes is kept from the styled nodes of each update.
//! The walk runs only when the tree's structure changed or one of these
//! nodes was styled; it costs O(k log k · depth) for k such nodes, not
//! for the whole tree, and nothing is styled again. The nodes whose
//! counters changed get their text again (generated.rs, html.rs): only
//! their text and what lays out around it is done again.
//!
//! The quote depth of `open-quote` and `close-quote` (CSS Generated
//! Content 3) follows the order of the tree too: the same walk carries it
//! through the generated nodes with quote keywords, and gives each its
//! depth before it (`QUOTE_DEPTH` in its counters).
//!
//! Without a sheet that names a counter or a quote and without the HTML
//! preset none of this runs.

use crate::*;
use rf_markup::CounterOp;
use rf_util::{FastMap, FastSet};
use std::sync::Arc;

/// The counters in scope at a node: (name, values, outer first).
pub(crate) type Snapshot = Vec<(Arc<str>, Vec<i64>)>;

/// The name under which a node with quote keywords finds its quote depth
/// in its counters (a space is in no counter name).
pub(crate) const QUOTE_DEPTH: &str = " quote depth";

/// The counter state of one `Ui`.
#[derive(Default)]
pub(crate) struct Counters {
    /// Counters are used (a sheet names one, or the HTML preset is on).
    pub on: bool,
    /// The nodes the walk goes over (see the module's text).
    nodes: FastSet<NodeId>,
    /// The nodes whose text shows counters, with why (`User`): their
    /// counters are kept.
    users: FastMap<NodeId, u8>,
    at: FastMap<NodeId, Arc<Snapshot>>,
    /// `Context::structure_version` of the last walk.
    structure: u64,
    /// A walk is due.
    dirty: bool,
    /// The users whose counters changed in the last walk.
    pub changed: Vec<NodeId>,
    /// The users whose counters changed since `Ui::sync_generated` last
    /// looked: their generated content is made again there. Kept apart
    /// from `changed`: a list marker that changes makes the update run
    /// again, with another walk, before the generated content is looked
    /// at.
    pub for_generated: Vec<NodeId>,
    /// The generated nodes with quote keywords: what each does to the
    /// quote depth (see `rf_markup::Content::quote_steps`).
    quotes: FastMap<NodeId, Vec<i8>>,
}

/// Why a node shows counters (bits of `Counters::users`).
pub(crate) mod user {
    /// A list item (markers.rs): its marker.
    pub const LIST_ITEM: u8 = 1;
    /// A node with `counter()` in its `::before` or `::after`, or such a
    /// generated node.
    pub const CONTENT: u8 = 2;
}

/// What a node does to counters: its resets, increments and sets.
#[derive(Default)]
pub(crate) struct Ops {
    pub reset: Vec<CounterOp>,
    pub increment: Vec<CounterOp>,
    pub set: Vec<CounterOp>,
    /// The node is a list item (`display: list-item`): it adds 1 to
    /// `list-item` (-1 in a reversed list) unless `increment` names it.
    pub list_item: bool,
}

impl Ops {
    fn is_empty(&self) -> bool {
        self.reset.is_empty() && self.increment.is_empty() && self.set.is_empty() && !self.list_item
    }
}

/// A counter made by a reset (or by an increment or a set that found none).
struct Instance {
    /// The parent of the node that made it: the counter is seen below it.
    /// NULL for the root: everywhere.
    scope: NodeId,
    creator: NodeId,
    value: i64,
    reversed: bool,
}

/// The first increment and the sum of all increments of a reversed
/// counter without a number, by (the node that made it, its name).
type Totals = FastMap<(NodeId, Arc<str>), (Option<i64>, i64)>;

impl Counters {
    /// The counters at `node` (a node that shows counters), from the last walk.
    pub(crate) fn at(&self, node: NodeId) -> Option<&Snapshot> {
        self.at.get(&node).map(|s| &**s)
    }

    /// `node` shows counters for `why` (a `User` bit), or not any more.
    pub(crate) fn set_user(&mut self, node: NodeId, why: u8, user: bool) {
        if user {
            self.nodes.insert(node);
            let bits = self.users.entry(node).or_insert(0);
            if *bits == 0 {
                self.dirty = true;
            }
            *bits |= why;
        } else if let Some(bits) = self.users.get_mut(&node) {
            *bits &= !why;
            if *bits == 0 {
                self.users.remove(&node);
                self.at.remove(&node);
            }
        }
    }

    /// The quote steps of generated node `node` (empty: it has none). A
    /// change makes a walk due.
    pub(crate) fn set_quotes(&mut self, node: NodeId, steps: Vec<i8>) {
        let have = self.quotes.get(&node).map_or(&[][..], |s| &s[..]);
        if have == &steps[..] {
            return;
        }
        self.dirty = true;
        if steps.is_empty() {
            self.quotes.remove(&node);
        } else {
            self.nodes.insert(node);
            self.quotes.insert(node, steps);
        }
    }

    /// The quote depth before generated node `node`, from the last walk.
    pub(crate) fn quote_depth(&self, node: NodeId) -> u32 {
        self.at(node).and_then(|s| s.iter().find(|(n, _)| &**n == QUOTE_DEPTH)).and_then(|(_, v)| v.first().copied()).map_or(0, |d| d.clamp(0, u32::MAX as i64) as u32)
    }

    /// `node` shows counters because of `why`.
    pub(crate) fn is_user(&self, node: NodeId, why: u8) -> bool {
        self.users.get(&node).is_some_and(|b| b & why != 0)
    }

    /// `node` shows counters but has no values yet: a walk is due.
    pub(crate) fn wants(&self, node: NodeId) -> bool {
        self.users.contains_key(&node) && !self.at.contains_key(&node)
    }
}

impl Ui {
    /// What `node` does to counters, from its style (and the HTML preset).
    fn counter_ops(&self, node: NodeId) -> Ops {
        let read = |a: Atom| {
            let v = self.frame.declared(&self.ctx, node, a)?;
            rf_markup::parse_counter_ops(&rf_core::types::whole_numbers(v.as_str()?))
        };
        let mut ops = Ops { reset: read(atoms::COUNTER_RESET).unwrap_or_default(), increment: read(atoms::COUNTER_INCREMENT).unwrap_or_default(), set: read(atoms::COUNTER_SET).unwrap_or_default(), list_item: self.markers.items.contains(&node) };
        if self.html_preset() {
            self.html_counter_ops(node, &mut ops);
        }
        ops
    }

    /// Work the counters out again when they may have changed (see the
    /// module's text). The users whose counters changed are in
    /// `self.counters.changed`.
    pub(crate) fn counters_pass(&mut self) {
        self.counters.changed.clear();
        if !self.counters.on {
            return;
        }
        // 1. the styled nodes: do they take part?
        let styled = std::mem::take(&mut self.frame.styled_nodes);
        for &n in &styled {
            let was = self.counters.nodes.contains(&n);
            let is = self.ctx.node(n).is_some() && (self.counters.users.contains_key(&n) || !self.counter_ops(n).is_empty());
            if was || is {
                self.counters.dirty = true;
            }
            match is {
                true => self.counters.nodes.insert(n),
                false => self.counters.nodes.remove(&n),
            };
        }
        self.frame.styled_nodes = styled;
        let version = self.ctx.structure_version();
        if version != self.counters.structure {
            self.counters.structure = version;
            let ctx = &self.ctx;
            self.counters.nodes.retain(|n| ctx.node(*n).is_some());
            self.counters.users.retain(|n, _| ctx.node(*n).is_some());
            self.counters.quotes.retain(|n, _| ctx.node(*n).is_some());
            self.counters.at.retain(|n, _| ctx.node(*n).is_some());
            self.counters.dirty = true;
        }
        if !self.counters.dirty {
            return;
        }
        self.counters.dirty = false;
        rf_trace::zone!("counters");
        // 2. the nodes in tree order
        let mut list: Vec<(Vec<u32>, NodeId)> = Vec::with_capacity(self.counters.nodes.len());
        let mut places: FastMap<NodeId, FastMap<NodeId, u32>> = FastMap::default();
        for &n in &self.counters.nodes {
            if let Some(path) = tree_path(&self.ctx, n, &mut places) {
                list.push((path, n));
            }
        }
        rf_util::sort::sort(&mut list);
        let order: Vec<NodeId> = list.into_iter().map(|(_, n)| n).collect();
        let ops: Vec<Ops> = order.iter().map(|&n| self.counter_ops(n)).collect();
        // 3. walk; a reversed counter without a number needs its items counted first
        let mut totals = Totals::default();
        let (mut at, reversed) = self.counter_walk(&order, &ops, None, &mut totals);
        if reversed {
            at = self.counter_walk(&order, &ops, Some(&totals), &mut Totals::default()).0;
        }
        // 4. the users whose counters changed (one out of the tree has none)
        for &n in self.counters.users.keys() {
            at.entry(n).or_default();
        }
        for (n, snap) in at {
            if self.counters.at.get(&n).is_none_or(|old| **old != snap) {
                self.counters.at.insert(n, Arc::new(snap));
                self.counters.changed.push(n);
                self.counters.for_generated.push(n);
            }
        }
    }

    /// One walk over `order` (with their `ops`): the counters at every user.
    /// True as well when a reversed counter has no number (`totals` are
    /// filled; the walk then runs again with them).
    fn counter_walk(&self, order: &[NodeId], ops: &[Ops], given: Option<&Totals>, totals: &mut Totals) -> (FastMap<NodeId, Snapshot>, bool) {
        let mut stacks: Vec<(Arc<str>, Vec<Instance>)> = Vec::new();
        let mut out = FastMap::default();
        let mut reversed_unknown = false;
        let mut above: Vec<NodeId> = Vec::new();
        let list_item: Arc<str> = Arc::from("list-item");
        let quote_depth: Arc<str> = Arc::from(QUOTE_DEPTH);
        // (one depth for the whole tree: quotes do not nest by element)
        let mut depth: u32 = 0;
        let none = Ops::default();
        for (&n, ops) in order.iter().zip(ops) {
            above.clear();
            let mut cur = self.ctx.node(n).and_then(|x| x.parent);
            while let Some(p) = cur {
                above.push(p);
                cur = self.ctx.node(p).and_then(|x| x.parent);
            }
            // counters whose scope this node is not in end
            for (_, stack) in stacks.iter_mut() {
                while stack.last().is_some_and(|i| i.scope != NodeId::NULL && !above.contains(&i.scope)) {
                    stack.pop();
                }
            }
            // a node that is not shown (`display: none` on it or above) does
            // nothing to counters. (The styles of the nodes are read, not
            // `NodeLayout::hidden`: a subtree that shows again keeps it
            // until it is styled.)
            let none_display = |x: NodeId| self.frame.layout(x).is_some_and(|l| l.style.layout.display == rf_layout::Display::None);
            let hidden = none_display(n) || above.iter().any(|&a| none_display(a));
            let ops = if hidden { &none } else { ops };
            let parent = above.first().copied().unwrap_or(NodeId::NULL);
            let stack_of = |stacks: &mut Vec<(Arc<str>, Vec<Instance>)>, name: &str| -> usize {
                match stacks.iter().position(|(k, _)| &**k == name) {
                    Some(i) => i,
                    None => {
                        stacks.push((Arc::from(name), Vec::new()));
                        stacks.len() - 1
                    }
                }
            };
            // a new counter; one that a sibling (or this node) made goes
            let instantiate = |stack: &mut Vec<Instance>, value: i64, reversed: bool| {
                if stack.last().is_some_and(|i| i.scope == parent) {
                    stack.pop();
                }
                stack.push(Instance { scope: parent, creator: n, value, reversed });
            };
            for op in &ops.reset {
                let k = stack_of(&mut stacks, &op.name);
                let value = match (op.value, op.reversed) {
                    (Some(v), _) => v,
                    (None, false) => 0,
                    (None, true) => {
                        reversed_unknown = true;
                        let key = (n, stacks[k].0.clone());
                        given.and_then(|t| t.get(&key)).map_or(0, |&(first, sum)| sum.saturating_neg().saturating_sub(first.unwrap_or(0)))
                    }
                };
                instantiate(&mut stacks[k].1, value, op.reversed);
                if op.reversed && op.value.is_none() {
                    totals.entry((n, stacks[k].0.clone())).or_insert((None, 0));
                }
            }
            let implicit = ops.list_item && !ops.increment.iter().any(|o| o.name == "list-item");
            let increments = ops.increment.iter().map(|o| (o.name.as_str(), o.value)).chain(implicit.then_some((&*list_item, None)));
            for (name, value) in increments {
                let k = stack_of(&mut stacks, name);
                if stacks[k].1.is_empty() {
                    instantiate(&mut stacks[k].1, 0, false);
                }
                let key_name = stacks[k].0.clone();
                let top = stacks[k].1.last_mut().expect("a counter");
                // (the list item of a reversed list counts down)
                // (the implicit increment of a list item counts down in a reversed list)
                let by = match value {
                    Some(v) => v,
                    None if implicit && name == "list-item" && top.reversed => -1,
                    None => 1,
                };
                top.value = top.value.saturating_add(by);
                if let Some(t) = totals.get_mut(&(top.creator, key_name)) {
                    t.0.get_or_insert(by);
                    t.1 = t.1.saturating_add(by);
                }
            }
            for op in &ops.set {
                let k = stack_of(&mut stacks, &op.name);
                if stacks[k].1.is_empty() {
                    instantiate(&mut stacks[k].1, 0, false);
                }
                stacks[k].1.last_mut().expect("a counter").value = op.value.unwrap_or(0);
            }
            let quotes = self.counters.quotes.get(&n);
            if self.counters.users.contains_key(&n) {
                let mut snap: Snapshot = stacks.iter().filter(|(_, s)| !s.is_empty()).map(|(name, s)| (name.clone(), s.iter().map(|i| i.value).collect())).collect();
                if quotes.is_some() {
                    snap.push((quote_depth.clone(), vec![depth as i64]));
                }
                out.insert(n, snap);
            }
            if let Some(steps) = quotes.filter(|_| !hidden) {
                depth = steps.iter().fold(depth, |d, &s| rf_markup::quote_step(d, s));
            }
        }
        (out, reversed_unknown && given.is_none())
    }
}

/// The place of `node` in the tree: the index of each node from the root
/// down among its siblings. `places` keeps the indexes of the children of
/// each parent met (made once per walk). None for a node not in the tree.
fn tree_path(ctx: &rf_core::Context, node: NodeId, places: &mut FastMap<NodeId, FastMap<NodeId, u32>>) -> Option<Vec<u32>> {
    let mut path = Vec::new();
    let mut cur = node;
    while let Some(parent) = ctx.node(cur)?.parent {
        let map = places.entry(parent).or_insert_with(|| ctx.node(parent).map(|p| p.children.iter().enumerate().map(|(i, &c)| (c, i as u32)).collect()).unwrap_or_default());
        path.push(*map.get(&cur)?);
        cur = parent;
    }
    // (a node in a tree that is not shown)
    if ctx.root() != Some(cur) {
        return None;
    }
    path.reverse();
    Some(path)
}
