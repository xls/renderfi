//! Rule index, cascade and `var()` substitution.



use crate::invalidation::{AncestorFilter, Sets, ancestor_hashes};
use crate::selector::matches;
use crate::{Cascaded, Combinator, Compound, Declaration, Element, MatchedRule, Media, PseudoClass, Reach, Selector, Stylesheet, Vars, state};

use rf_util::FastMap as FxMap;

#[derive(Clone, Debug)]
pub(crate) struct IndexedRule {
    declarations: Vec<Declaration>,
    /// The viewport part of the rule's `@media` (the rest was decided
    /// when the index was made).
    media: Option<Media>,
    has_important: bool,
    /// The rule sets a logical property of the box (`padding-block`,
    /// `inline-size`, ...): see [`box_order`].
    has_logical: bool,
    /// What the rule's values read of the parent's variables.
    reads: VarReads,
    /// Where the rule is: (sheet index, rule index in that sheet).
    origin: (u32, u32),
    /// `Stylesheet::scope` of the rule's sheet.
    scope: u32,
    /// The rule's `@container` query: its number in `Index::containers`.
    container: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    selector: Selector,
    rule: u32,
    /// Sort key: the layer (see `layer`), then the specificity (8 bits per
    /// part, clamped like browsers do), then the rule's source order.
    key: u64,
    /// Names some ancestor must have (see `AncestorFilter`); 0 = none.
    ancestors: [u32; 4],
    /// Names that some element of the document must have for the
    /// selector to match anything (see `needs`), as their hashes
    /// (`crate::name_hash`): a rule that is asked reads no text.
    needs: Box<[u32]>,
    /// Of a volatile entry: what the stable inputs decide of its selector
    /// (see `stable_part`). An element that does not match this does not
    /// match the selector. None: every element can.
    gate: Option<Box<Selector>>,
}

/// Up to six names (ids, attributes, classes, then tags) that some element
/// of the document must have for `sel` to match anything: those of its
/// compounds, and of a `:has()`, `:is()` or `:where()` with one argument.
/// The sheets of a large app have rules for every screen; on one screen
/// most of them need a class that no node has
/// ([`Element::document_may_have`]), and are not tested at all.
/// The names a selector needs (see `needs`).
type Needs = Box<[(crate::Name, Box<str>)]>;

fn need_hashes(sel: &Selector) -> Box<[u32]> {
    needs(sel).iter().map(|(kind, name)| crate::name_hash(*kind, name)).collect()
}

fn needs(sel: &Selector) -> Needs {
    use crate::Name;
    fn walk(sel: &Selector, out: &mut [Vec<Box<str>>; 4], depth: usize) {
        for c in &sel.parts {
            if let Some(id) = &c.id {
                out[0].push(id.as_str().into());
            }
            // (`class` and `id` as attributes are the class list and the id)
            out[1].extend(c.attrs.iter().map(|a| a.name()).filter(|n| !matches!(*n, "class" | "id")).map(Into::into));
            out[2].extend(c.classes.iter().map(|c| c.as_str().into()));
            if let Some(tag) = &c.tag {
                out[3].push(tag.as_str().into());
            }
            if depth >= 3 {
                continue;
            }
            for p in &c.pseudo {
                match p {
                    PseudoClass::Has(list) if list.len() == 1 => walk(&list[0].selector, out, depth + 1),
                    PseudoClass::Is(list) | PseudoClass::Where(list) if list.len() == 1 => walk(&list[0], out, depth + 1),
                    _ => {}
                }
            }
        }
    }
    let mut found: [Vec<Box<str>>; 4] = Default::default();
    walk(sel, &mut found, 0);
    let kinds = [Name::Id, Name::Attr, Name::Class, Name::Tag];
    let mut out: Vec<(Name, Box<str>)> = Vec::new();
    for (kind, names) in kinds.into_iter().zip(found) {
        for n in names {
            if out.len() < 6 && !out.iter().any(|(k, x)| *k == kind && *x == n) {
                out.push((kind, n));
            }
        }
    }
    out.into()
}

/// Entry numbers by the last compound of their selector.
#[derive(Clone, Debug, Default)]
struct Buckets {
    by_id: FxMap<String, Vec<u32>>,
    by_class: FxMap<String, Vec<u32>>,
    by_tag: FxMap<String, Vec<u32>>,
    universal: Vec<u32>,
    /// `::part(name)` rules: they style a node inside a component, so the
    /// buckets above (by the compound of the component) do not find them.
    parts: Vec<u32>,
}

/// What an entry is filed under in `Buckets`.
enum Key {
    Id(String),
    Class(String),
    Tag(String),
}

impl Key {
    fn of(c: &Compound) -> Option<Key> {
        let id = c.id.clone().map(Key::Id);
        id.or_else(|| c.classes.first().cloned().map(Key::Class)).or_else(|| c.tag.clone().map(Key::Tag))
    }

    fn list<'a>(&self, b: &'a mut Buckets) -> &'a mut Vec<u32> {
        match self {
            Key::Id(id) => b.by_id.entry(id.clone()).or_default(),
            Key::Class(class) => b.by_class.entry(class.clone()).or_default(),
            Key::Tag(tag) => b.by_tag.entry(tag.clone()).or_default(),
        }
    }
}

/// For a compound with no id, class or tag of its own: the names of an
/// `:is()` or `:where()` in it, when each of its arguments ends in a
/// compound with a name (`:is(ul, ol .x, #a)`: `ul`, `.x`, `#a`). An
/// element that the compound matches has one of them. None: there is no
/// such pseudo-class (the entry is asked of every element).
fn keys_of_is(c: &Compound) -> Option<Vec<Key>> {
    c.pseudo.iter().find_map(|p| match p {
        PseudoClass::Is(list) | PseudoClass::Where(list) if !list.is_empty() => list.iter().map(|s| s.parts.last().filter(|c| c.part.is_none() && c.generated.is_none() && !c.host).and_then(Key::of)).collect::<Option<Vec<Key>>>(),
        _ => None,
    })
}

impl Buckets {
    /// Every entry in the buckets.
    fn all(&self) -> impl Iterator<Item = &u32> {
        self.by_id.values().chain(self.by_class.values()).chain(self.by_tag.values()).flatten().chain(&self.universal).chain(&self.parts)
    }

