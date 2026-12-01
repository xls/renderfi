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
/// combinators; `:is()` and the like are not looked into); unused ones are 0. Ids first, then classes, then tags:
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
        let c = &sel.parts[k];
        // left of `+` or `~`: a sibling of what is right of it, not above
        // it (but what is above that sibling is above the element too)
        let sibling = match sel.combinators[k] {
            Combinator::Descendant | Combinator::Child => false,
            Combinator::NextSibling | Combinator::SubsequentSibling => true,
        };
        if c.host || sibling {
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
    /// Its later siblings that could match (`+`, `~`) and, with `depth`
    /// above 0, elements in their subtrees.
    pub siblings: Option<Targets>,
    /// Every sibling, before and after (`:nth-child(... of S)` counts the
    /// siblings that match S); `Some(true)`: with their subtrees.
    pub all_siblings: Option<bool>,
    /// `:has()`: the numbers of the `:has()` arguments that can see the
    /// change (see [`HasRule`] and `StyleIndex::has_rules`), sorted. Each
    /// one says where its subjects are and what to restyle at them.
    pub has: Vec<u32>,
    /// For a child list change: the children that became, or stopped
    /// being, the first child (`:first-child`); `Some(true)`: with their
    /// subtrees (the pseudo-class is left of a combinator).
    pub first_child: Option<bool>,
    /// The same for the last child (`:last-child`).
    pub last_child: Option<bool>,
    /// For a child list change: every child (`:nth-child()`, the `-of-type`
    /// forms); `Some(true)`: with their subtrees.
    pub all_children: Option<bool>,
    /// The children `all_children` is about: those that could match a
    /// compound with `:nth-child()` or an `-of-type` form (`.row` for
    /// `.row:nth-child(even)`). Set whenever `all_children` is.
    pub nth_children: Option<Targets>,
    /// A rule counts the children from the end (`:nth-last-child()`,
    /// `:last-of-type`, `:only-of-type`): the children before a change
    /// follow it too. False: `all_children` is about the children from
    /// the first change on, the ones before keep their numbers.
    pub nth_from_end: bool,
    /// For a child list change: the children after a child that was added
    /// or removed that could match (`.a + .b`, `.a ~ .b`: a new `.a`
    /// changes the `.b` after it) and, with `depth` above 0, elements in
    /// their subtrees.
    pub later_children: Option<Targets>,
    /// How many children after the changed one `later_children` is about:
    /// 1 when the rules only use `+`, `u32::MAX` with a `~`.
    pub later_reach: u32,
    /// Restyle the element and its whole subtree (what is not followed
    /// more closely).
    pub subtree: bool,
    /// The parent of the element (`::backdrop`: the backdrop around it).
    pub parent: bool,
}

/// One argument of a `:has()` in the rules: which elements it is on (the
/// subjects), where they are seen from an element the argument can match,
/// which elements the argument can match at all, and what changes when a
/// subject starts or stops matching.
#[derive(Clone, Debug, PartialEq)]
pub struct HasRule {
    /// The compound the `:has()` is in, cut down (see `cascade::cut_down`).
    subject: Compound,
    /// Subjects are also before the element and before each element
    /// above it (`+` or `~` in the `:has()`).
    pub siblings: bool,
    /// How many levels above an element of the argument a subject can
    /// be: 1 for `:has(> .a)` (the parent), `u32::MAX` when a descendant
    /// combinator is in the way.
    pub up: u32,
    /// The argument looks only at the children of the subject, or at its
    /// siblings (`:has(> .a)`, `:has(~ .a)`): what is below a child that
    /// was added or removed does not count.
    pub shallow: bool,
    /// What to restyle at each subject found, as if a feature of the
    /// subject changed: the subject itself when the `:has()` is in the
    /// subject of its rule, else the elements the rest of the rule reaches
    /// (`#hud:has(> .overlay) .crosshair`: the crosshairs below it).
    pub at_subject: Invalidation,
    /// The tag, id, classes and attributes of each compound of the
    /// argument: an element that is added or removed can change the
    /// `:has()` only when it fits one of them. None: any element can (the argument counts
    /// siblings or children, or looks at the next sibling).
    arg: Option<Vec<Compound>>,
}

