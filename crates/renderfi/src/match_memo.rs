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
//! children, sizes or text) are matched for every node, but only those
//! that can match it: of a rule like `.list:has(.on) > .row` the part
//! without the `:has()` is as stable as a stable rule, and a node that
//! does not match that part does not match the rule. Which of these
//! rules can match is kept per chain too (the candidates).
//!
//! The keys are exact: two nodes share a result only when what the
//! selectors can read of them and of their ancestors is equal. Hashes
//! only find the candidates. Of an attribute that the selectors only
//! compare with some values (`[type=date]`) or only ask for (`[data-k]`),
//! the key has what they can tell: one of those values, or "set to
//! something else". So the rows of a feed share their rules though each
//! has another `aria-label`.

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
/// What is kept for a chain: its stable rules, and the other rules that
/// can match it (`StyleIndex::volatile_candidates`).
type Kept = (Rules, Box<[u32]>);
/// `Kept`, as `MatchMemo::get` lends it.
type KeptRef<'a> = (&'a [(u64, u32)], &'a [u32]);

/// What the stable selectors can read of one node (not of its ancestors).
#[derive(PartialEq)]
struct OwnKey {
    ty: u32,
    /// `Node::alias` (the HTML name of a node made as another type).
    alias: u32,
    state: u32,
    scope: u32,
    type_scope: u32,
    flags: u8,
    /// The set properties the selectors read (as attributes), by atom,
    /// with what they can tell of the value ([`MatchMemo::seen`]; None:
    /// a value they do not compare it with).
    props: Box<[(Atom, Option<Value>)]>,
}

/// How the selectors read a property (`MatchMemo::read`): not, all of
/// its value, or (this number and up) the values in `MatchMemo::values`.
const READ_ALL: u32 = 1;
const READ_VALUES: u32 = 2;

const OUTER: u8 = 1;
const ROOT: u8 = 2;
const FIRST: u8 = 4;
const LAST: u8 = 8;
const EMPTY: u8 = 16;