    fn is_empty(&self) -> bool {
        self.by_id.is_empty() && self.by_class.is_empty() && self.by_tag.is_empty() && self.universal.is_empty() && self.parts.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Index {
    rules: Vec<IndexedRule>,
    entries: Vec<Entry>,
    /// The entries whose match depends only on what [`crate::StableInputs`]
    /// lists, for the element and its ancestors.
    stable: Buckets,
    /// The others: they look at siblings, at children, at sizes or at
    /// text (see `volatile`).
    volatile: Buckets,
    /// What the stable entries read of an element.
    pub(crate) inputs: crate::StableInputs,
    /// What a change of a class, id, attribute or state can restyle.
    pub(crate) sets: Sets,
    /// Every state bit some selector uses.
    pub(crate) state_bits: u32,
    /// Which selectors reach past an element's own subtree.
    pub(crate) reach: Reach,
    /// Every compound with a `:has()`, cut down (see `cut_down`).
    has_subjects: Vec<Compound>,
    /// See `generated_reads_styles`.
    generated_reads: bool,
    /// Every compound with a state that stands left of a `+` or `~`, cut
    /// down (see `cut_down`).
    sibling_sources: Vec<Compound>,
    /// The `@container` queries of the rules.
    pub(crate) containers: Vec<crate::ContainerQuery>,
    /// A query of `containers` asks `style()` (see `has_style_queries`).
    style_queries: bool,
    /// Some rule is in an `@layer`.
    has_layers: bool,
    /// The `::before` rules, then the `::after` rules (entry numbers).
    generated: [Buckets; 2],
    /// The `::first-line` rules, the `::first-letter` rules and the
    /// `::placeholder` rules (entry numbers, see `text_slot`). They are in
    /// no bucket: no node is made for them.
    text_pseudo: [Vec<u32>; 3],
    /// The custom properties `@property` gives a syntax other than `*`.
    typed: FxMap<String, crate::Syntax>,
    /// Every custom property an `@property` registers: (it inherits, its
    /// initial value). For `initial`, `unset` and `revert` on it.
    registered: FxMap<String, (bool, Option<String>)>,
    /// Some declaration uses a container unit (`cqw`, ...): a container's
    /// size counts, not only what its queries say.
    pub(crate) cq_units: bool,
    /// Some declaration is a `counter-*` property, or a `content` with
    /// `counter()`, `counters()` or a quote keyword.
    pub(crate) counters: bool,
    /// The `@counter-style` rules of the sheets.
    pub(crate) counter_styles: crate::CounterStyles,
    /// The engine's check of their values (see `StyleIndex::check_values`).
    /// None: values are not checked.
    pub(crate) values: Option<crate::ValueCheck>,
    /// The `media()` and `supports()` conditions of the `if()`s.
    conds: std::sync::Arc<ValueConds>,
    /// The rules for the elements inside SVG pictures (see
    /// `reaches_into_svg`): (selector, sort key, rule number).
    shape_rules: ShapeRules,
}

/// The properties a page rule can give an element inside an SVG picture:
/// the presentation properties, `display`, `visibility`, `opacity`, the
/// transform with its box and origin, and what moves them (`transition`,
/// `animation` and their longhands). Custom properties (`--name`) reach the
/// elements too.
pub const SHAPE_PROPERTIES: [&str; 58] = [
    "fill",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "fill-opacity",
    "fill-rule",
    "clip-rule",
    "paint-order",
    "opacity",
    "color",
    "visibility",
    "display",
    "stop-color",
    "stop-opacity",
    "transform",
    "transform-box",
    "transform-origin",
    "transition",
    "transition-property",
    "transition-duration",
    "transition-timing-function",
    "transition-delay",
    "transition-behavior",
    "animation",
    "animation-name",
    "animation-duration",
    "animation-timing-function",
    "animation-delay",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-play-state",
    "animation-composition",
    "animation-timeline",
    "animation-range-start",
    "animation-range-end",
    "mix-blend-mode",
    "filter",
    "clip-path",
    "mask",
    "marker-start",
    "marker-end",
    "marker-mid",
    "marker",
    "vector-effect",
    "shape-rendering",
    "font",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "letter-spacing",
    "text-anchor",
];

/// A declaration a page rule can give an element of a picture: one of
/// [`SHAPE_PROPERTIES`] or a custom property.
fn for_shapes(name: &str) -> bool {
    name.starts_with("--") || SHAPE_PROPERTIES.contains(&name)
}

/// The properties only SVG has.
const SVG_ONLY: [&str; 15] = ["fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-dasharray", "stroke-dashoffset", "stroke-opacity", "fill-opacity", "fill-rule", "clip-rule", "paint-order", "stop-color", "stop-opacity"];

/// The names of SVG elements that are never nodes of their own (`text`
/// and `image` are node types too, so they do not count).
const SVG_ELEMENTS: [&str; 20] = ["path", "circle", "ellipse", "line", "polyline", "polygon", "rect", "g", "use", "tspan", "textPath", "stop", "linearGradient", "radialGradient", "symbol", "marker", "pattern", "mask", "clipPath", "defs"];

/// Can the selector match an element inside an SVG picture? Its last
/// compound names an SVG element (`.icon circle`), or names no type at
/// all (`.m .hid`, `[data-on] .eye`, `*`): on the web such a rule matches
/// the elements of an inline svg as it matches HTML elements. `text` and
/// `image` are node types too: they reach inside after another compound
/// (`svg text`, `.logo text`), not alone (`text { .. }` is for the text
/// nodes). A type of HTML (`div`, `p`, `svg` itself) never matches inside.
fn reaches_into_svg(sel: &Selector) -> bool {
    let Some(last) = sel.parts.last() else { return false };
    if last.host || last.part.is_some() || last.generated.is_some() {
        return false;
    }
    match last.tag.as_deref() {
        Some("text" | "image") => sel.parts.len() > 1,
        Some(t) => SVG_ELEMENTS.contains(&t),
        None => true,
    }
}

/// The rules for the elements inside SVG pictures, by the last compound
/// of their selector (as the buckets of the nodes): an element looks only
/// at the rules of its id, its classes and its tag, and at the rest.
#[derive(Clone, Debug, Default)]
struct ShapeRules {
    /// (selector, sort key, rule number).
    rules: Vec<(Selector, u64, u32)>,
    by_id: FxMap<String, Vec<u32>>,
    by_class: FxMap<String, Vec<u32>>,
    by_tag: FxMap<String, Vec<u32>>,
    rest: Vec<u32>,
    /// Per rule: the names its selector needs (see `needs`).
    needs: Vec<Needs>,
}

impl ShapeRules {
    fn add(&mut self, sel: Selector, key: u64, rule: u32) {
        self.needs.push(needs(&sel));
        let at = self.rules.len() as u32;
        let last = sel.parts.last().expect("a selector has a compound");
        if let Some(id) = &last.id {
            self.by_id.entry(id.clone()).or_default().push(at);
        } else if let Some(c) = last.classes.first() {
            self.by_class.entry(c.clone()).or_default().push(at);
        } else if let Some(t) = &last.tag {
            self.by_tag.entry(t.clone()).or_default().push(at);
        } else {
            self.rest.push(at);
        }
        self.rules.push((sel, key, rule));
    }
}

/// The selectors whose answer for an svg node (or a node above it) a
/// rule for the shapes inside reads: a change they see restyles the svg
/// node. For `.card:hover circle`: `.card:hover svg` and `svg.card:hover`.
/// `own`: also the svg node itself in the place of a compound without a
/// type (`svg.card:hover`). Without it, a change of the svg node's own
/// classes, attributes and states still restyles it (the engine marks
/// such a node itself), but a change of a sibling before it does not.
fn svg_hosts(sel: &Selector, own: bool) -> Vec<Selector> {
    let svg = || Compound { tag: Some("svg".into()), ..Compound::default() };
    let mut out = Vec::new();
    for j in 0..sel.parts.len() - 1 {
        if !matches!(sel.combinators[j], Combinator::Descendant | Combinator::Child) {
            continue;
        }
        let mut parts = sel.parts[..=j].to_vec();
        let mut combinators = sel.combinators[..j].to_vec();
        if parts[j].tag.as_deref() == Some("svg") || (own && parts[j].tag.is_none()) {
            let mut own = parts.clone();
            own[j].tag = Some("svg".into());
            out.push(Selector { parts: own, combinators: combinators.clone(), specificity: sel.specificity });
        }
        // (after `>` the compound is the svg node or a shape: no node
        // between it and the shapes)
        if sel.combinators[j] == Combinator::Descendant {
            parts.push(svg());
            combinators.push(Combinator::Descendant);
            out.push(Selector { parts, combinators, specificity: sel.specificity });
        }
    }
    out
}

/// The `media()` and `supports()` conditions of the `if()`s in the values
/// of the sheets (`width: if(media(width > 600px): 50%; else: 100%)`).
/// The `supports()` ones are answered when the index is made. The
/// `media()` ones are answered again by `media_state` for each viewport
/// (they are part of its hash, so a new answer restyles every node).
#[derive(Debug, Default)]
pub(crate) struct ValueConds {
    /// The condition as written (`supports(display: grid)`), its answer.
    supports: FxMap<String, bool>,
    /// The condition as written (`media(width > 600px)`), the query, its answer.
    media: Vec<(String, crate::Media, std::sync::atomic::AtomicBool)>,
    /// The settings that are not about the viewport.
    env: crate::MediaEnv,
    /// The viewport of the last `media_state` (f32 bits), for a
    /// `media()` that no sheet has (a `style` attribute).
    viewport: [std::sync::atomic::AtomicU32; 2],
}

/// Byte offset of the next `media(` or `supports(` at or after `from`
/// (outside quotes, not part of a longer name), with the length of the name.
fn find_cond(v: &str, from: usize) -> Option<(usize, usize)> {
    let m = find_fn(v, from, b"media(").map(|i| (i, 6));
    let s = find_fn(v, from, b"supports(").map(|i| (i, 9));
    match (m, s) {
        (Some(a), Some(b)) => Some(if a.0 < b.0 { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// The query of a `media(...)` condition of an `if()` (the text inside).
fn value_media(inner: &str) -> Option<crate::Media> {
    let inner = inner.trim();
    crate::media::parse_media_list(inner, crate::Pos::default()).or_else(|_| crate::media::parse_media_list(&format!("({inner})"), crate::Pos::default())).ok()
}

/// The condition of a `supports(...)` of an `if()` (the text inside).
fn value_supports(inner: &str) -> Option<crate::Supports> {
    let inner = inner.trim();
    let lower = inner.to_ascii_lowercase();
    let cond = if inner.starts_with('(') || lower.starts_with("not ") || lower.starts_with("selector(") { inner.to_string() } else { format!("({inner})") };
    crate::atrule::parse_supports(&cond, crate::Pos::default()).ok()
}

impl ValueConds {
    /// Note the conditions of the `if()`s of `value`.
    fn note(&mut self, value: &str, supports: &dyn Fn(&str, &str) -> bool) {
        if find_fn(value, 0, b"if(").is_none() {
            return;
        }
        let mut i = 0;
        while let Some((at, len)) = find_cond(value, i) {
            let Some((close, _)) = find_close(value, at + len) else { return };
            let text = value[at..=close].trim();
            let inner = &value[at + len..close];
            if len == 6 {
                if !self.media.iter().any(|m| m.0 == text)
                    && let Some(q) = value_media(inner)
                {
                    self.media.push((text.to_string(), q, Default::default()));
                }
            } else if !self.supports.contains_key(text) {
                let reads_selector = |t: &str| crate::selector::parse_selector_list(t, crate::Pos::default()).is_ok();
                let holds = value_supports(inner).is_some_and(|c| c.eval(supports, &reads_selector));
                self.supports.insert(text.to_string(), holds);
            }
            i = close + 1;
        }
    }

    /// Does the condition `text` (`media(...)` or `supports(...)`) hold?
    fn holds(&self, text: &str) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        if let Some(h) = self.supports.get(text) {
            return *h;
        }
        if let Some(m) = self.media.iter().find(|m| m.0 == text) {
            return m.2.load(Relaxed);
        }
        // (a condition no sheet has: a `media()` is asked now, a
        // `supports()` does not hold)
        let lower = text.to_ascii_lowercase();
        let Some(inner) = lower.strip_prefix("media(").and_then(|_| text.get(6..text.len() - 1)) else { return false };
        let viewport = (f32::from_bits(self.viewport[0].load(Relaxed)), f32::from_bits(self.viewport[1].load(Relaxed)));
        value_media(inner).is_some_and(|q| q.matches_env(&self.env, viewport))
    }

    /// Answer the `media()` conditions for `viewport`; their answers go
    /// into the hash `h`.
    fn update(&self, viewport: (f32, f32), h: &mut impl std::hash::Hasher) {
        use std::sync::atomic::Ordering::Relaxed;
        self.viewport[0].store(viewport.0.to_bits(), Relaxed);
        self.viewport[1].store(viewport.1.to_bits(), Relaxed);
        for (_, q, held) in &self.media {
            let now = q.matches_env(&self.env, viewport);
            held.store(now, Relaxed);
            h.write_u8(now as u8);
        }
    }
}

/// The name a condition of an `if()` is asked under, through the lookup
/// of the variables (it cannot be the name of a variable).
const COND: char = '\u{2}';

/// The registered custom properties whose values are checked, and the check.
type Typed<'a> = Option<(&'a FxMap<String, crate::Syntax>, crate::ValueCheck)>;

/// The bits of a sort key that hold the cascade layer (`@layer`): above
/// everything else. Rules in no layer have all of them set.
const LAYER_SHIFT: u32 = 58;
const NO_LAYER: u64 = 63;

/// The name of a layer of sheet number `sheet` among all sheets: a layer
/// without a name is its sheet's own.
fn layer_key(name: &str, sheet: usize) -> String {
    if name.contains('\0') { format!("{name}#{sheet}") } else { name.to_string() }
}

/// The place of every `@layer` of `sheets` in the cascade (0 is the
/// weakest). Layers are ordered as they are first named; the layers
/// inside a layer come before that layer's own rules.
fn layer_ranks(sheets: &[&Stylesheet]) -> FxMap<String, u64> {
    fn add(name: &str, names: &mut Vec<String>) {
        if let Some((parent, _)) = name.rsplit_once('.') {
            add(parent, names);
        }
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    fn emit(parent: Option<&str>, names: &[String], out: &mut FxMap<String, u64>) {
        for n in names.iter().filter(|n| n.rsplit_once('.').map(|p| p.0) == parent) {
            emit(Some(n), names, out);
            out.insert(n.clone(), (out.len() as u64).min(NO_LAYER - 1));
        }
    }
    let mut names = Vec::new();
    for (s, sheet) in sheets.iter().enumerate() {
        let used = sheet.rules.iter().filter_map(|r| r.at.as_ref()?.layer.as_ref());
        for l in sheet.layers.iter().chain(used) {
            add(&layer_key(l, s), &mut names);
        }
    }
    let mut out = FxMap::default();
    emit(None, &names, &mut out);
    out
}

/// The state bit of a dynamic pseudo-class (0 for structural ones).
pub(crate) fn state_bit(p: &PseudoClass) -> u32 {
    match p {
        PseudoClass::Hover => state::HOVER,
        PseudoClass::Active => state::ACTIVE,
        PseudoClass::Focus => state::FOCUS,
        PseudoClass::FocusVisible => state::FOCUS_VISIBLE,
        PseudoClass::Disabled => state::DISABLED,
        PseudoClass::Checked => state::CHECKED,
        PseudoClass::Loading => state::LOADING,
        PseudoClass::Broken => state::BROKEN,
        PseudoClass::DropTarget => state::DROP_TARGET,
        PseudoClass::Dragging => state::DRAGGING,
        PseudoClass::Valid => state::VALID,
        PseudoClass::Invalid => state::INVALID,
        PseudoClass::UserInvalid => state::USER_INVALID,
        PseudoClass::FocusWithin => state::FOCUS_WITHIN,
        PseudoClass::PlaceholderShown => state::PLACEHOLDER_SHOWN,
        PseudoClass::Enabled => state::DISABLED,
        PseudoClass::ReadWrite | PseudoClass::ReadOnly => state::READ_WRITE,
        PseudoClass::Target => state::TARGET,
        PseudoClass::Exiting => state::EXITING,
        PseudoClass::Starting => state::STARTING,
        PseudoClass::Form(bit) => *bit,
        // the states the selectors inside read on this same element
        PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => same_element_bits(list.iter()),
        PseudoClass::Nth(n) => same_element_bits(n.of.iter().flatten()),
        PseudoClass::State(_) | PseudoClass::InScope(_) => 0,
        PseudoClass::Has(_)
        | PseudoClass::FirstChild
        | PseudoClass::LastChild
        | PseudoClass::Root
        | PseudoClass::OnlyChild
        | PseudoClass::FirstOfType
        | PseudoClass::LastOfType
        | PseudoClass::OnlyOfType
        | PseudoClass::Empty
        | PseudoClass::Dir(_)
        | PseudoClass::Lang(_)
        | PseudoClass::AnyLink
        | PseudoClass::Visited => 0,
    }
}

/// The state bits the last compounds of `list` use: in `:not(.a:hover)`
/// that compound is about the element the `:not()` is on.
fn same_element_bits<'a>(list: impl Iterator<Item = &'a Selector>) -> u32 {
    list.filter_map(|s| s.parts.last()).flat_map(|c| &c.pseudo).map(state_bit).fold(0, |a, b| a | b)
}

/// A compound without what depends on states or on other elements: only
/// the tag, id, classes, attributes and the plain structural
/// pseudo-classes stay. It matches at least what the compound matches in
/// any state.
pub(crate) fn cut_down(c: &Compound) -> Compound {
    let mut c = c.clone();
    c.pseudo.retain(|p| matches!(p, PseudoClass::FirstChild | PseudoClass::LastChild | PseudoClass::Root));
    c
}

impl Index {
    /// Note what the compounds of `sel` (and of the selectors inside its
    /// pseudo-classes) mean for restyling (see also `Sets::add`).
    fn note_selector(&mut self, sel: &Selector) {
        for (i, part) in sel.parts.iter().enumerate() {
            let sibling = matches!(sel.combinators.get(i), Some(Combinator::NextSibling | Combinator::SubsequentSibling));
            self.reach.siblings |= sibling;
            let bits = part.pseudo.iter().map(state_bit).fold(0, |a, b| a | b);
            self.state_bits |= bits;
            if bits != 0 && sibling {
                self.sibling_sources.push(cut_down(part));
            }
            for p in &part.pseudo {
                match p {
                    PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => list.iter().for_each(|s| self.note_selector(s)),
                    PseudoClass::Nth(nth) => {
                        self.reach.nth_of |= nth.of.is_some();
                        nth.of.iter().flatten().for_each(|s| self.note_selector(s));
                    }
                    PseudoClass::Has(list) => {
                        self.reach.has = true;
                        self.has_subjects.push(cut_down(part));
                        for r in list {
                            let sibling = |c: &Combinator| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling);
                            self.reach.has_siblings |= sibling(&r.first) || r.selector.combinators.iter().any(sibling);
                            self.note_selector(&r.selector);
                        }
                    }
                    PseudoClass::PlaceholderShown => self.reach.placeholder = true,
                    PseudoClass::Empty => self.reach.empty = true,
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn has_generated(&self) -> bool {
        self.generated.iter().any(|g| !g.is_empty())
    }

    /// Could a `::before` or `::after` rule fit `host`: is one filed under
    /// its id, a class of it or its tag, or under none? (No selector is
    /// matched: a quick no for most nodes.)
    pub(crate) fn generated_may_fit<E: Element>(&self, host: E) -> bool {
        self.generated.iter().any(|b| {
            if !b.universal.is_empty() || !b.parts.is_empty() {
                return true;
            }
            if host.id().is_some_and(|id| b.by_id.contains_key(id)) || b.by_tag.contains_key(host.tag()) || host.tag_alias().is_some_and(|a| b.by_tag.contains_key(a)) {
                return true;
            }
            if b.by_class.is_empty() {
                return false;
            }
            match (host.attr("class"), host.lists_classes()) {
                (Some(classes), true) => classes.split_ascii_whitespace().any(|c| b.by_class.contains_key(c)),
                (None, true) => false,
                _ => b.by_class.keys().any(|c| host.has_class(c)),
            }
        })
    }

    /// The winning `content` of the `which` rules that fit `host`.
    pub(crate) fn generated_content<E: Element>(&self, host: E, which: crate::Generated, viewport: (f32, f32), vars: &Vars) -> Option<String> {
        let matched = self.generated_rules(host, which, viewport);
        // the last normal declaration, unless an important one is there
        let content = |important: bool| matched.iter().flat_map(|&(_, r)| &self.rules[r as usize].declarations).rfind(|d| d.name == "content" && d.important == important);
        let value = &content(true).or_else(|| content(false))?.value;
        if has_var(value) { substitute(value, &mut |n| self.lookup(vars, n), 0) } else { Some(value.clone()) }
    }

    /// Do the `which` rules that fit `host` make its generated node a box
    /// of its own: a `display` that is not inline (`block`, `flex`,
    /// `grid` ...), or `position: absolute` or `fixed`? A value with
    /// `var()` counts as inline.
    pub(crate) fn generated_is_box<E: Element>(&self, host: E, which: crate::Generated, viewport: (f32, f32)) -> bool {
        let matched = self.generated_rules(host, which, viewport);
        let last = |name: &str| {
            let find = |important: bool| matched.iter().flat_map(|&(_, r)| &self.rules[r as usize].declarations).rfind(|d| d.name == name && d.important == important);
            find(true).or_else(|| find(false)).map(|d| d.value.trim().to_ascii_lowercase())
        };
        let display = last("display").is_some_and(|d| !d.starts_with("inline") && !matches!(d.as_str(), "contents" | "none" | "initial" | "unset" | "revert") && !has_var(&d));
        let position = last("position").is_some_and(|p| matches!(p.as_str(), "absolute" | "fixed"));
        display || position
    }

    /// The winning value of the property `name` that the rules matching
    /// `el` declare, as written (lowercase), or None.
    pub(crate) fn declared<E: Element>(&self, el: E, viewport: (f32, f32), name: &str) -> Option<String> {
        let mut matched = Vec::new();
        self.matching_into(el, viewport, None, &mut matched);
        let find = |important: bool| matched.iter().flat_map(|&(_, r)| &self.rules[r as usize].declarations).rfind(|d| d.name == name && d.important == important);
        find(true).or_else(|| find(false)).map(|d| d.value.trim().to_ascii_lowercase())
    }

    /// The `which` rules that fit `host`: (key, rule), in the order of the cascade.
    fn generated_rules<E: Element>(&self, host: E, which: crate::Generated, viewport: (f32, f32)) -> Vec<(u64, u32)> {
        let mut matched: Vec<(u64, u32)> = Vec::new();
        let b = &self.generated[which as usize];
        let mut test = |list: &[u32]| {
            for &e in list {
                let entry = &self.entries[e as usize];
                let rule = &self.rules[entry.rule as usize];
                let fits = |scope| crate::selector::matches_host(&entry.selector, host, scope);
                if rule.media.as_ref().is_none_or(|m| m.matches(viewport)) && rule.container.is_none_or(|c| self.container_fits(c, host)) && (fits(Some(rule.scope)) || (rule.scope == 0 && host.outer_rules() && fits(None))) {
                    matched.push((entry.key, entry.rule));
                }
            }
        };
        // the rules whose compound can fit the host: by its id, its
        // classes and its tag, and those with none of them
        if let Some(list) = host.id().and_then(|id| b.by_id.get(id)) {
            test(list);
        }
        if !b.by_class.is_empty() {
            match (host.attr("class"), host.lists_classes()) {
                (Some(classes), true) => classes.split_ascii_whitespace().filter_map(|c| b.by_class.get(c)).for_each(|list| test(list)),
                // (a host without a class)
                (None, true) => {}
                _ => b.by_class.iter().filter(|(c, _)| host.has_class(c)).for_each(|(_, list)| test(list)),
            }
        }
        if let Some(list) = b.by_tag.get(host.tag()) {
            test(list);
        }
        if let Some(list) = host.tag_alias().and_then(|a| b.by_tag.get(a)) {
            test(list);
        }
        test(&b.universal);
        matched.sort_unstable();
        matched.dedup();
        matched
    }

    /// Is a `::before` or `::after` rule in an `@container`, or does the
    /// `content` of one read a variable? (Found once, when the index is
    /// made: it is asked in every update that has new nodes.)
    pub(crate) fn generated_reads_styles(&self) -> bool {
        self.generated_reads
    }

    fn find_generated_reads(&self) -> bool {
        let rule = |e: &u32| &self.rules[self.entries[*e as usize].rule as usize];
        self.generated.iter().flat_map(|b| b.all()).map(rule).any(|r| r.container.is_some() || r.declarations.iter().any(|d| d.name == "content" && has_var(&d.value)))
    }

    pub(crate) fn has_text_pseudo(&self) -> bool {
        self.text_pseudo.iter().any(|g| !g.is_empty())
    }

    /// The `which` rules (`::first-line`, `::first-letter` or `::placeholder`) that fit
    /// `host`, sorted in cascade order.
    pub(crate) fn text_pseudo_matched<E: Element>(&self, host: E, which: crate::Generated, viewport: (f32, f32), matched: &mut Vec<(u64, u32)>) {
        matched.clear();
        let list = &self.text_pseudo[text_slot(which)];
        for &e in list {
            let entry = &self.entries[e as usize];
            let rule = &self.rules[entry.rule as usize];
            let fits = |scope| crate::selector::matches_host(&entry.selector, host, scope);
            if rule.media.as_ref().is_none_or(|m| m.matches(viewport)) && rule.container.is_none_or(|c| self.container_fits(c, host)) && (fits(Some(rule.scope)) || (rule.scope == 0 && host.outer_rules() && fits(None))) {
                matched.push((entry.key, entry.rule));
            }
        }
        matched.sort_unstable();
        matched.dedup();
    }

    /// The names inside `attr()` in the `content` of the generated rules.
    pub(crate) fn generated_attrs(&self) -> Vec<String> {
        let mut out = Vec::new();
        for &e in self.generated.iter().flat_map(Buckets::all) {
            for d in self.rules[self.entries[e as usize].rule as usize].declarations.iter().filter(|d| d.name == "content") {
                let lower = d.value.to_ascii_lowercase();
                let mut rest = lower.as_str();
                while let Some(at) = rest.find("attr(") {
                    rest = &rest[at + 5..];
                    let name = rest.split([')', ',']).next().unwrap_or("").trim();
                    if !name.is_empty() && !out.iter().any(|x| x == name) {
                        out.push(name.to_string());
                    }
                }
            }
        }
        out
    }

    pub(crate) fn is_has_subject<E: Element>(&self, el: E) -> bool {
        self.has_subjects.iter().any(|c| crate::selector::compound_matches(c, el))
    }

    pub(crate) fn is_sibling_state_source<E: Element>(&self, el: E) -> bool {
        self.sibling_sources.iter().any(|c| crate::selector::compound_matches(c, el))
    }
}

impl Index {
    /// True if a change of the `bits` states of `el` can change any style:
    /// some selector uses one of those states in a part that matches `el`
    /// (the part's other conditions only).
    pub(crate) fn reacts_to_state<E: Element>(&self, el: E, bits: u32) -> bool {
        self.sets.reacts_to_state(el, bits)
    }
}

fn pack(spec: (u16, u16, u16), order: u32) -> u64 {
    let c = |v: u16| v.min(255) as u64;
    (c(spec.0) << 48) | (c(spec.1) << 40) | (c(spec.2) << 32) | order as u64
}

/// Where a selector stands in the cascade before specificity, as for
/// shadow DOM in browsers: the outside of a component wins over its
/// inside. `:host` rules (the component styling itself) lose to the rules
/// of the scope the component is in, and `::part()` rules from outside win
/// over the component's own rules for that node.
fn layer(sel: &Selector) -> u64 {
    match sel.parts.last() {
        Some(c) if c.host => 0,
        Some(c) if c.part.is_some() => 2,
        _ => 1,
    }
}

impl Index {
    pub(crate) fn new(sheets: &[&Stylesheet], env: crate::MediaEnv, viewport: (f32, f32), supports: &dyn Fn(&str, &str) -> bool) -> Index {
        let mut ix = Index::default();
        let mut conds = ValueConds { env, ..Default::default() };
        // (the at-rules of an `@import` whose conditions fail do not count)
        let holds = |when: Option<&std::sync::Arc<crate::Gate>>| crate::gate_holds(when, &env, viewport, supports);
        // (a later rule for the same name wins)
        for rule in sheets.iter().flat_map(|s| &s.properties).filter(|r| holds(r.when.as_ref())) {
            ix.registered.insert(rule.name.clone(), (rule.inherits, rule.initial.clone()));
            match rule.types.is_universal() {
                true => ix.typed.remove(&rule.name),
                false => ix.typed.insert(rule.name.clone(), rule.types.clone()),
            };
        }
        // `@custom-media --name` of every sheet, for `@media (--name)` in any of them
        let custom: FxMap<String, crate::Media> = sheets.iter().flat_map(|s| &s.custom_media).filter(|c| holds(c.when.as_ref())).map(|c| (c.name.clone(), c.media.clone())).collect();
        if sheets.iter().any(|s| !s.counter_styles.is_empty()) {
            ix.counter_styles = crate::CounterStyles::new(sheets.iter().flat_map(|s| &s.counter_styles).filter(|c| holds(c.when.as_ref())));
        }
        let reads_selector = |text: &str| crate::selector::parse_selector_list(text, crate::Pos::default()).is_ok();
        // (most sheets have no layers: nothing is worked out then)
        let ranks = if sheets.iter().any(|s| !s.layers.is_empty() || s.rules.iter().any(|r| r.at.as_ref().is_some_and(|a| a.layer.is_some()))) { layer_ranks(sheets) } else { FxMap::default() };
        ix.has_layers = !ranks.is_empty();
        // `margin`, `border-radius` and the like stay whole unless a sheet
        // needs their longhands (see `shorthand::families`)
        let split = crate::shorthand::families(sheets.iter().flat_map(|s| &s.rules).flat_map(|r| &r.declarations));
        let rules = sheets.iter().enumerate().flat_map(|(s, sheet)| sheet.rules.iter().enumerate().map(move |(i, r)| ((s as u32, i as u32), r, sheet.scope)));
        for (origin, rule, scope) in rules {
            // rules for another mode, motion setting or window material are
            // not indexed at all
            let resolved = rule.media.as_ref().filter(|m| m.has_custom()).map(|m| m.resolve_custom(&custom, 0));
            let media = match resolved.as_ref().or(rule.media.as_ref()).map(|m| m.with_env(&env)) {
                None | Some(Err(true)) => None,
                Some(Err(false)) => continue,
                Some(Ok(m)) => Some(m),
            };
            // nor are rules in an `@supports` block that does not hold
            let at = rule.at.as_deref();
            if at.and_then(|a| a.supports.as_ref()).is_some_and(|c| !c.eval(supports, &reads_selector)) {
                continue;
            }
            let layer_rank = at.and_then(|a| a.layer.as_ref()).and_then(|l| ranks.get(&layer_key(l, origin.0 as usize))).copied().unwrap_or(NO_LAYER);
            let container = at.and_then(|a| a.container.as_ref()).map(|q| {
                let at = ix.containers.iter().position(|c| c == q).unwrap_or_else(|| {
                    ix.containers.push(q.clone());
                    ix.containers.len() - 1
                });
                at as u32
            });
            let r = ix.rules.len() as u32;
            let declarations = crate::shorthand::expand_families(&rule.declarations, split);
            for d in &declarations {
                conds.note(&d.value, supports);
            }
            ix.cq_units |= declarations.iter().any(|d| has_cq_unit(&d.value));
            ix.counters |= declarations.iter().any(|d| d.name.starts_with("counter-") || (d.name == "content" && (crate::content_uses_counters(&d.value) || crate::content_uses_quotes(&d.value))));
            let has_logical = declarations.iter().any(|d| is_logical_box(&d.name));
            let reads = var_reads(&declarations);
            ix.rules.push(IndexedRule {
                declarations,
                media,
                has_important: rule.declarations.iter().any(|d| d.important),
                has_logical,
                reads,
                origin,
                scope,
                container,
            });
            let decls = &ix.rules[r as usize].declarations;
            let paints = decls.iter().any(|d| for_shapes(&d.name));
            // (a rule only SVG can use: a property only SVG has, or a
            // selector that names an SVG element or `svg`; the others are
            // mostly for the nodes, and the svg node's own changes restyle it)
            let svg_only = decls.iter().any(|d| SVG_ONLY.contains(&d.name.as_str()));
            let sets_content = decls.iter().any(|d| d.name == "content");
            for sel in rule.selectors.iter().filter(|s| paints && reaches_into_svg(s)) {
                ix.shape_rules.add(sel.clone(), (layer_rank << LAYER_SHIFT) | (layer(sel) << 56) | pack(sel.specificity, r), r);
                let own = svg_only || sel.parts.iter().any(|c| c.tag.as_deref().is_some_and(|t| t == "svg" || SVG_ELEMENTS.contains(&t)));
                for host in svg_hosts(sel, own) {
                    ix.note_selector(&host);
                    ix.sets.add(&host);
                }
            }
            for sel in &rule.selectors {
                let Some(last) = sel.parts.last() else { continue };
                let e = ix.entries.len() as u32;
                let volatile = container.is_some() || volatile(sel);
                if !volatile {
                    ix.inputs.note(sel);
                }
                if let Some(g) = last.generated.filter(|g| g.is_text_part()) {
                    // (no node has the tag: the engine asks for these per element)
                    ix.text_pseudo[text_slot(g)].push(e);
                    ix.entries.push(Entry { selector: sel.clone(), rule: r, key: (layer_rank << LAYER_SHIFT) | (layer(sel) << 56) | pack(sel.specificity, r), ancestors: ancestor_hashes(sel), needs: need_hashes(sel), gate: None });
                    ix.note_selector(sel);
                    ix.sets.add(sel);
                    continue;
                }
                let b = if volatile { &mut ix.volatile } else { &mut ix.stable };
                let bucket = if let Some(g) = last.generated {
                    // found by the tag of the generated node
                    // (Only a rule that sets `content` says whether there
                    // is a node and what it shows: a reset like `*::before
                    // { box-sizing: border-box }` is not asked for every
                    // element, see `generated_content`.)
                    if g.makes_node() && sets_content {
                        // (by the compound of the node it is made for)
                        let gb = &mut ix.generated[g as usize];
                        if let Some(id) = &last.id {
                            gb.by_id.entry(id.clone()).or_default().push(e);
                        } else if let Some(class) = last.classes.first() {
                            gb.by_class.entry(class.clone()).or_default().push(e);
                        } else if let Some(tag) = &last.tag {
                            gb.by_tag.entry(tag.clone()).or_default().push(e);
                        } else {
                            gb.universal.push(e);
                        }
                    }
                    b.by_tag.entry(g.tag().to_string()).or_default()
                } else if last.part.is_some() {
                    &mut b.parts
                } else if let Some(id) = &last.id {
                    b.by_id.entry(id.clone()).or_default()
                } else if let Some(class) = last.classes.first() {
                    b.by_class.entry(class.clone()).or_default()
                } else if let Some(tag) = &last.tag {
                    b.by_tag.entry(tag.clone()).or_default()
                } else if let Some(keys) = keys_of_is(last) {
                    // (`:is(ul, menu)`, `:where(.a, .b)` with no name next
                    // to it: under each name, not asked of every element)
                    for key in &keys[1..] {
                        key.list(b).push(e);
                    }
                    keys[0].list(b)
                } else {
                    &mut b.universal
                };
                bucket.push(e);
                // (the stable part of a volatile selector is read like a stable selector)
                let gate = if volatile { stable_part(sel).map(Box::new) } else { None };
                if let Some(g) = &gate {
                    ix.inputs.note(g);
                }
                ix.entries.push(Entry { selector: sel.clone(), rule: r, key: (layer_rank << LAYER_SHIFT) | (layer(sel) << 56) | pack(sel.specificity, r), ancestors: ancestor_hashes(sel), needs: need_hashes(sel), gate });
                ix.note_selector(sel);
                ix.sets.add(sel);
            }
        }
        ix.generated_reads = ix.find_generated_reads();
        ix.style_queries = ix.containers.iter().any(|q| std::iter::successors(Some(q), |q| q.outer.as_deref()).any(|q| q.size.reads_style()));
        // (the first answers of the `media()` conditions)
        conds.update(viewport, &mut rf_util::FastHasher::default());
        ix.conds = std::sync::Arc::new(conds);
        ix
    }

    /// See `StyleIndex::set_types_only`. (The gates of volatile entries
    /// and the invalidation sets keep the alias: they may say "maybe" for
    /// an element the rule does not match, never the other way.)
    pub(crate) fn set_types_only(&mut self, sheets: &[usize]) {
        if sheets.is_empty() {
            return;
        }
        for entry in &mut self.entries {
            if sheets.contains(&(self.rules[entry.rule as usize].origin.0 as usize)) {
                entry.selector.set_types_only();
            }
        }
    }

    /// Does the nearest container of `el` fit query number `c`?
    fn container_fits<E: Element>(&self, c: u32, el: E) -> bool {
        self.containers[c as usize].parts().all(|q| {
            let name = q.name.as_deref();
            let size = match q.size.reads_size() {
                true => match el.container_size(name) {
                    Some(size) => Some(size),
                    None => return false,
                },
                false => None,
            };
            let scroll = if q.size.reads_scroll() { el.container_scroll(name) } else { None };
            q.size.matches_container(size, &|var, value| el.container_style(name, var, value), scroll)
        })
    }

    /// Which container queries a container with `names` and `size` fits.
    pub(crate) fn container_state(&self, names: &str, size: (f32, f32)) -> u64 {
        use std::hash::Hasher;
        let mut h = rf_util::FastHasher::default();
        for q in self.containers.iter().flat_map(crate::ContainerQuery::parts) {
            let named = q.name.as_deref().is_none_or(|n| names.split_ascii_whitespace().any(|x| x == n));
            for leaf in q.size.leaves() {
                h.write_u8((named && leaf.matches(size)) as u8);
            }
        }
        // container units: every size is a state of its own
        if self.cq_units {
            h.write_u32(size.0.to_bits());
            h.write_u32(size.1.to_bits());
        }
        h.finish()
    }

    /// Which `@media` rules hold for `viewport`, as one number. Two
    /// viewports with the same number give every element the same cascade.
    pub(crate) fn media_state(&self, viewport: (f32, f32)) -> u64 {
        use std::hash::Hasher;
        let mut h = rf_util::FastHasher::default();
        for m in self.rules.iter().filter_map(|r| r.media.as_ref()) {
            h.write_u8(m.matches(viewport) as u8);
        }
        self.conds.update(viewport, &mut h);
        h.finish()
    }

    fn collect<E: Element>(&self, el: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, list: &[u32], out: &mut Vec<(u64, u32)>) {
        // which entries can match nothing in this document (1: can, 2: cannot)
        let states = el.rule_states();
        let mut run = 0;
        for &e in list {
            let entry = &self.entries[e as usize];
            if let Some(states) = states
                && !entry.needs.is_empty()
            {
                let mut states = states.borrow_mut();
                if states.len() != self.entries.len() {
                    states.clear();
                    states.resize(self.entries.len(), 0);
                }
                let state = &mut states[e as usize];
                if *state == 0 {
                    *state = if entry.needs.iter().all(|&h| el.document_may_have_hash(h)) { 1 } else { 2 };
                }
                if *state == 2 {
                    continue;
                }
            }
            // no ancestor has a name the selector needs above the element
            if let Some(f) = filter
                && !entry.ancestors.iter().all(|&h| h == 0 || f.may_have(h))
            {
                continue;
            }
            let rule = &self.rules[entry.rule as usize];
            run += 1;
            if rule.media.as_ref().is_none_or(|m| m.matches(viewport))
                && rule.container.is_none_or(|c| self.container_fits(c, el))
                && (matches(&entry.selector, el, Some(rule.scope)) || (rule.scope == 0 && el.outer_rules() && matches(&entry.selector, el, None)))
            {
                out.push((entry.key, entry.rule));
            }
        }
        el.count_rule_tests(run);
    }

    /// The cascade with owned results (see `cascade_into` for the fast form).
    pub(crate) fn cascade<E: Element>(
        &self,
        el: E,
        viewport: (f32, f32),
        inline: &[Declaration],
        parent_vars: &Vars,
    ) -> Cascaded {
        let mut out = Vec::new();
        let vars = self.cascade_into(el, viewport, inline, parent_vars, &mut out);
        Cascaded {
            important: out.iter().filter(|d| d.2).map(|d| d.0.to_string()).collect(),
            declarations: out.into_iter().map(|(n, v, _)| (n.to_string(), v.into_owned())).collect(),
            vars: vars.unwrap_or_else(|| parent_vars.clone()),
        }
    }

    /// The cascade without copying: winning declarations are pushed to `out`
    /// (cleared first) as borrowed names and values, with whether they are
    /// `!important`; only `var()` substitution allocates. Returns the
    /// element's variables only when it defines its own; `None` means "the
    /// same as `parent_vars`".
    pub(crate) fn cascade_into<'a, E: Element>(
        &'a self,
        el: E,
        viewport: (f32, f32),
        inline: &'a [Declaration],
        parent_vars: &Vars,
        out: &mut Vec<Won<'a>>,
    ) -> Option<Vars> {
        let mut matched = Vec::with_capacity(16);
        self.matching_into(el, viewport, None, &mut matched);
        self.cascade_matched(&matched, inline, parent_vars, out)
    }

    /// Every declaration of `matched` and `inline` in the order of the
    /// cascade (later ones win), with its step: the origin and layer it is
    /// in (see `step`).
    fn each_declaration<'a>(&'a self, matched: &[(u64, u32)], inline: &'a [Declaration], f: &mut dyn FnMut(&'a Declaration, u16)) {
        let layer = |k: u64| (k >> LAYER_SHIFT) as u16;
        for &(k, r) in matched {
            self.rules[r as usize].declarations.iter().filter(|d| !d.important).for_each(|d| f(d, layer(k)));
        }
        inline.iter().filter(|d| !d.important).for_each(|d| f(d, step::INLINE));
        let important = |k: u64| step::INLINE + 1 + (layer(k) ^ NO_LAYER as u16);
        if self.has_layers && matched.iter().any(|&(_, r)| self.rules[r as usize].has_important) {
            // for `!important` the layers count the other way round: the
            // first layer wins, and rules in no layer lose to all of them
            let mut list: Vec<(u64, u32, u64)> = matched.iter().map(|&(k, r)| (k ^ (NO_LAYER << LAYER_SHIFT), r, k)).collect();
            list.sort_unstable();
            for &(_, r, k) in &list {
                self.rules[r as usize].declarations.iter().filter(|d| d.important).for_each(|d| f(d, important(k)));
            }
        } else {
            for &(k, r) in matched {
                let rule = &self.rules[r as usize];
                if rule.has_important {
                    rule.declarations.iter().filter(|d| d.important).for_each(|d| f(d, important(k)));
                }
            }
        }
        inline.iter().filter(|d| d.important).for_each(|d| f(d, step::INLINE_IMPORTANT));
    }

    /// The value `name` has when the declarations of step `below` and
    /// later ones are left out (`revert-layer`): the winner of the steps
    /// before. A `revert-layer` there goes back again. `revert` when no
    /// step is left.
    fn roll_back<'a>(&'a self, matched: &[(u64, u32)], inline: &'a [Declaration], name: &str, mut below: u16) -> (&'a str, bool) {
        loop {
            let mut found: Option<(&'a Declaration, u16)> = None;
            self.each_declaration(matched, inline, &mut |d, step| {
                if step < below && (d.name == name || (d.name == "all" && covered_by_all(name))) {
                    found = Some((d, step));
                }
            });
            match found {
                Some((d, step)) if is_revert_layer(&d.value) => below = step,
                Some((d, _)) => return (&d.value, d.important),
                None => return ("revert", false),
            }
        }
    }

    /// Steps 2 and 3 of the cascade for the rules `matched` (from
    /// [`Index::matching_into`]): see [`Index::cascade_into`]. Two elements
    /// with the same matched rules, inline declarations and parent
    /// variables get the same result.
    ///
    /// The winners go to `out` in this order: an `all` (its value is for
    /// every property not named after it), the normal declarations by
    /// name, then the `!important` ones by name.
    pub(crate) fn cascade_matched<'a>(&'a self, matched: &[(u64, u32)], inline: &'a [Declaration], parent_vars: &Vars, out: &mut Vec<Won<'a>>) -> Option<Vars> {
        out.clear();

        // 2. Apply in increasing priority; later writes win.
        let mut props = PropMap::default();
        self.each_declaration(matched, inline, &mut |d, step| props.apply(d, step));
        // (nearly no element has a logical property: then nothing is done)
        let logical = matched.iter().any(|&(_, r)| self.rules[r as usize].has_logical) || inline.iter().any(|d| is_logical_box(&d.name));
        let mut seqs = Vec::new();
        // `revert-layer`: the value of the layer before (rare)
        if props.reverts {
            for list in [&mut props.normal, &mut props.custom] {
                for p in list.iter_mut().filter(|p| is_revert_layer(p.value)) {
                    (p.value, p.important) = self.roll_back(matched, inline, p.name, p.step);
                }
            }
            if let Some(all) = props.all.as_mut().filter(|a| is_revert_layer(a.value)) {
                (all.value, all.important) = self.roll_back(matched, inline, "all", all.step);
            }
        }

        // 3. Custom properties, then var() in everything else.
        let own_vars = (!props.custom.is_empty()).then(|| resolve_vars(&props.custom, parent_vars, self.typed(), &self.registered, &self.conds));
        let vars = own_vars.as_ref().unwrap_or(parent_vars);
        if let Some(all) = &props.all {
            out.push(("all", std::borrow::Cow::Borrowed(all.value), all.important));
        }
        for important in [false, true] {
            let start = out.len();
            seqs.clear();
            for p in props.normal.iter().filter(|p| p.important == important) {
                let (name, value) = (p.name, p.value);
                let n = out.len();
                if !has_var(value) {
                    out.push((name, std::borrow::Cow::Borrowed(value), important));
                } else if let Some(v) = substitute(value, &mut |n| self.lookup(vars, n), 0) {
                    // a longhand of a shorthand that waited for its variables
                    // (one with `attr()` waits for the engine to put that in)
                    let v = if v.starts_with(crate::shorthand::PENDING) && !crate::shorthand::reads_node(&v) { crate::shorthand::resolve_pending(name, &v) } else { Some(v) };
                    if let Some(v) = v {
                        out.push((name, std::borrow::Cow::Owned(v), important));
                    }
                }
                // else: invalid at computed-value time; the property is dropped.
                if logical && out.len() > n {
                    seqs.push(p.seq);
                }
            }
            if logical {
                box_order(&mut out[start..], &seqs);
            }
        }
        own_vars
    }

    /// What [`Index::cascade_matched`] reads of the parent's variables
    /// for these rules and inline declarations.
    pub(crate) fn var_reads(&self, matched: &[(u64, u32)], inline: &[Declaration]) -> VarReads {
        let mut out = var_reads(inline);
        for &(_, r) in matched {
            out.add(&self.rules[r as usize].reads);
        }
        out
    }

    /// Does an `@container` query of the rules ask `style()`? Then what
    /// matches an element depends on the variables of its containers.
    pub(crate) fn has_style_queries(&self) -> bool {
        self.style_queries
    }

    /// Are there rules for the elements inside SVG pictures?
    pub(crate) fn has_shape_rules(&self) -> bool {
        !self.shape_rules.rules.is_empty()
    }

    /// The declarations the rules for the elements inside SVG pictures
    /// give `el` (an element of a picture with the classes `classes`), in
    /// cascade order: the normal ones, then the `!important` ones. Only
    /// [`SHAPE_PROPERTIES`] and custom properties.
    pub(crate) fn shape_declarations<E: Element>(&self, el: E, classes: &[&str], viewport: (f32, f32), may_have: Option<crate::MayHave>) -> Vec<&Declaration> {
        let sr = &self.shape_rules;
        let mut hits: Vec<(u64, u32)> = Vec::new();
        let mut test = |list: &[u32]| {
            for &k in list {
                // (a rule for another screen: a name it needs is nowhere)
                if let Some(has) = may_have
                    && !sr.needs[k as usize].iter().all(|(kind, name)| has(*kind, name))
                {
                    continue;
                }
                let (sel, key, r) = &sr.rules[k as usize];
                let rule = &self.rules[*r as usize];
                if rule.container.is_none() && rule.media.as_ref().is_none_or(|m| m.matches(viewport)) && crate::selector::matches(sel, el, Some(rule.scope)) {
                    hits.push((*key, *r));
                }
            }
        };
        if let Some(list) = el.id().and_then(|id| sr.by_id.get(id)) {
            test(list);
        }
        for c in classes {
            if let Some(list) = sr.by_class.get(*c) {
                test(list);
            }
        }
        if let Some(list) = sr.by_tag.get(el.tag()) {
            test(list);
        }
        test(&sr.rest);
        if hits.is_empty() {
            return Vec::new();
        }
        hits.sort_unstable();
        hits.dedup_by_key(|h| h.1);
        let all = || hits.iter().flat_map(|&(_, r)| &self.rules[r as usize].declarations).filter(|d| for_shapes(&d.name));
        all().filter(|d| !d.important).chain(all().filter(|d| d.important)).collect()
    }

    /// A variable of `vars`, or the answer to a condition of an `if()`
    /// (see [`COND`]): `Some` when it holds.
    fn lookup(&self, vars: &Vars, name: &str) -> Option<String> {
        match name.strip_prefix(COND) {
            Some(c) => self.conds.holds(c).then(String::new),
            None => vars.get(name).cloned(),
        }
    }

    /// The typed custom properties, when their values are checked.
    fn typed(&self) -> Typed<'_> {
        self.values.filter(|_| !self.typed.is_empty()).map(|check| (&self.typed, check))
    }

    /// The rules that match `el`, in cascade order, as [`MatchedRule`]s.
    pub(crate) fn matched_rules<E: Element>(&self, el: E, viewport: (f32, f32)) -> Vec<MatchedRule> {
        let origin = |&(_, r): &(u64, u32)| self.rules[r as usize].origin;
        self.matching(el, viewport, None).iter().map(origin).map(|(sheet, rule)| MatchedRule { sheet, rule }).collect()
    }

    /// Step 1 of the cascade: the matching rules, in cascade order, as
    /// (sort key, rule index).
    fn matching<E: Element>(&self, el: E, viewport: (f32, f32), filter: Option<&AncestorFilter>) -> Vec<(u64, u32)> {
        let mut matched: Vec<(u64, u32)> = Vec::with_capacity(16);
        self.matching_into(el, viewport, filter, &mut matched);
        matched
    }

    /// [`Index::matching`] into `matched` (cleared first).
    pub(crate) fn matching_into<E: Element>(&self, el: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, matched: &mut Vec<(u64, u32)>) {
        matched.clear();
        self.collect_buckets(&self.stable, el, viewport, filter, matched);
        self.collect_buckets(&self.volatile, el, viewport, filter, matched);
        matched.sort_unstable();
        matched.dedup(); // a class listed twice finds its rules twice
    }

    /// [`Index::matching_into`] for the stable entries only.
    pub(crate) fn matching_stable_into<E: Element>(&self, el: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, matched: &mut Vec<(u64, u32)>) {
        matched.clear();
        self.collect_buckets(&self.stable, el, viewport, filter, matched);
        matched.sort_unstable();
        matched.dedup();
    }

    /// Add the volatile entries that match `el` to `matched` (sorted, as
    /// from [`Index::matching_stable_into`]); it stays sorted.
    pub(crate) fn add_volatile<E: Element>(&self, el: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, matched: &mut Vec<(u64, u32)>) {
        if self.volatile.is_empty() {
            return;
        }
        let n = matched.len();
        self.collect_buckets(&self.volatile, el, viewport, filter, matched);
        if matched.len() > n {
            matched.sort_unstable();
            matched.dedup();
        }
    }

    fn collect_buckets<E: Element>(&self, b: &Buckets, el: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, matched: &mut Vec<(u64, u32)>) {
        Self::each_list(b, el, true, |list| self.collect(el, viewport, filter, list, matched));
    }

    /// Call `f` with each list of `b` that an element with the id, the
    /// classes and the tag of `el` is filed under (`parts`: also the
    /// `::part()` entries, when it is a part).
    fn each_list<'a, E: Element>(b: &'a Buckets, el: E, parts: bool, mut f: impl FnMut(&'a [u32])) {
        if let Some(id) = el.id()
            && let Some(list) = b.by_id.get(id)
        {
            f(list);
        }
        if !b.by_class.is_empty() {
            match el.attr("class") {
                Some(classes) => {
                    for class in classes.split_ascii_whitespace() {
                        if let Some(list) = b.by_class.get(class) {
                            f(list);
                        }
                    }
                }
                // (an element without a class: no rule filed under a class is asked)
                None if el.lists_classes() => {}
                None => {
                    el.count_rule_tests(b.by_class.len());
                    for (class, list) in &b.by_class {
                        if el.has_class(class) {
                            f(list);
                        }
                    }
                }
            }
        }
        if let Some(list) = b.by_tag.get(el.tag()) {
            f(list);
        }
        // (`<input type="date">` made as a `date-picker`: the rules for `input` too)
        if let Some(list) = el.tag_alias().and_then(|a| b.by_tag.get(a)) {
            f(list);
        }
        f(&b.universal);
        if parts && !b.parts.is_empty() && el.attr("part").is_some() {
            f(&b.parts);
        }
    }

    /// The volatile entries that can match an element like `el`, into
    /// `out` (cleared first): those whose stable part matches it (see
    /// `stable_part`). Every element that agrees with `el` on the stable
    /// inputs, from the root down, has the same list, so an engine can
    /// keep it with the stable rules and test only these entries for the
    /// next alike element ([`Index::add_candidates`]). Not the `::part()`
    /// entries: `add_candidates` asks them as before. `filter`: the names
    /// of the ancestors of `el` (alike elements have the same): an entry
    /// that needs a name that none of them has is left out.
    pub(crate) fn volatile_candidates<E: Element>(&self, el: E, filter: Option<&AncestorFilter>, out: &mut Vec<u32>) {
        out.clear();
        Self::each_list(&self.volatile, el, false, |list| {
            for &e in list {
                let entry = &self.entries[e as usize];
                if let Some(f) = filter
                    && !entry.ancestors.iter().all(|&h| h == 0 || f.may_have(h))
                {
                    continue;
                }
                let fits = entry.gate.as_deref().is_none_or(|g| {
                    let scope = self.rules[entry.rule as usize].scope;
                    matches(g, el, Some(scope)) || (scope == 0 && el.outer_rules() && matches(g, el, None))
                });
                if fits {
                    out.push(e);
                }
            }
        });
        out.sort_unstable();
        out.dedup();
    }

    /// [`Index::add_volatile`] with the entries that can match `el`
    /// (`candidates`, from [`Index::volatile_candidates`] for an alike
    /// element): only these are tested.
    pub(crate) fn add_candidates<E: Element>(&self, el: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, candidates: &[u32], matched: &mut Vec<(u64, u32)>) {
        let n = matched.len();
        if !candidates.is_empty() {
            self.collect(el, viewport, filter, candidates, matched);
        }
        if !self.volatile.parts.is_empty() && el.attr("part").is_some() {
            self.collect(el, viewport, filter, &self.volatile.parts, matched);
        }
        if matched.len() > n {
            matched.sort_unstable();
            matched.dedup();
        }
    }
}

/// The part of a volatile selector that the stable inputs decide (see
/// [`crate::StableInputs`]): the selector without what makes it volatile.
/// An element that the selector matches also matches this part, so the
/// part tells which elements need the whole test. From
/// `.list:has(.on) > :not([data-x])` it is `.list > :not([data-x])`; from
/// `a + b c` it is `b c` (what is left of a sibling is not known from the
/// ancestors); a `:not()`, `:is()` or `:where()` with a volatile argument
/// is left out whole. None: nothing is left to ask, or the selector is
/// for a part or a backdrop (those look at another node).
fn stable_part(sel: &Selector) -> Option<Selector> {
    if sel.parts.last().is_some_and(|c| c.part.is_some() || c.generated == Some(crate::Generated::Backdrop)) {
        return None;
    }
    // (the compounds after the last sibling combinator)
    let from = sel.combinators.iter().rposition(|c| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling)).map_or(0, |k| k + 1);
    let mut parts: Vec<Compound> = sel.parts[from..].to_vec();
    for c in &mut parts {
        c.pseudo.retain(|p| match p {
            PseudoClass::Nth(_) | PseudoClass::FirstOfType | PseudoClass::LastOfType | PseudoClass::OnlyOfType | PseudoClass::Has(_) | PseudoClass::PlaceholderShown | PseudoClass::Form(_) | PseudoClass::AnyLink => false,
            PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => !list.iter().any(volatile),
            PseudoClass::InScope(s) => !s.root.iter().chain(&s.limit).any(volatile),
            _ => true,
        });
    }
    let part = Selector { parts, combinators: sel.combinators[from..].to_vec(), specificity: sel.specificity };
    let asks = |c: &Compound| c.tag.is_some() || c.id.is_some() || !c.classes.is_empty() || !c.pseudo.is_empty() || !c.attrs.is_empty() || c.host || c.generated.is_some();
    (part.parts.iter().any(asks) && !volatile(&part)).then_some(part)
}

/// True when what `sel` matches can depend on more than the element's and
/// its ancestors' own names, attributes and states (see
/// [`crate::StableInputs`]): siblings (`+`, `~`, `:nth-*`, `*-of-type`),
/// children (`:has()`), the text of a field (`:placeholder-shown`), the
/// value of a form control or its top layer (`:required`, `:in-range`,
/// `:modal` and the other [`PseudoClass::Form`] ones), a link
/// (`:any-link`), or the component around a part (`::part()`).
fn volatile(sel: &Selector) -> bool {
    // (`::backdrop` looks at the child of the node it styles)
    if sel.parts.last().is_some_and(|c| c.part.is_some() || c.generated == Some(crate::Generated::Backdrop)) {
        return true;
    }
    let sibling = |c: &Combinator| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling);
    sel.combinators.iter().any(sibling)
        || sel.parts.iter().flat_map(|c| &c.pseudo).any(|p| match p {
            PseudoClass::Nth(_) | PseudoClass::FirstOfType | PseudoClass::LastOfType | PseudoClass::OnlyOfType | PseudoClass::Has(_) | PseudoClass::PlaceholderShown | PseudoClass::Form(_) | PseudoClass::AnyLink => true,
            PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => list.iter().any(volatile),
            PseudoClass::InScope(s) => s.root.iter().chain(&s.limit).any(volatile),
            _ => false,
        })
}

