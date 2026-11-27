//! What a change can restyle, worked out from the selectors once, when
//! the rules are indexed (invalidation sets, as in Blink and WebKit), and
//! the ancestor filter that rejects descendant selectors fast.
//!
//! For every class, id, attribute and pseudo-class the rules use, the
//! index keeps where it appears in a selector:
//! - in the subject (the rightmost compound): a change restyles the
//!   element itself;
//! - left of a descendant or child combinator: a change restyles the
//!   elements below that could match (those with the subject's id, class,
//!   tag or attribute), as deep as the combinators reach;
//! - left of a sibling combinator: the later siblings (and what is below
//!   them when combinators follow).
//!
//! Anything the analysis cannot follow restyles the element and its whole
//! subtree, so correctness never depends on the analysis.

use crate::{Combinator, Compound, Element, PseudoClass, Selector};
use rf_util::{FastMap, FastSet};

// ---- the ancestor filter -----------------------------------------------------

const TAG: u8 = 1;
const ID: u8 = 2;
const CLASS: u8 = 3;

/// A hash of a tag, id or class name, as the filter and the selectors use it.
pub(crate) fn hash(kind: u8, name: &str) -> u32 {
    // FNV-1a over the kind and the name; tags match in any case
    let mut h: u32 = 0x811c_9dc5 ^ kind as u32;
    h = h.wrapping_mul(0x0100_0193);
    for &b in name.as_bytes() {
        let b = if kind == TAG { b.to_ascii_lowercase() } else { b };
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    h
}

const FILTER_BITS: u32 = 12;
const FILTER_SIZE: usize = 1 << FILTER_BITS;
const FILTER_MASK: u32 = FILTER_SIZE as u32 - 1;

/// The tags, ids and classes of an element's ancestors, as a counting
/// bloom filter (4 KB). A style walk pushes each element before it goes
/// below it and pops it when it comes back. A selector like `.panel text`
/// is then rejected at once for a `text` with no `.panel` above it,
/// without walking up the tree. It can say "maybe" for a name no ancestor
/// has (then the selector is matched the normal way), never "no" for one
/// that is there.
pub struct AncestorFilter {
    counts: Box<[u8; FILTER_SIZE]>,
    /// The hashes pushed, element after element.
    hashes: Vec<u32>,
    /// Where each element's hashes start in `hashes`.
    starts: Vec<u32>,
    /// Elements pushed whose classes are not known (see
    /// `Element::lists_classes`): while there is one, nothing is rejected.
    blind: u32,
    blind_at: Vec<bool>,
}

impl Default for AncestorFilter {
    fn default() -> Self {
        AncestorFilter { counts: Box::new([0; FILTER_SIZE]), hashes: Vec::new(), starts: Vec::new(), blind: 0, blind_at: Vec::new() }
    }
}

impl AncestorFilter {
    pub fn new() -> AncestorFilter {
        AncestorFilter::default()
    }

    /// How many elements are pushed.
    pub fn depth(&self) -> usize {
        self.starts.len()
    }

    fn add(&mut self, h: u32) {
        for i in [h & FILTER_MASK, (h >> FILTER_BITS) & FILTER_MASK] {
            let c = &mut self.counts[i as usize];
            // a full counter stays full (it may then say "maybe" too often)
            *c = c.saturating_add(1);
        }
        self.hashes.push(h);
    }

    /// Add `el` as the next ancestor (below the ones pushed before).
    pub fn push<E: Element>(&mut self, el: E) {
        self.starts.push(self.hashes.len() as u32);
        self.add(hash(TAG, el.tag()));
        if let Some(id) = el.id() {
            self.add(hash(ID, id));
        }
        let blind = !el.lists_classes();
        if blind {
            self.blind += 1;
        } else if let Some(classes) = el.attr("class") {
            for c in classes.split_ascii_whitespace() {
                self.add(hash(CLASS, c));
            }
        }
        self.blind_at.push(blind);
    }

    /// Take the last pushed element out.
    pub fn pop(&mut self) {
        let Some(start) = self.starts.pop() else { return };
        for h in self.hashes.drain(start as usize..) {
            for i in [h & FILTER_MASK, (h >> FILTER_BITS) & FILTER_MASK] {
                let c = &mut self.counts[i as usize];
                if *c != u8::MAX {
                    *c -= 1;
                }
            }
        }
        if self.blind_at.pop() == Some(true) {
            self.blind -= 1;
        }
    }

    /// Take every element out.
    pub fn clear(&mut self) {
        while !self.starts.is_empty() {
            self.pop();
        }
    }

    /// False when no pushed element has the name with this hash.
    #[inline]
    pub(crate) fn may_have(&self, h: u32) -> bool {
        self.blind > 0 || (self.counts[(h & FILTER_MASK) as usize] != 0 && self.counts[((h >> FILTER_BITS) & FILTER_MASK) as usize] != 0)
    }
}

/// Up to four hashes of names that some ancestor of a matching element
/// must have (from the compounds left of descendant and child
/// combinators); unused ones are 0. Ids first, then classes, then tags:
/// the rarer the name, the more the filter rejects.
pub(crate) fn ancestor_hashes(sel: &Selector) -> [u32; 4] {
    let mut out = [0u32; 4];
    let Some(last) = sel.parts.last() else { return out };
    if last.part.is_some() {
        return out; // (the compounds match the component node, not ancestors)
    }
    let mut ids = Vec::new();
    let mut classes = Vec::new();
    let mut tags = Vec::new();
    for k in (0..sel.parts.len() - 1).rev() {
        match sel.combinators[k] {
            Combinator::Descendant | Combinator::Child => {}
        }
        let c = &sel.parts[k];
        if c.host {
            continue;
        }
        if let Some(id) = &c.id {
            ids.push(hash(ID, id));
        }
        classes.extend(c.classes.iter().map(|cl| hash(CLASS, cl)));
        if let Some(t) = &c.tag {
            tags.push(hash(TAG, t));
        }
    }
    for (slot, h) in out.iter_mut().zip(ids.into_iter().chain(classes).chain(tags)) {
        // (0 means "none": a real 0 hash is given up, it is just weaker)
        *slot = h;
    }
    out
}

// ---- invalidation sets -------------------------------------------------------

/// Which elements could match a rule after a change: those with one of
/// these ids, classes, tags or attributes (the subjects of the rules), or
/// any element.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    /// Any element can match (a subject with no id, class, tag or attribute).
    pub any: bool,
    pub ids: FastSet<String>,
    pub classes: FastSet<String>,
    pub tags: FastSet<String>,
    pub attrs: FastSet<String>,
    /// How far down the elements can be: 1 for children only, `u32::MAX`
    /// for any depth. For siblings: 0 is the siblings only, more reaches
    /// into their subtrees.
    pub depth: u32,
}