impl HasRule {
    fn new(subject: &Compound, r: &crate::Relative, at_subject: Invalidation) -> HasRule {
        let sibling = |c: &Combinator| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling);
        let all = || std::iter::once(&r.first).chain(&r.selector.combinators);
        // what a new or a removed element changes without matching itself:
        // positions and counts, and what is next to what
        let mut counts = all().any(|c| *c == Combinator::NextSibling);
        r.selector.visit(&mut |c| {
            counts |= c.host || c.part.is_some() || c.generated.is_some();
            counts |= c.pseudo.iter().any(|p| {
                use PseudoClass::*;
                matches!(p, Nth(_) | FirstChild | LastChild | OnlyChild | FirstOfType | LastOfType | OnlyOfType | Empty | Has(_))
            });
        });
        let feature = |c: &Compound| Compound { tag: c.tag.clone(), id: c.id.clone(), classes: c.classes.clone(), attrs: c.attrs.clone(), ..Compound::default() };
        HasRule {
            subject: crate::cascade::cut_down(subject),
            siblings: all().any(sibling),
            up: levels_up(r.first, &r.selector),
            shallow: r.first != Combinator::Descendant && r.selector.combinators.iter().all(sibling),
            at_subject,
            arg: (!counts).then(|| r.selector.parts.iter().map(feature).collect()),
        }
    }

    /// True if `el` can be a subject: the compound the `:has()` is in
    /// fits it (its tag, id, classes and attributes; not its states).
    pub fn is_subject<E: Element>(&self, el: E) -> bool {
        crate::selector::compound_matches(&self.subject, el)
    }

    /// [`HasRule::up`] counted from the element whose child list changed
    /// (the changed elements are one level below it). 0: only that element.
    pub fn up_from_parent(&self) -> u32 {
        if self.up == u32::MAX { u32::MAX } else { self.up.saturating_sub(1) }
    }

    /// True if an element with this tag, id and class list, when it is
    /// added to or removed from the tree, can change what the `:has()`
    /// says. False for `:has(> .overlay)` and an element without the
    /// class `overlay`.
    pub fn could_match(&self, tag: &str, id: Option<&str>, classes: Option<&str>) -> bool {
        self.could_match_with(tag, id, classes, &|_| true)
    }

    /// [`HasRule::could_match`] for an element whose attributes are known
    /// too: `has_attr(name)` says whether it has the attribute `name` (it
    /// may say yes for one it does not have). `:has([data-x])` then
    /// passes over an element without `data-x`.
    pub fn could_match_with(&self, tag: &str, id: Option<&str>, classes: Option<&str>, has_attr: &dyn Fn(&str) -> bool) -> bool {
        let Some(arg) = &self.arg else { return true };
        arg.iter().any(|c| {
            c.tag.as_ref().is_none_or(|t| t.eq_ignore_ascii_case(tag))
                && c.id.as_ref().is_none_or(|i| id == Some(i.as_str()))
                && c.classes.iter().all(|class| classes.is_some_and(|list| list.split_ascii_whitespace().any(|x| x == class)))
                && c.attrs.iter().all(|a| has_attr(a.name()))
        })
    }
}

/// How many levels above an element in a `:has()` argument the subject
/// can be (see `HasRule::up`).
fn levels_up(first: Combinator, sel: &Selector) -> u32 {
    std::iter::once(&first).chain(&sel.combinators).fold(0u32, |n, c| match c {
        Combinator::Child => n.saturating_add(1),
        Combinator::Descendant => u32::MAX,
        Combinator::NextSibling | Combinator::SubsequentSibling => n,
    })
}

impl Invalidation {
    /// True when the change restyles nothing.
    pub fn is_empty(&self) -> bool {
        *self == Invalidation::default()
    }

    /// Only the element itself.
    fn just_own() -> Invalidation {
        Invalidation { own: true, ..Invalidation::default() }
    }

    fn is_own(&self) -> bool {
        *self == Invalidation::just_own()
    }

    /// What cannot be followed more closely: the element, everything
    /// below it, and the siblings after it with their subtrees.
    fn unknown() -> Invalidation {
        Invalidation { subtree: true, siblings: Some(Targets { any: true, depth: u32::MAX, ..Targets::default() }), ..Invalidation::default() }
    }