/// A winning declaration of the cascade: (name, value, `!important`).
pub type Won<'a> = (&'a str, std::borrow::Cow<'a, str>, bool);

/// The steps of the cascade, weakest first: the cascade layers of the
/// normal rules (0 to `NO_LAYER`, rules in no layer last), the `style`
/// attribute, the layers of the `!important` rules (the other way round),
/// then the `!important` declarations of the `style` attribute. (CSS
/// Cascade 5: animations and transitions come after; renderfi applies
/// them to the computed style.)
mod step {
    pub(super) const INLINE: u16 = super::NO_LAYER as u16 + 1;
    pub(super) const INLINE_IMPORTANT: u16 = INLINE + super::NO_LAYER as u16 + 2;
}

fn is_revert_layer(v: &str) -> bool {
    v.len() == 12 && v.eq_ignore_ascii_case("revert-layer")
}

/// The properties `all` sets: all but `direction`, `unicode-bidi` and the
/// custom properties.
fn covered_by_all(name: &str) -> bool {
    !matches!(name, "direction" | "unicode-bidi") && !name.starts_with("--")
}

/// A logical property of the box: a margin, padding, inset, border or
/// size named by the text (`padding-block-start`, `inline-size`,
/// `border-start-end-radius`, ...). Some other names match too (it is a
/// quick test): that costs a little time, never a wrong result.
pub fn is_logical_box(name: &str) -> bool {
    name.contains("-block") || name.contains("-inline") || name == "inline-size" || name == "block-size" || name.starts_with("border-start-") || name.starts_with("border-end-")
}