impl Targets {
    /// True if `el` has an id, class, tag or attribute of the set.
    pub fn matches<E: Element>(&self, el: E) -> bool {
        if self.any {
            return true;
        }
        if !self.ids.is_empty() && el.id().is_some_and(|id| self.ids.contains(id)) {
            return true;
        }
        if !self.classes.is_empty() {
            match el.attr("class") {
                Some(list) if el.lists_classes() => {
                    if list.split_ascii_whitespace().any(|c| self.classes.contains(c)) {
                        return true;
                    }
                }
                _ => {
                    if self.classes.iter().any(|c| el.has_class(c)) {
                        return true;
                    }
                }
            }
        }
        if !self.tags.is_empty() && self.tags.contains(&el.tag().to_ascii_lowercase()) {
            return true;
        }
        self.attrs.iter().any(|a| el.attr(a).is_some() || (a == "id" && el.id().is_some()))
    }

    fn merge(&mut self, o: &Targets) {
        self.any |= o.any;
        self.depth = self.depth.max(o.depth);
        if self.any {
            // (the names no longer matter)
            self.ids.clear();
            self.classes.clear();
            self.tags.clear();
            self.attrs.clear();
            return;
        }
        self.ids.extend(o.ids.iter().cloned());
        self.classes.extend(o.classes.iter().cloned());
        self.tags.extend(o.tags.iter().cloned());
        self.attrs.extend(o.attrs.iter().cloned());
    }

    /// The elements a rule with subject `c` can match.
    fn of_subject(c: &Compound, depth: u32) -> Targets {
        let mut t = Targets { depth, ..Targets::default() };
        if let Some(id) = &c.id {
            t.ids.insert(id.clone());
        } else if let Some(class) = c.classes.first() {
            t.classes.insert(class.clone());
        } else if let Some(tag) = &c.tag {
            t.tags.insert(tag.to_ascii_lowercase());
        } else if let Some(a) = c.attrs.first() {
            t.attrs.insert(a.name().to_string());
        } else {
            t.any = true;
        }
        t
    }
}