#[derive(Default)]
pub(crate) struct MatchMemo {
    /// By atom number: how the selectors read the property as an
    /// attribute (0: not; `READ_ALL`; `READ_VALUES` + a place in `values`).
    read: Vec<u32>,
    /// The values the selectors compare a property with (`StableInputs::values`).
    values: Vec<Vec<String>>,
    /// `StableInputs::edges` and `empty`, and `StyleIndex::state_bits`.
    edges: bool,
    empty: bool,
    state_bits: u32,
    /// `StableInputs` (for `edge_counts_below`).
    inputs: rf_markup::StableInputs,
    /// The viewport size the rules were matched for (`@media`), as bits.
    viewport: (u32, u32),
    /// Own keys by hash, with their numbers.
    keys: FastMap<u64, Vec<(OwnKey, u32)>>,
    key_count: u32,
    /// (parent's chain, own key) -> chain number.
    chains: FastMap<(u32, u32), u32>,
    /// The stable rules and the candidates per chain (at chain number - 1).
    rules: Vec<Option<Kept>>,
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
        let mut read: Vec<u32> = Vec::with_capacity(self.read.len());
        let mut values: Vec<Vec<String>> = Vec::new();
        let mut mark = |a: Atom, how: u32| {
            let i = a.0 as usize;
            if read.len() <= i {
                read.resize(i + 1, 0);
            }
            read[i] = how;
        };
        mark(atoms::ID, READ_ALL);
        mark(atoms::CLASS, READ_ALL);
        for (name, compared) in inputs.attrs.iter().zip(&inputs.values) {
            // (`El::attr`: these two by their atoms; others looked up)
            match name.as_str() {
                "class" | "id" => {}
                _ => {
                    // (the name is made an atom when it is none yet: else the
                    // first node that sets the attribute would make this
                    // list another one, and the memo would start over)
                    let a = ctx.intern(name);
                    match compared {
                        None => mark(a, READ_ALL),
                        Some(list) => {
                            mark(a, READ_VALUES + values.len() as u32);
                            values.push(list.clone());
                        }
                    }
                }
            }
        }
        let same = read == self.read && values == self.values && self.inputs == *inputs && self.state_bits == index.state_bits() && self.viewport == viewport;
        if !same || self.rules.len() > MAX_CHAINS {
            self.clear();
            if self.inputs != *inputs {
                self.inputs = inputs.clone();
            }
            self.read = read;
            self.values = values;
            (self.edges, self.empty, self.state_bits, self.viewport) = (inputs.edges, inputs.empty, index.state_bits(), viewport);
        }
    }

    /// The numbers of the chain of `el` under the chain `parent`: the
    /// one that its own rules are kept under, and the one that is the
    /// parent of the chains of its children. They differ for a first or
    /// a last child whose place no rule reads for the nodes below it
    /// (`StableInputs::edge_counts_below`): the last row of a list is a
    /// kind of its own, but what is in it is as in the rows before.
    /// `NO_CHAIN` when the memo leaves the node out (also below such a
    /// node).
    pub(crate) fn chain(&mut self, el: El, parent: u32) -> (u32, u32) {
        if parent == NO_CHAIN {
            return (NO_CHAIN, NO_CHAIN);
        }
        let Some((own, below)) = self.own(el) else { return (NO_CHAIN, NO_CHAIN) };
        let mut number = |key: u32| {
            let next = self.rules.len() as u32 + 1;
            let id = *self.chains.entry((parent, key)).or_insert(next);
            if id == next {
                self.rules.push(None);
            }
            id
        };
        let chain = number(own);
        (chain, if below == own { chain } else { number(below) })
    }

    /// The stable rules kept for `chain`, and the other rules that can match it.
    pub(crate) fn get(&self, chain: u32) -> Option<KeptRef<'_>> {
        self.rules.get((chain as usize).wrapping_sub(1))?.as_ref().map(|(rules, candidates)| (&**rules, &**candidates))
    }

    /// Keep the stable rules of `chain` and the other rules that can match it.
    pub(crate) fn put(&mut self, chain: u32, rules: &[(u64, u32)], candidates: &[u32]) {
        if let Some(slot) = self.rules.get_mut((chain as usize).wrapping_sub(1)) {
            *slot = Some((rules.into(), candidates.into()));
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

    /// What the stable selectors can tell of the value `v` of the set
    /// property `a` of a node. None: nothing (they do not read it, or it
    /// is `false`: no attribute for them). The value itself when they
    /// read all of it or compare with it; else `Some(None)`: set to a
    /// value they do not compare it with.
    fn seen<'v>(&self, el: &El, a: Atom, v: &'v Value) -> Option<Option<&'v Value>> {
        match self.read.get(a.0 as usize).copied().unwrap_or(0) {
            0 => None,
            READ_ALL => Some(Some(v)),
            how => {
                // (as `El::attr` gives it to the selectors)
                let text = match v {
                    Value::String(s) => &**s,
                    Value::Atom(x) => el.env.atom_names.get(x.0 as usize).map_or("", |s| &**s),
                    Value::Bool(true) => "true",
                    Value::Bool(false) => return None,
                    _ => "",
                };
                let compared = self.values.get((how - READ_VALUES) as usize).is_some_and(|list| list.iter().any(|x| x == text));
                Some(compared.then_some(v))
            }
        }
    }

    /// The numbers of the own key of `el`: as it is, and as the nodes
    /// below it see it (without its being the first or the last child,
    /// when no rule reads that for them). None for a `::before` or
    /// `::after` node (selectors count siblings without them).
    fn own(&mut self, el: El) -> Option<(u32, u32)> {
        if el.is_generated(el.id) {
            return None;
        }
        let node = el.node();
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
        let own = self.key(el, flags);
        let seen_below = flags & !(FIRST | LAST);
        let below = match seen_below == flags || flags & ROOT != 0 || self.inputs.edge_counts_below(el) {
            true => own,
            false => self.key(el, seen_below),
        };
        Some((own, below))
    }

    /// The number of the own key of `el` with `flags`.
    fn key(&mut self, el: El, flags: u8) -> u32 {
        let node = el.node();
        let state = el.state() & self.state_bits;
        let (scope, type_scope) = (el.scope(), el.type_scope());
        let mut h = rf_util::FastHasher::default();
        h.write_u32(node.ty.0);
        h.write_u32(node.alias.0);
        h.write_u32(state);
        h.write_u32(scope);
        h.write_u32(type_scope);
        h.write_u8(flags);
        let seen = || node.props.iter().filter_map(|(a, v)| Some((*a, self.seen(&el, *a, v)?)));
        for (a, v) in seen() {
            h.write_u32(a.0);
            match v {
                Some(v) => hash_value(v, &mut h),
                None => h.write_u8(0xfe),
            }
        }
        let hash = h.finish();
        let same = |k: &OwnKey| {
            k.ty == node.ty.0 && k.alias == node.alias.0 && k.state == state && k.scope == scope && k.type_scope == type_scope && k.flags == flags && k.props.len() == seen().count() && k.props.iter().zip(seen()).all(|((ka, kv), (a, v))| *ka == a && kv.as_ref() == v)
        };
        if let Some((_, n)) = self.keys.get(&hash).and_then(|list| list.iter().find(|(k, _)| same(k))) {
            return *n;
        }
        let props = seen().map(|(a, v)| (a, v.cloned())).collect();
        self.key_count += 1;
        let n = self.key_count;
        self.keys.entry(hash).or_default().push((OwnKey { ty: node.ty.0, alias: node.alias.0, state, scope, type_scope, flags, props }, n));
        n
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