/// A property of the box that a logical property can name: the margins,
/// paddings, insets, borders and sizes.
pub fn is_box(name: &str) -> bool {
    is_logical_box(name)
        || name.starts_with("margin")
        || name.starts_with("padding")
        || name.starts_with("border")
        || name.starts_with("inset")
        || matches!(name, "top" | "right" | "bottom" | "left" | "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height")
}

/// Put the properties of the box among the winners `out` (by name) in
/// the order of the cascade, `seqs` (one for each winner), in the places
/// they have. A logical property and a physical one can set the same side
/// (`padding-block-start` and `padding-top`): which side a logical one
/// sets is only known when `direction` and `writing-mode` are, so the
/// style reads them in this order, and the later one wins (CSS Logical
/// 1, section 4).
fn box_order(out: &mut [Won], seqs: &[u32]) {
    let places: Vec<usize> = (0..out.len()).filter(|&i| is_box(out[i].0)).collect();
    if places.len() < 2 {
        return;
    }
    let mut by_seq = places.clone();
    by_seq.sort_unstable_by_key(|&i| seqs[i]);
    if by_seq == places {
        return;
    }
    let moved: Vec<Won> = by_seq.iter().map(|&i| std::mem::replace(&mut out[i], ("", std::borrow::Cow::Borrowed(""), false))).collect();
    for (&i, w) in places.iter().zip(moved) {
        out[i] = w;
    }
}

