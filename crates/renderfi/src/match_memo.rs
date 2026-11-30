//! Selectors matched once for alike nodes.
//!
//! The stable rules of a style index (`rf_markup::StableInputs`) match a
//! node by what the node and its ancestors are: their types, ids,
//! classes, the attributes and states the selectors read, and so on.
//! Nodes that agree on all of that, from the root down, match the same
//! stable rules: the rows of a list, the insides of 500 instances of one
//! component. This memo gives such a chain of ancestors a number and
//! keeps the stable rules per number, so they are matched once per
//! chain, not once per node. The other rules (they look at siblings,
//! children, sizes or text) are still matched for every node.
//!
//! The keys are exact: two nodes share a result only when what the
//! selectors can read of them and of their ancestors is equal. Hashes
//! only find the candidates.

use crate::frame::El;
use rf_core::builtin::atoms;
use rf_core::{Atom, Value};
use rf_markup::Element;
use rf_util::FastMap;
use std::hash::Hasher;

/// A chain number that stands for "not kept": a node (or a node above
/// it) that the memo leaves out. Its rules are matched as usual.
pub(crate) const NO_CHAIN: u32 = u32::MAX;
/// The chain number above the root.
pub(crate) const TOP: u32 = 0;
/// The memo starts over when it holds more chains than this.
const MAX_CHAINS: usize = 1 << 16;

/// The stable rules that match a node: cascade key and rule number, in
/// cascade order (as `StyleIndex::matching_stable_into` gives them).
type Rules = Box<[(u64, u32)]>;

/// What the stable selectors can read of one node (not of its ancestors).
#[derive(PartialEq)]
struct OwnKey {
    ty: u32,
    state: u32,
    scope: u32,
    type_scope: u32,
    flags: u8,
    /// The set properties the selectors read (as attributes), by atom.
    props: Box<[(Atom, Value)]>,
}

const OUTER: u8 = 1;
const ROOT: u8 = 2;
const FIRST: u8 = 4;
const LAST: u8 = 8;
const EMPTY: u8 = 16;

#[derive(Default)]
pub(crate) struct MatchMemo {
    /// By atom number: the selectors read the property as an attribute.
    read: Vec<bool>,
    /// `StableInputs::edges` and `empty`, and `StyleIndex::state_bits`.
    edges: bool,
    empty: bool,
    state_bits: u32,
    /// The viewport size the rules were matched for (`@media`), as bits.
    viewport: (u32, u32),
    /// Own keys by hash, with their numbers.
    keys: FastMap<u64, Vec<(OwnKey, u32)>>,
    key_count: u32,
    /// (parent's chain, own key) -> chain number.
    chains: FastMap<(u32, u32), u32>,
    /// The stable rules per chain (at chain number - 1).
    rules: Vec<Option<Rules>>,
    /// (tests) What each kept result was matched for.
    #[cfg(test)]
    origins: FastMap<u32, String>,
}

impl MatchMemo {
    /// Forget everything (the rules, or what they read, changed).
    pub(crate) fn clear(&mut self) {
        self.keys.clear();
        self.key_count = 0;
        self.chains.clear();
        self.rules.clear();
    }

    /// Before a style pass with `index`: note what its stable selectors
    /// read. When that changed (or the memo grew too big), start over.
    pub(crate) fn prepare(&mut self, ctx: &rf_core::Context, index: &rf_markup::StyleIndex, viewport: (f32, f32)) {
        let viewport = (viewport.0.to_bits(), viewport.1.to_bits());
        let inputs = index.stable_inputs();
        let mut read: Vec<bool> = Vec::with_capacity(self.read.len());
        let mut mark = |a: Atom| {
            let i = a.0 as usize;
            if read.len() <= i {
                read.resize(i + 1, false);
            }
            read[i] = true;
        };
        mark(atoms::ID);
        mark(atoms::CLASS);
        for name in &inputs.attrs {
            // (`El::attr`: these two by their atoms; others looked up)
            match name.as_str() {
                "class" | "id" => {}
                _ => {
                    if let Some(a) = ctx.lookup_atom(name) {
                        mark(a);
                    }
                }
            }
        }
        let same = read == self.read && self.edges == inputs.edges && self.empty == inputs.empty && self.state_bits == index.state_bits() && self.viewport == viewport;
        if !same || self.rules.len() > MAX_CHAINS {
            self.clear();
            self.read = read;
            (self.edges, self.empty, self.state_bits, self.viewport) = (inputs.edges, inputs.empty, index.state_bits(), viewport);
        }
    }