/// What a change of one feature of an element (a class, its id, an
/// attribute, a state) can restyle ([`StyleIndex::invalidation`]).
///
/// [`StyleIndex::invalidation`]: crate::StyleIndex::invalidation
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Invalidation {
    /// The element itself.
    pub own: bool,
    /// Its children that could match (`.a > .b`).
    pub children: Option<Targets>,
    /// Elements below it that could match, at any depth or as deep as
    /// `Targets::depth` says (`.a .b`, `.a > .b > .c`).
    pub descendants: Option<Targets>,
    /// Its later siblings that could match (and, with `depth` above 0,
    /// elements in their subtrees).
    pub siblings: Option<Targets>,
    /// Its ancestors (`:has()`, `:empty`): each one is restyled.
    pub ancestors: bool,
    /// For a child list change: the children that became, or stopped
    /// being, the first child (`:first-child`); `Some(true)`: with their
    /// subtrees (the pseudo-class is left of a combinator).
    pub first_child: Option<bool>,
    /// The same for the last child (`:last-child`).
    pub last_child: Option<bool>,
    /// Unknown: restyle the element and its whole subtree.
    pub subtree: bool,
}

impl Invalidation {
    /// True when the change restyles nothing.
    pub fn is_empty(&self) -> bool {
        !self.own && self.children.is_none() && self.descendants.is_none() && self.siblings.is_none() && !self.ancestors && self.first_child.is_none() && self.last_child.is_none() && !self.subtree
    }

    /// Add what `o` restyles.
    pub fn merge(&mut self, o: &Invalidation) {
        self.own |= o.own;
        self.ancestors |= o.ancestors;
        self.subtree |= o.subtree;
        let either = |a: Option<bool>, b: Option<bool>| match (a, b) {
            (None, x) | (x, None) => x,
            (Some(a), Some(b)) => Some(a || b),
        };
        self.first_child = either(self.first_child, o.first_child);
        self.last_child = either(self.last_child, o.last_child);
        for (mine, theirs) in [(&mut self.children, &o.children), (&mut self.descendants, &o.descendants), (&mut self.siblings, &o.siblings)] {
            match (mine.as_mut(), theirs) {
                (_, None) => {}
                (Some(m), Some(t)) => m.merge(t),
                (None, Some(t)) => *mine = Some(t.clone()),
            }
        }
    }
}

/// A change to an element that selectors can see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change<'a> {
    /// The class was added or taken away.
    Class(&'a str),
    /// The element got this id, or lost it.
    Id(&'a str),
    /// The attribute was set, changed or removed.
    Attr(&'a str),
    /// These `state::*` bits changed.
    State(u32),
    /// The element's child list changed (the result is about its children
    /// and itself).
    Children,
}

/// Where a compound stands in a selector, seen from the subject.
enum Rel {
    Subject,
    /// Left of descendant or child combinators only: the subject is below,
    /// at most `depth` levels down.
    Ancestor { depth: u32 },
}

fn relation(sel: &Selector, k: usize) -> Rel {
    let last = sel.parts.len() - 1;
    if k == last {
        return Rel::Subject;
    }
    let mut depth = 0u32;
    for c in &sel.combinators[k..last] {
        match c {
            Combinator::Descendant => depth = u32::MAX,
            Combinator::Child => depth = depth.saturating_add(1),
        }
    }
    Rel::Ancestor { depth }
}

/// Positions in a parent's child list matter to some rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Structure {
    /// `:first-child` somewhere: restyle the children of a parent whose
    /// child list changed that became or stopped being the first; with
    /// their subtrees (`Some(true)`) when it is not in a subject.
    pub first: Option<bool>,
    /// The same for `:last-child`.
    pub last: Option<bool>,
    /// Restyle the parent and its ancestors.
    pub parents: bool,
}

/// The state bit of a dynamic pseudo-class (0 for structural ones).
pub(crate) fn state_bit(p: &PseudoClass) -> u32 {
    use crate::state;
    match p {
        PseudoClass::Hover => state::HOVER,
        PseudoClass::Active => state::ACTIVE,
        PseudoClass::Focus => state::FOCUS,
        PseudoClass::FocusVisible => state::FOCUS_VISIBLE,
        PseudoClass::Disabled => state::DISABLED,
        PseudoClass::Checked => state::CHECKED,
        PseudoClass::Loading => state::LOADING,
        PseudoClass::DropTarget => state::DROP_TARGET,
        PseudoClass::Valid => state::VALID,
        PseudoClass::Invalid => state::INVALID,
        PseudoClass::UserInvalid => state::USER_INVALID,
        PseudoClass::FirstChild | PseudoClass::LastChild | PseudoClass::Root => 0,
    }
}

/// The invalidation sets of all rules, by feature.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sets {
    classes: FastMap<String, Invalidation>,
    ids: FastMap<String, Invalidation>,
    attrs: FastMap<String, Invalidation>,
    /// Every compound that uses a dynamic state (:hover, :active, ...),
    /// with those pseudo-classes taken out, the state bits it uses, and
    /// what a change of them restyles. A state change matters only where
    /// one of these compounds matches the element.
    states: Vec<(Compound, u32, Invalidation)>,
    structure: Structure,
}