/// One winning declaration so far.
struct Winner<'a> {
    name: &'a str,
    value: &'a str,
    step: u16,
    important: bool,
    /// Where the declaration is in the order of the cascade.
    seq: u32,
}

/// Winning values so far, each list kept sorted by name.
#[derive(Default)]
struct PropMap<'a> {
    normal: Vec<Winner<'a>>,
    custom: Vec<Winner<'a>>,
    /// The last `all`: the properties not in `normal` take its value.
    all: Option<Winner<'a>>,
    /// Some value is `revert-layer`.
    reverts: bool,
    /// The declarations seen so far.
    seen: u32,
}

impl<'a> PropMap<'a> {
    fn apply(&mut self, d: &'a Declaration, step: u16) {
        self.seen += 1;
        let w = Winner { name: &d.name, value: &d.value, step, important: d.important, seq: self.seen };
        self.reverts |= is_revert_layer(&d.value);
        if d.name == "all" {
            // (one value for every property: what was declared before is gone)
            self.normal.retain(|p| !covered_by_all(p.name));
            self.all = Some(w);
            return;
        }
        // a shorthand of the style attribute (`border-color`) sets its
        // longhands too: the sheets' ones before it (`border-top-color`
        // from a split `border`) lose. (A sheet's shorthand is split when
        // any sheet declares a longhand of it: see `shorthand::families`.)
        if matches!(step, step::INLINE | step::INLINE_IMPORTANT) && crate::shorthand::family_of(&d.name).is_some() {
            self.normal.retain(|p| !crate::shorthand::is_longhand_of(&d.name, p.name));
        }
        let list = if d.name.starts_with("--") { &mut self.custom } else { &mut self.normal };
        match list.binary_search_by(|p| p.name.cmp(d.name.as_str())) {
            Ok(i) => list[i] = w,
            Err(i) => list.insert(i, w),
        }
    }
}