    /// The number of the chain of `el` under the chain `parent`. `NO_CHAIN`
    /// when the memo leaves it out (also below such a node).
    pub(crate) fn chain(&mut self, el: El, parent: u32) -> u32 {
        if parent == NO_CHAIN {
            return NO_CHAIN;
        }
        let Some(own) = self.own(el) else { return NO_CHAIN };
        let next = self.rules.len() as u32 + 1;
        let id = *self.chains.entry((parent, own)).or_insert(next);
        if id == next {
            self.rules.push(None);
        }
        id
    }

    /// The stable rules kept for `chain`.
    pub(crate) fn get(&self, chain: u32) -> Option<&[(u64, u32)]> {
        self.rules.get((chain as usize).wrapping_sub(1))?.as_deref()
    }

    /// Keep the stable rules of `chain`.
    pub(crate) fn put(&mut self, chain: u32, rules: &[(u64, u32)]) {
        if let Some(slot) = self.rules.get_mut((chain as usize).wrapping_sub(1)) {
            *slot = Some(rules.into());
        }
    }

    #[cfg(test)]
    pub(crate) fn note_origin(&mut self, chain: u32, what: String) {
        self.origins.insert(chain, what);
    }

    #[cfg(test)]
    pub(crate) fn origin(&self, chain: u32) -> &str {
        self.origins.get(&chain).map_or("", |s| s)
    }

    /// The number of the own key of `el`. None for a `::before` or
    /// `::after` node (selectors count siblings without them).
    fn own(&mut self, el: El) -> Option<u32> {
        if el.is_generated(el.id) {
            return None;
        }
        let node = el.node();
        let read = |a: &Atom| self.read.get(a.0 as usize).copied().unwrap_or(false);
        let mut flags = 0;
        if el.outer_rules() {
            flags |= OUTER;
        }
        match node.parent.and_then(|p| el.ctx.node(p)) {
            None => flags |= ROOT | FIRST | LAST,
            // under a `<show>` or a `<repeat>`, or next to one: as
            // `El::sibling_position` counts, through them
            Some(_) if self.edges && el.seen_parent(el.id).is_some_and(|sp| node.parent != Some(sp) || el.has_structural_child(sp)) => {
                let (i, n) = el.sibling_position();
                if i == 0 {
                    flags |= FIRST;
                }
                if i + 1 == n {
                    flags |= LAST;
                }
            }
            Some(p) if self.edges => {
                // As `El::sibling_position` counts (the matcher asks it): a
                // `::before` node in the first place and an `::after` node
                // in the last place do not count. (A node the app just put
                // before or after them is not the first or last yet.)
                let c = &p.children;
                let before = c.first().is_some_and(|&x| el.is_generated(x)) as usize;
                let after = (c.len() > before && c.last().is_some_and(|&x| el.is_generated(x))) as usize;
                if c.get(before) == Some(&el.id) {
                    flags |= FIRST;
                }
                if c.len() > after && c.get(c.len() - 1 - after) == Some(&el.id) {
                    flags |= LAST;
                }
            }
            Some(_) => {}
        }
        if self.empty && el.first_child().is_none() && !el.has_text() {
            flags |= EMPTY;
        }
        let state = el.state() & self.state_bits;
        let (scope, type_scope) = (el.scope(), el.type_scope());
        let mut h = rf_util::FastHasher::default();
        h.write_u32(node.ty.0);
        h.write_u32(state);
        h.write_u32(scope);
        h.write_u32(type_scope);
        h.write_u8(flags);
        for (a, v) in node.props.iter().filter(|(a, _)| read(a)) {
            h.write_u32(a.0);
            hash_value(v, &mut h);
        }
        let hash = h.finish();
        let same = |k: &OwnKey| {
            k.ty == node.ty.0 && k.state == state && k.scope == scope && k.type_scope == type_scope && k.flags == flags && k.props.iter().eq(node.props.iter().filter(|(a, _)| read(a)))
        };
        let list = self.keys.entry(hash).or_default();
        if let Some((_, n)) = list.iter().find(|(k, _)| same(k)) {
            return Some(*n);
        }
        let props = node.props.iter().filter(|(a, _)| read(a)).cloned().collect();
        self.key_count += 1;
        list.push((OwnKey { ty: node.ty.0, state, scope, type_scope, flags, props }, self.key_count));
        Some(self.key_count)
    }
}

/// A hash of the parts of a value that selectors can see (equal values
/// hash the same; other values may too).
fn hash_value(v: &Value, h: &mut rf_util::FastHasher) {
    match v {
        Value::String(s) => h.write(s.as_bytes()),
        Value::Atom(a) => h.write_u32(a.0),
        Value::Bool(b) => h.write_u8(*b as u8),
        Value::Int(i) => h.write_u64(*i as u64),
        _ => h.write_u8(0xff),
    }
}