impl Sets {
    /// Note where the features of `sel` appear.
    pub(crate) fn add(&mut self, sel: &Selector) {
        let Some(last) = sel.parts.last() else { return };
        // `::part()`: the compounds match the component node, the rule
        // styles a node inside it; not worth following
        let part = last.part.is_some();
        for (k, c) in sel.parts.iter().enumerate() {
            let inv = if part {
                Invalidation { subtree: true, ..Invalidation::default() }
            } else {
                match relation(sel, k) {
                    Rel::Subject => Invalidation { own: true, ..Invalidation::default() },
                    Rel::Ancestor { depth: 1 } => Invalidation { children: Some(Targets::of_subject(last, 1)), ..Invalidation::default() },
                    Rel::Ancestor { depth } => Invalidation { descendants: Some(Targets::of_subject(last, depth)), ..Invalidation::default() },
                }
            };
            for class in &c.classes {
                self.classes.entry(class.clone()).or_default().merge(&inv);
            }
            if let Some(id) = &c.id {
                self.ids.entry(id.clone()).or_default().merge(&inv);
            }
            for a in &c.attrs {
                self.attrs.entry(a.name().to_string()).or_default().merge(&inv);
            }
            let mut bits = 0;
            for p in &c.pseudo {
                bits |= state_bit(p);
                match p {
                    PseudoClass::FirstChild | PseudoClass::LastChild => {
                        let subtrees = part || !matches!(relation(sel, k), Rel::Subject);
                        let s = if *p == PseudoClass::FirstChild { &mut self.structure.first } else { &mut self.structure.last };
                        *s = Some(s.unwrap_or(false) || subtrees);
                    }
                    // (a node only becomes or stops being the root when it
                    // is attached or taken out, and then it is restyled whole)
                    PseudoClass::Root => {}
                    PseudoClass::Hover
                    | PseudoClass::Active
                    | PseudoClass::Focus
                    | PseudoClass::FocusVisible
                    | PseudoClass::Disabled
                    | PseudoClass::Checked
                    | PseudoClass::DropTarget
                    | PseudoClass::Valid
                    | PseudoClass::Invalid
                    | PseudoClass::UserInvalid
                    | PseudoClass::Loading => {}
                }
            }
            if bits != 0 {
                let mut plain = c.clone();
                plain.pseudo.retain(|p| state_bit(p) == 0);
                self.states.push((plain, bits, inv));
            }
        }
    }

    /// Add to `out` what `change` of `el` can restyle.
    pub(crate) fn invalidation<E: Element>(&self, el: E, change: Change, out: &mut Invalidation) {
        let found = match change {
            Change::Class(c) => self.classes.get(c),
            Change::Id(id) => self.ids.get(id),
            Change::Attr(a) => self.attrs.get(a),
            Change::State(bits) => {
                for (c, b, inv) in &self.states {
                    if b & bits != 0 && crate::selector::compound_matches(c, el) {
                        out.merge(inv);
                    }
                }
                None
            }
            Change::Children => {
                let s = self.structure;
                out.merge(&Invalidation { first_child: s.first, last_child: s.last, ..Invalidation::default() });
                if s.parents {
                    out.own = true;
                    out.ancestors = true;
                }
                None
            }
        };
        if let Some(inv) = found {
            out.merge(inv);
        }
    }

    /// True if a change of the `bits` states of `el` can change any style.
    pub(crate) fn reacts_to_state<E: Element>(&self, el: E, bits: u32) -> bool {
        self.states.iter().any(|(c, b, _)| b & bits != 0 && crate::selector::compound_matches(c, el))
    }
}