// ---- var() ----------------------------------------------------------------------

/// Longest value substitution may build; longer results are invalid. This
/// stops "billion laughs" style blow-ups (`--b: var(--a) var(--a)` ...).
const MAX_VALUE_LEN: usize = 64 * 1024;
/// Deepest nesting of `var()` fallbacks we follow.
const MAX_DEPTH: u32 = 64;

/// The longest chain of custom properties of one element that name each
/// other (`--a: var(--b); --b: var(--c); ...`).
const MAX_VAR_CHAIN: usize = 64;

/// A number with a container unit (`50cqw`) in a value.
fn has_cq_unit(v: &str) -> bool {
    let b = v.as_bytes();
    let mut i = 0;
    while let Some(at) = v[i..].find("cq") {
        let at = i + at;
        let digit_before = at > 0 && (b[at - 1].is_ascii_digit() || b[at - 1] == b'.');
        let rest = &v[at + 2..];
        let unit = ["w", "h", "i", "b", "min", "max"].iter().any(|u| rest.starts_with(u) && !rest[u.len()..].starts_with(|c: char| c.is_ascii_alphanumeric()));
        if digit_before && unit {
            return true;
        }
        i = at + 2;
    }
    false
}

/// What values read of the variables of the element's parent (see
/// [`crate::StyleIndex::var_reads`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum VarReads {
    /// Nothing: no `var()`, no `if()`, no custom property.
    #[default]
    Nothing,
    /// These variables (by `var()`), nothing else.
    Names(Vec<std::sync::Arc<str>>),
    /// Any of them: a custom property is set (the element's variables are
    /// its parent's with its own), or an `if()` asks about them.
    All,
}