    /// Add what `o` restyles.
    pub fn merge(&mut self, o: &Invalidation) {
        let either = |a: Option<bool>, b: Option<bool>| match (a, b) {
            (None, x) | (x, None) => x,
            (Some(a), Some(b)) => Some(a || b),
        };
        self.own |= o.own;
        self.subtree |= o.subtree;
        self.parent |= o.parent;
        self.first_child = either(self.first_child, o.first_child);
        self.last_child = either(self.last_child, o.last_child);
        self.all_children = either(self.all_children, o.all_children);
        self.nth_from_end |= o.nth_from_end;
        self.all_siblings = either(self.all_siblings, o.all_siblings);
        self.later_reach = self.later_reach.max(o.later_reach);
        if !o.has.is_empty() {
            self.has.extend_from_slice(&o.has);
            self.has.sort_unstable();
            self.has.dedup();
        }
        for (mine, theirs) in [(&mut self.children, &o.children), (&mut self.descendants, &o.descendants), (&mut self.siblings, &o.siblings), (&mut self.later_children, &o.later_children), (&mut self.nth_children, &o.nth_children)] {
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
    /// and itself). It leaves `:has()` out: ask each of
    /// `StyleIndex::has_rules` whether an added or removed child can
    /// match its argument ([`HasRule::could_match`]).
    Children,
    /// The element's own text came or went ([`crate::Element::has_text`]):
    /// what `:empty` sees.
    Text,
}

/// What a change of a feature in compound `k` of `sel` restyles, seen
/// from the element that compound is about.
fn position(sel: &Selector, k: usize) -> Invalidation {
    let last = sel.parts.len() - 1;
    let subject = &sel.parts[last];
    // `::backdrop`: the rule styles the backdrop around the element the
    // last compound matches
    if subject.generated == Some(crate::Generated::Backdrop) {
        return if k == last { Invalidation { parent: true, ..Invalidation::default() } } else { Invalidation { parent: true, ..Invalidation::unknown() } };
    }
    // `::part()`, `::before`, `::after`: the rule styles a node inside or
    // under the element the last compound matches. (`::first-line` and
    // `::first-letter` style the text of that element itself.)
    if subject.part.is_some() || subject.generated.is_some_and(|g| !g.is_text_part()) {
        return Invalidation::unknown();
    }
    if k == last {
        return Invalidation::just_own();
    }
    let chain = &sel.combinators[k..last];
    let sibling = |c: &Combinator| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling);
    // how deep below the reference the subject can be
    let depth = |chain: &[Combinator]| {
        let mut d = 0u32;
        for c in chain {
            match c {
                Combinator::Descendant => return u32::MAX,
                Combinator::Child => d = d.saturating_add(1),
                // (a sibling of a node below is below too)
                Combinator::NextSibling | Combinator::SubsequentSibling => {}
            }
        }
        d
    };
    if sibling(&chain[0]) {
        let d = depth(&chain[1..]);
        return Invalidation { siblings: Some(Targets::of_subject(subject, d)), ..Invalidation::default() };
    }
    match depth(chain) {
        1 => Invalidation { children: Some(Targets::of_subject(subject, 1)), ..Invalidation::default() },
        d => Invalidation { descendants: Some(Targets::of_subject(subject, d)), ..Invalidation::default() },
    }
}

/// Positions in a parent's child list matter to some rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Structure {
    /// `:first-child` (and `:only-child`): restyle the children of a
    /// parent whose child list changed that became or stopped being the
    /// first; with their subtrees (`Some(true)`) when it is not in a subject.
    pub first: Option<bool>,
    /// The same for `:last-child`.
    pub last: Option<bool>,
    /// `:nth-child()` and the `-of-type` forms: every child.
    pub all: Option<bool>,
    /// The children that could match a compound with one of them, and
    /// whether one of them counts from the end (see
    /// `Invalidation::nth_children` and `nth_from_end`).
    pub all_of: Option<Targets>,
    pub all_from_end: bool,
    /// `:empty`: what the parent's emptiness restyles, at the parent.
    pub parent: Invalidation,
    /// `+` and `~`: the elements right of them that a new or a removed
    /// element left of them can change (and how deep below those), and
    /// how many siblings after it (see `Invalidation::later_reach`).
    pub siblings: Option<Targets>,
    pub sibling_reach: u32,
}