impl VarReads {
    /// Add what `o` reads.
    pub fn add(&mut self, o: &VarReads) {
        match (&mut *self, o) {
            (_, VarReads::Nothing) | (VarReads::All, _) => {}
            (_, VarReads::All) => *self = VarReads::All,
            (VarReads::Nothing, VarReads::Names(n)) => *self = VarReads::Names(n.clone()),
            (VarReads::Names(a), VarReads::Names(n)) => {
                for name in n {
                    if !a.contains(name) {
                        a.push(name.clone());
                    }
                }
            }
        }
    }
}

/// What the declarations read of the parent's variables.
fn var_reads(decls: &[Declaration]) -> VarReads {
    let mut out = VarReads::Nothing;
    for d in decls {
        if d.name.starts_with("--") {
            return VarReads::All;
        }
        if !has_var(&d.value) {
            continue;
        }
        let v = d.value.as_str();
        if find_fn(v, 0, b"if(").is_some() {
            return VarReads::All;
        }
        // every `var(--name`, also those in fallbacks
        let mut names = Vec::new();
        let mut i = 0;
        while let Some(p) = find_var(v, i) {
            let args = p + 4;
            let Some((close, comma)) = find_close(v, args) else { return VarReads::All };
            let name = v[args..comma.unwrap_or(close)].trim();
            if !name.starts_with("--") {
                return VarReads::All;
            }
            names.push(std::sync::Arc::from(name));
            i = args;
        }
        out.add(&VarReads::Names(names));
    }
    out
}

/// The value has a `var()` or an `if()`: it is worked out with the
/// variables of the node.
pub fn has_var(v: &str) -> bool {
    // (most values have no function at all)
    v.as_bytes().contains(&b'(') && (find_var(v, 0).is_some() || find_fn(v, 0, b"if(").is_some())
}

/// Byte offset of the next `var(` (any case) at or after `from`, outside
/// quoted strings and not part of a longer name like `myvar(`.
fn find_var(v: &str, from: usize) -> Option<usize> {
    find_fn(v, from, b"var(")
}

/// Byte offset of the next `name(` (`name` lowercase with its `(`, any
/// case in `v`) at or after `from`, outside quoted strings and not part
/// of a longer name.
fn find_fn(v: &str, from: usize, name: &[u8]) -> Option<usize> {
    let b = v.as_bytes();
    let mut i = from;
    let mut quote = 0u8;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if (c | 0x20) == name[0]
            && b.len() >= i + name.len()
            && b[i..i + name.len()].eq_ignore_ascii_case(name)
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_'))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Byte offset of the `)` closing the bracket opened just before `from`,
/// and of the first top-level `,` (if any).
fn find_close(v: &str, from: usize) -> Option<(usize, Option<usize>)> {
    let b = v.as_bytes();
    let mut depth = 0u32;
    let mut quote = 0u8;
    let mut comma = None;
    let mut i = from;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else {
            match c {
                b'"' | b'\'' => quote = c,
                b'(' | b'[' | b'{' => depth += 1,
                b')' if depth == 0 => return Some((i, comma)),
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b',' if depth == 0 && comma.is_none() => comma = Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// [`substitute`] with the variables of a node.
pub(crate) fn substitute_with(v: &str, vars: &Vars) -> Option<String> {
    substitute(v, &mut |n| vars.get(n).cloned(), 0)
}

/// Replace every `var(--name[, fallback])` in `v`. Returns `None` when a
/// variable is missing and has no fallback (or the value is malformed).
fn substitute(v: &str, lookup: &mut dyn FnMut(&str) -> Option<String>, depth: u32) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = String::with_capacity(v.len());
    let mut i = 0;
    while let Some(p) = find_var(v, i) {
        out.push_str(&v[i..p]);
        let args = p + 4;
        let (close, comma) = find_close(v, args)?;
        let name = v[args..comma.unwrap_or(close)].trim();
        if !name.starts_with("--") {
            return None;
        }
        match lookup(name) {
            Some(val) => out.push_str(&val),
            None => {
                let fallback = v[comma? + 1..close].trim();
                out.push_str(&substitute(fallback, lookup, depth + 1)?);
            }
        }
        if out.len() > MAX_VALUE_LEN {
            return None;
        }
        i = close + 1;
    }
    out.push_str(&v[i..]);
    if find_fn(&out, 0, b"if(").is_some() {
        return choose_ifs(&out, lookup, depth);
    }
    Some(out)
}

/// Replace every `if()` of `v` (CSS Values 5) by the value of its first
/// branch whose condition holds: `if(style(--x: 1): 10px; else: 20px)`.
/// The conditions are `style(--name: value)` (the variable has that
/// value), `style(--name)` (it has a value), `else`, and `not`, `and`
/// and `or` of them, and `media(query)` and `supports(condition)` (asked
/// through `lookup` under [`COND`]). No branch holds: the value is not
/// valid (`None`).
fn choose_ifs(v: &str, lookup: &mut dyn FnMut(&str) -> Option<String>, depth: u32) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = String::with_capacity(v.len());
    let mut i = 0;
    while let Some(p) = find_fn(v, i, b"if(") {
        out.push_str(&v[i..p]);
        let args = p + 3;
        let (close, _) = find_close(v, args)?;
        let mut chosen = None;
        for branch in split_top(&v[args..close], b';') {
            let (cond, value) = split_once_top(branch, b':')?;
            if condition(cond.trim(), lookup)? {
                chosen = Some(value.trim());
                break;
            }
        }
        // (an `if()` inside the chosen value)
        out.push_str(&choose_ifs(chosen?, lookup, depth + 1)?);
        i = close + 1;
    }
    out.push_str(&v[i..]);
    Some(out)
}

/// Does the condition of an `if()` branch hold? `None`: it is not valid.
fn condition(c: &str, lookup: &mut dyn FnMut(&str) -> Option<String>) -> Option<bool> {
    let lower = c.to_ascii_lowercase();
    if lower == "else" {
        return Some(true);
    }
    if let Some(rest) = lower.strip_prefix("not ") {
        return condition(&c[c.len() - rest.len()..], lookup).map(|b| !b);
    }
    // `a and b`, `a or b` (one kind of joiner, as in @media)
    for (word, all) in [(" and ", true), (" or ", false)] {
        let parts = split_word_top(c, word);
        if parts.len() > 1 {
            let mut result = all;
            for part in parts {
                let holds = condition(part.trim(), lookup)?;
                result = if all { result && holds } else { result || holds };
            }
            return Some(result);
        }
    }
    let inner = |name: &str| lower.strip_prefix(name).and_then(|r| r.strip_suffix(')')).map(|_| &c[name.len()..c.len() - 1]);
    if let Some(q) = inner("style(") {
        let q = q.trim();
        return Some(match split_once_top(q, b':') {
            Some((name, want)) => lookup(name.trim()).is_some_and(|v| v.trim() == want.trim()),
            None => q.starts_with("--") && lookup(q).is_some(),
        });
    }
    if inner("media(").is_some() || inner("supports(").is_some() {
        return Some(lookup(&format!("{COND}{c}")).is_some());
    }
    // (a condition in parentheses)
    if let Some(q) = c.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        return condition(q.trim(), lookup);
    }
    None
}

/// `v` split at the top-level bytes `sep` (outside brackets and quotes).
fn split_top(v: &str, sep: u8) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start) = (0u32, 0u8, 0);
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else {
            match c {
                b'"' | b'\'' => quote = c,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                _ if c == sep && depth == 0 => {
                    out.push(&v[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    out.push(&v[start..]);
    out.retain(|p| !p.trim().is_empty());
    out
}

/// `v` split at its first top-level `sep`.
fn split_once_top(v: &str, sep: u8) -> Option<(&str, &str)> {
    let (mut depth, mut quote) = (0u32, 0u8);
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else {
            match c {
                b'"' | b'\'' => quote = c,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                _ if c == sep && depth == 0 => return Some((&v[..i], &v[i + 1..])),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// `v` split at the top-level word `word` (with its spaces, any case).
fn split_word_top<'a>(v: &'a str, word: &str) -> Vec<&'a str> {
    let lower = v.to_ascii_lowercase();
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, c) in lower.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 && i >= start && lower[i..].starts_with(word) => {
                out.push(&v[start..i]);
                start = i + word.len();
            }
            _ => {}
        }
    }
    out.push(&v[start..]);
    out
}

enum VarState {
    Todo,
    /// Being resolved; `cycle` is set when a reference loops back to it.
    Busy {
        cycle: bool,
    },
    Done(Option<String>),
}

/// Resolves this element's own custom properties. Per CSS, every property
/// in a reference cycle is invalid (treated as undefined, so `var(--x, fb)`
/// uses `fb`), and so is one that uses an undefined variable with no fallback.
/// A registered property with a value that does not fit its syntax (or is
/// invalid as above) keeps the value it has without the declaration: the
/// parent's, which is its initial value when it does not inherit (CSS:
/// invalid at computed-value time, `unset`).
struct VarResolver<'a, 'b> {
    own: &'b [Winner<'a>],
    parent: &'b Vars,
    typed: Typed<'b>,
    registered: &'b FxMap<String, (bool, Option<String>)>,
    conds: &'b ValueConds,
    state: Vec<VarState>,
    stack: Vec<usize>,
}

impl VarResolver<'_, '_> {
    fn lookup(&mut self, name: &str) -> Option<String> {
        if let Some(c) = name.strip_prefix(COND) {
            return self.conds.holds(c).then(String::new);
        }
        match self.own.binary_search_by(|p| p.name.cmp(name)) {
            Ok(i) => self.resolve(i),
            Err(_) => self.parent.get(name).cloned(),
        }
    }

    fn resolve(&mut self, i: usize) -> Option<String> {
        match &self.state[i] {
            VarState::Done(v) => return v.clone(),
            VarState::Busy { .. } => {
                let from = self.stack.iter().position(|&k| k == i).unwrap_or(0);
                for &k in &self.stack[from..] {
                    self.state[k] = VarState::Busy { cycle: true };
                }
                return None;
            }
            VarState::Todo => {}
        }
        // a chain of properties that name each other: one call per link.
        // A chain that is too long is invalid, like a missing variable.
        if self.stack.len() >= MAX_VAR_CHAIN {
            return None;
        }
        self.state[i] = VarState::Busy { cycle: false };
        self.stack.push(i);
        let (name, raw) = (self.own[i].name, self.own[i].value);
        // inherit, initial, unset, revert (revert-layer was rolled back):
        // the parent's value, or the initial one (none for a property
        // that is not registered: the guaranteed-invalid value)
        if let Some(keyword) = crate::css_wide(raw) {
            let reg = self.registered.get(name);
            let inherits = reg.is_none_or(|r| r.0);
            let value = match keyword {
                crate::CssWide::Inherit => self.parent.get(name).cloned(),
                crate::CssWide::Unset | crate::CssWide::Revert | crate::CssWide::RevertLayer if inherits => self.parent.get(name).cloned(),
                _ => reg.and_then(|r| r.1.clone()),
            };
            self.state[i] = VarState::Done(value.clone());
            return value;
        }
        let value = if has_var(raw) { substitute(raw, &mut |n| self.lookup(n), 0) } else { Some(raw.to_string()) };
        self.stack.pop();
        let mut value = if matches!(self.state[i], VarState::Busy { cycle: true }) { None } else { value };
        if let Some((typed, fits)) = self.typed
            && let Some(syntax) = typed.get(name)
            && value.as_deref().is_none_or(|v| !fits(syntax, v.trim()))
        {
            value = self.parent.get(name).cloned();
        }
        self.state[i] = VarState::Done(value.clone());
        value
    }
}

fn resolve_vars(own: &[Winner], parent: &Vars, typed: Typed, registered: &FxMap<String, (bool, Option<String>)>, conds: &ValueConds) -> Vars {
    let mut vars = parent.clone();
    if own.is_empty() {
        return vars;
    }
    let mut r = VarResolver { own, parent, typed, registered, conds, state: own.iter().map(|_| VarState::Todo).collect(), stack: Vec::new() };
    for (i, name) in own.iter().map(|p| p.name).enumerate() {
        match r.resolve(i) {
            Some(v) => {
                vars.insert(name.to_string(), v);
            }
            None => {
                vars.remove(name);
            }
        }
    }
    vars
}

/// The list of `StyleIndex::text_pseudo` that holds the rules of `g`.
fn text_slot(g: crate::Generated) -> usize {
    match g {
        crate::Generated::FirstLetter => 1,
        crate::Generated::Placeholder => 2,
        _ => 0,
    }
}