/// The invalidation sets of all rules, by feature.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sets {
    classes: FastMap<String, Invalidation>,
    ids: FastMap<String, Invalidation>,
    attrs: FastMap<String, Invalidation>,
    /// Every compound that uses a dynamic state (:hover, :active, ...),
    /// cut down (see `cascade::cut_down`), the state bits it uses, and
    /// what a change of them restyles. A state change matters only where
    /// one of these compounds matches the element.
    states: Vec<(Compound, u32, Invalidation)>,
    structure: Structure,
    /// Every `:has()` argument of the rules (`Invalidation::has` has
    /// their numbers).
    pub(crate) has_rules: Vec<HasRule>,
}

impl Sets {
    /// Note where the features of `sel` appear.
    pub(crate) fn add(&mut self, sel: &Selector) {
        self.add_with(sel, false, &|inv| inv);
    }

    /// Note the features of `sel`; `wrap` turns what a change restyles,
    /// seen from the subject of `sel`, into what it restyles for the rule
    /// `sel` is part of (`sel` can be inside `:is()`, `:has()` ...).
    /// `same`: the last compound is about the element of a compound noted
    /// already (`:is()`, `:not()`, `:where()`), with its states.
    fn add_with(&mut self, sel: &Selector, same: bool, wrap: &dyn Fn(Invalidation) -> Invalidation) {
        let n = sel.parts.len();
        // the longest run of `+`; a `~` reaches every later sibling
        let mut run = 0u32;
        for c in &sel.combinators {
            run = match c {
                Combinator::NextSibling => run + 1,
                Combinator::SubsequentSibling => u32::MAX,
                Combinator::Descendant | Combinator::Child => 0,
            };
            self.structure.sibling_reach = self.structure.sibling_reach.max(run);
            if run == u32::MAX {
                break;
            }
        }
        for (k, c) in sel.parts.iter().enumerate() {
            let inv = wrap(position(sel, k));
            // left of a `+` or `~`: an element like this one that comes or
            // goes changes the siblings after it
            if matches!(sel.combinators.get(k), Some(Combinator::NextSibling | Combinator::SubsequentSibling))
                && let Some(t) = &inv.siblings
            {
                match &mut self.structure.siblings {
                    Some(mine) => mine.merge(t),
                    None => self.structure.siblings = Some(t.clone()),
                }
            }
            for class in &c.classes {
                self.classes.entry(class.clone()).or_default().merge(&inv);
            }
            if let Some(id) = &c.id {
                self.ids.entry(id.clone()).or_default().merge(&inv);
            }
            for a in &c.attrs {
                self.attrs.entry(a.name().to_string()).or_default().merge(&inv);
            }
            let bits = c.pseudo.iter().map(crate::cascade::state_bit).fold(0, |a, b| a | b);
            if bits != 0 && !(same && k + 1 == n) {
                self.states.push((crate::cascade::cut_down(c), bits, inv.clone()));
            }
            // (a pseudo-class not in the subject: the subtree of what it is about)
            let subtrees = !inv.is_own();
            let note = |s: &mut Option<bool>| *s = Some(s.unwrap_or(false) || subtrees);
            // a selector inside the compound: a change seen from the element
            // the compound is about is what `inv` says; seen from elsewhere,
            // follow it only when this compound is the subject
            let inner = |x: Invalidation| if x.is_own() { inv.clone() } else if inv.is_own() { x } else { Invalidation::unknown() };
            // the compound counts its place among the children: from the end?
            let mut counts: Option<bool> = None;
            for p in &c.pseudo {
                match p {
                    PseudoClass::FirstChild => note(&mut self.structure.first),
                    PseudoClass::LastChild => note(&mut self.structure.last),
                    PseudoClass::OnlyChild => {
                        note(&mut self.structure.first);
                        note(&mut self.structure.last);
                    }
                    PseudoClass::FirstOfType | PseudoClass::LastOfType | PseudoClass::OnlyOfType => {
                        note(&mut self.structure.all);
                        counts = Some(counts.unwrap_or(false) || !matches!(p, PseudoClass::FirstOfType));
                    }
                    PseudoClass::Empty => self.structure.parent.merge(&inv),
                    // (an attribute above: the engine restyles the subtree of a node whose dir, lang or href changes)
                    PseudoClass::Dir(_) | PseudoClass::Lang(_) | PseudoClass::AnyLink | PseudoClass::Visited | PseudoClass::Target => {}
                    PseudoClass::Nth(nth) => {
                        note(&mut self.structure.all);
                        counts = Some(counts.unwrap_or(false) || nth.last);
                        if let Some(of) = &nth.of {
                            // what the siblings count changed: all of them
                            let all = Some(subtrees);
                            let counted = |x: Invalidation| {
                                let mut out = inner(x);
                                out.all_siblings = all;
                                out
                            };
                            of.iter().for_each(|s| self.add_with(s, false, &counted));
                        }
                    }
                    PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => list.iter().for_each(|s| self.add_with(s, true, &inner)),
                    // a word of the `states` attribute: like an attribute
                    PseudoClass::State(_) => self.attrs.entry("states".to_string()).or_default().merge(&inv),
                    // the root and the limit of `@scope` are the element or
                    // above it: a change there restyles the subtree below
                    PseudoClass::InScope(s) => {
                        let below = |_: Invalidation| if inv.is_own() { Invalidation { subtree: true, ..Invalidation::default() } } else { Invalidation::unknown() };
                        s.root.iter().chain(&s.limit).for_each(|x| self.add_with(x, false, &below));
                    }
                    PseudoClass::Has(list) => {
                        // what a subject that starts or stops matching restyles
                        // (a `:has()` inside another one: not followed)
                        let at_subject = if inv.has.is_empty() { inv.clone() } else { Invalidation::unknown() };
                        for r in list {
                            let rule = HasRule::new(c, r, at_subject.clone());
                            let number = match self.has_rules.iter().position(|x| *x == rule) {
                                Some(i) => i,
                                None => {
                                    self.has_rules.push(rule);
                                    self.has_rules.len() - 1
                                }
                            } as u32;
                            // anything inside: the subjects above (or before)
                            let up = move |_: Invalidation| Invalidation { has: vec![number], ..Invalidation::default() };
                            self.add_with(&r.selector, false, &up);
                        }
                    }
                    // (a node only becomes or stops being the root when it
                    // is attached or taken out, and then it is restyled whole)
                    PseudoClass::Root => {}
                    PseudoClass::Hover
                    | PseudoClass::Active
                    | PseudoClass::Focus
                    | PseudoClass::FocusVisible
                    | PseudoClass::FocusWithin
                    | PseudoClass::Disabled
                    | PseudoClass::Enabled
                    | PseudoClass::ReadWrite
                    | PseudoClass::ReadOnly
                    | PseudoClass::Checked
                    | PseudoClass::DropTarget
                    | PseudoClass::Dragging
                    | PseudoClass::Valid
                    | PseudoClass::Invalid
                    | PseudoClass::UserInvalid
                    | PseudoClass::Loading
                    | PseudoClass::Broken
                    | PseudoClass::Exiting
                    | PseudoClass::Starting
                    | PseudoClass::Form(_)
                    | PseudoClass::PlaceholderShown => {}
                }
            }
            // (the children such a compound can match: the others keep
            // their styles when the child list changes)
            if let Some(from_end) = counts {
                let t = Targets::of_subject(c, 0);
                match &mut self.structure.all_of {
                    Some(mine) => mine.merge(&t),
                    None => self.structure.all_of = Some(t),
                }
                self.structure.all_from_end |= from_end;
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
            Change::Text => {
                out.merge(&self.structure.parent);
                None
            }
            Change::Children => {
                let s = &self.structure;
                out.merge(&Invalidation { first_child: s.first, last_child: s.last, all_children: s.all, nth_children: s.all_of.clone(), nth_from_end: s.all_from_end, later_children: s.siblings.clone(), later_reach: s.sibling_reach, ..s.parent.clone() });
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
