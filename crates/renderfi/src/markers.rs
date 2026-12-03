//! `display: list-item`: list markers (CSS Lists 3).
//!
//! A node whose style has `display: list-item` gets a marker: a child node
//! of the type `li-marker`, a text node that `::marker` rules style (rf-markup
//! matches `x::marker` against an `li-marker` node whose parent fits `x`).
//! Its text comes from the `content` of a `::marker` rule, else from
//! `list-style-type` (a built-in counter style, an `@counter-style` rule,
//! `symbols()` or a string) or its picture from `list-style-image`, with
//! the value of the `list-item` counter at the item (counters.rs): every
//! list item adds one to that counter.
//!
//! `list-style-position: outside` (the default) puts the marker before the
//! start of the item, out of the flow (`position: absolute`, its end at the
//! start of the item's padding box). `inside` puts it in the flow: as the
//! first word of the item's first text when the item starts with a text
//! node, else as a line of its own before the first box (as on the web).
//!
//! The markers are kept right after each update, for the list items that
//! can have changed only: an item or a marker that was styled, an item
//! whose counter changed, and every item after a change of the tree's
//! structure or a new style of a node above an item (`markers_sync`). An
//! update that styles other nodes (a hover over a button) looks at no
//! item. Without a list item none of this runs.
//!
//! Markers belong to the engine: the app should not move, change or
//! destroy them.

use crate::*;
use rf_util::FastSet;

/// The list items of one `Ui`.
#[derive(Default)]
pub(crate) struct Markers {
    /// The nodes whose style has `display: list-item`.
    pub items: FastSet<NodeId>,
    /// `Context::structure_version` when dead items were last dropped.
    structure: u64,
    /// `Context::structure_version` when every item was last looked at
    /// (`markers_sync`).
    synced: u64,
    /// The nodes above the items. A new style of one of them can change
    /// what the items inherit (`list-style-type` on a `ul`) or hide them.
    /// (It may hold nodes that are above no item any more: they only cost
    /// a look at every item.)
    above: FastSet<NodeId>,
    /// Look at every item in the next `markers_sync`: the nodes the last
    /// updates styled were not kept.
    all: bool,
    /// How many items `markers_sync` looked at (for tests: a change that
    /// is not about a list looks at none).
    pub(crate) looked: u64,
}

/// The type of markers.
pub(crate) const MARKER: &str = "li-marker";

/// What a marker shows.
#[derive(Clone, Debug, PartialEq)]
enum Want {
    Text(String),
    Image(String),
    /// `::marker { content: none }`: the marker is kept, hidden (its
    /// rule is read from it).
    Hidden,
}

impl Ui {
    /// Register the type of markers (once). The HTML preset registers it
    /// too, with the same defaults.
    pub(crate) fn marker_type(&mut self) {
        if self.ctx.registry().find(self.ctx.intern(MARKER)).is_some() {
            return;
        }
        let length = |s: &str| rf_core::Length::parse(s).map_or(Value::Null, Value::Length);
        let defaults = [
            ("position", Value::from("absolute")),
            ("top", length("0")),
            ("white-space", Value::from("pre")),
            ("font-variant-numeric", Value::from("tabular-nums")),
            ("text-transform", Value::from("none")),
        ];
        // (the names and bases are fixed: this cannot fail)
        let _ = self.ctx.add_type(MARKER, "text", "The marker of a list item (display: list-item), styled by ::marker rules.", &defaults, vec![crate::generated::content_prop()]);
    }

    /// Before the counters: take the list items the last styling found,
    /// and drop the ones that are no list items any more.
    pub(crate) fn markers_items(&mut self) {
        let seen = std::mem::take(&mut self.frame.list_items_seen);
        if seen.is_empty() && self.markers.items.is_empty() {
            return;
        }
        let item = crate::counters::user::LIST_ITEM;
        for n in seen {
            if self.markers.items.insert(n) {
                self.counters.set_user(n, item, true);
                self.note_above(n);
            }
        }
        // (the styled nodes were not kept in this update: `markers_sync`
        // cannot know which items changed)
        if !self.frame.keep_styled {
            self.markers.all = true;
        }
        // (an item styled again that is no list item now)
        let gone: Vec<NodeId> = self.frame.styled_nodes.iter().copied().filter(|n| self.markers.items.contains(n) && !self.is_list_item(*n)).collect();
        let version = self.ctx.structure_version();
        let mut dead = Vec::new();
        if version != self.markers.structure {
            self.markers.structure = version;
            dead = self.markers.items.iter().copied().filter(|&n| self.ctx.node(n).is_none()).collect();
        }
        for n in gone.iter().chain(&dead) {
            self.markers.items.remove(n);
            self.counters.set_user(*n, item, false);
        }
        for n in gone {
            if let Some(m) = self.find_marker(n) {
                let _ = self.ctx.destroy(m);
            }
        }
        if !self.markers.items.is_empty() {
            self.marker_type();
            // list items count, and their styles are followed
            self.counters.on = true;
            self.frame.keep_styled = true;
        }
    }

    /// True when the node's style has `display: list-item` (last update).
    fn is_list_item(&self, node: NodeId) -> bool {
        self.frame.layout(node).is_some_and(|l| l.style.list_item && l.style.layout.display != rf_layout::Display::None)
    }

    /// The nodes above the item `li` go into `Markers::above`.
    fn note_above(&mut self, li: NodeId) {
        let mut at = self.ctx.node(li).and_then(|n| n.parent);
        while let Some(p) = at {
            // (the nodes above `p` are in it already)
            if !self.markers.above.insert(p) {
                break;
            }
            at = self.ctx.node(p).and_then(|n| n.parent);
        }
    }

    /// After the counters: every list item has the marker it should have.
    /// True when a marker was made, changed, moved or removed (the caller
    /// updates again).
    ///
    /// Only the items that can have changed are looked at: an item or a
    /// marker that was styled, and an item whose counter changed. Every
    /// item is looked at after a change of the tree's structure, and when
    /// a node above an item was styled (what the items inherit, or
    /// whether they show, may be new). A hover over a button looks at
    /// no item.
    pub(crate) fn markers_sync(&mut self, styled: bool) -> bool {
        if self.markers.items.is_empty() {
            return false;
        }
        // (the nodes styled since the markers were last kept: also in an
        // earlier round of this update)
        let styled = styled || !self.frame.styled_nodes.is_empty();
        if !(styled || !self.counters.changed.is_empty()) {
            return false;
        }
        let version = self.ctx.structure_version();
        let mut all = std::mem::take(&mut self.markers.all) || version != self.markers.synced;
        let mut items: Vec<NodeId> = Vec::new();
        if !all {
            let marker = self.ctx.lookup_atom(MARKER).and_then(|a| self.ctx.registry().find(a));
            let parent = |n: NodeId| self.ctx.node(n).and_then(|x| x.parent);
            for &n in self.frame.styled_nodes.iter().chain(&self.counters.changed) {
                if self.markers.above.contains(&n) {
                    all = true;
                    break;
                }
                if self.markers.items.contains(&n) {
                    items.push(n);
                }
                // a marker: its item is its parent, or the node above the
                // text it is the first word of (`::marker` rules are read
                // from the marker)
                if marker.is_some() && self.ctx.node(n).map(|x| x.ty) == marker {
                    items.extend(std::iter::successors(parent(n), |&p| parent(p)).take(2).filter(|p| self.markers.items.contains(p)));
                }
            }
        }
        if all {
            items = self.markers.items.iter().copied().collect();
            self.markers.above.clear();
            for &li in &items {
                self.note_above(li);
            }
        }
        // (the same order in every run: node ids come out the same)
        rf_util::sort::sort(&mut items);
        items.dedup();
        self.markers.looked += items.len() as u64;
        let mut changed = false;
        for li in items {
            if self.ctx.node(li).is_none_or(|n| n.parent.is_none()) {
                continue;
            }
            // an item in a hidden part of the tree is no list item (it is
            // not styled there): it has no marker and counts for nothing
            if !self.shown(li) {
                self.markers.items.remove(&li);
                self.counters.set_user(li, crate::counters::user::LIST_ITEM, false);
                if let Some(m) = self.find_marker(li) {
                    changed |= self.ctx.destroy(m).is_ok();
                }
                continue;
            }
            let want = self.marker_want(li);
            // (a text holds no boxes outside its lines: its marker is its first word)
            let inside = self.is_text(li) || self.inherited_value(li, atoms::LIST_STYLE_POSITION).is_some_and(|v| self.word(&v).as_deref() == Some("inside"));
            changed |= self.set_list_marker(li, want, inside).unwrap_or(false);
        }
        // (a marker that was made or moved changed the tree: the next
        // call looks at every item once more)
        self.markers.synced = version;
        changed
    }

    /// The node and the nodes above it are laid out and not `display: none`.
    fn shown(&self, node: NodeId) -> bool {
        std::iter::successors(Some(node), |&n| self.ctx.node(n).and_then(|x| x.parent)).all(|n| self.frame.layout(n).is_some_and(|l| l.style.layout.display != rf_layout::Display::None))
    }

    /// The value of inherited property `prop` at `node`: declared on it or
    /// on the nearest node above that declares it.
    pub(crate) fn inherited_value(&self, node: NodeId, prop: Atom) -> Option<Value> {
        let mut at = Some(node);
        while let Some(n) = at {
            match self.frame.declared(&self.ctx, n, prop) {
                Some(v) if !matches!(self.word(&v).as_deref().map(str::trim), Some("inherit" | "unset" | "") | None) => return Some(v),
                _ => at = self.ctx.node(n).and_then(|x| x.parent),
            }
        }
        None
    }

    /// The text of a string or a word value.
    pub(crate) fn word(&self, v: &Value) -> Option<String> {
        match v {
            Value::String(s) => Some(s.to_string()),
            Value::Atom(a) => self.ctx.atom_name(*a).map(|s| s.to_string()),
            _ => None,
        }
    }

    /// Set the word (an enum value) `word` of `prop` on `node`. True when it changed.
    fn set_word(&mut self, node: NodeId, prop: Atom, word: &str) -> Result<bool, Error> {
        if self.ctx.get_set(node, prop).is_some_and(|v| self.word(v).as_deref() == Some(word)) {
            return Ok(false);
        }
        self.ctx.set(node, prop, word)?;
        Ok(true)
    }

    /// What the marker of `li` shows: the `content` of its `::marker`
    /// rule, else its `list-style-image`, else the text of its
    /// `list-style-type` with the `list-item` counter. `None`: no marker
    /// (`none`).
    fn marker_want(&self, li: NodeId) -> Option<Want> {
        let n = self.counters.at(li).and_then(|s| s.iter().find(|(name, _)| &**name == "list-item")).and_then(|(_, v)| v.last().copied()).unwrap_or(1);
        let styles = self.style_index.as_ref().map(|i| i.counter_styles());
        // `::marker { content: ... }` (on the marker made before)
        let content = self.find_marker(li).zip(self.ctx.lookup_atom("content")).and_then(|(m, a)| self.frame.declared(&self.ctx, m, a)).and_then(|v| self.word(&v));
        if let Some(c) = content.as_deref().map(str::trim).filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("normal")) {
            let Some(parsed) = rf_markup::parse_content(c) else { return Some(Want::Hidden) };
            let values = |name: &str| self.counters.at(li).and_then(|s| s.iter().find(|(x, _)| &**x == name)).map(|(_, v)| v.clone()).unwrap_or_default();
            let attr = |name: &str| self.ctx.lookup_atom(name).and_then(|a| self.ctx.get_set(li, a)).and_then(|v| self.word(v));
            let env = rf_markup::ContentEnv { attr: &attr, counters: Some(&values), styles, quotes: Some(&[]), depth: 0 };
            let Some((items, _)) = parsed.eval(&env) else { return Some(Want::Hidden) };
            return Some(match items.as_slice() {
                [rf_markup::ContentItem::Url(u)] => Want::Image(u.clone()),
                _ => Want::Text(items.iter().filter_map(|i| if let rf_markup::ContentItem::Text(t) = i { Some(t.as_str()) } else { None }).collect()),
            });
        }
        let image = self.inherited_value(li, atoms::LIST_STYLE_IMAGE).and_then(|v| self.word(&v));
        if let Some(url) = image.as_deref().and_then(url_of) {
            return Some(Want::Image(url));
        }
        let kind = self.inherited_value(li, atoms::LIST_STYLE_TYPE).and_then(|v| self.word(&v));
        let kind = kind.as_deref().map(str::trim).filter(|k| !k.is_empty() && *k != "initial").unwrap_or("disc");
        // (the prefix and suffix of the style: `3. `, `• `; a string as it is)
        let text = match styles {
            Some(s) => s.marker(n, kind),
            None => rf_markup::marker_text(n, kind),
        }?;
        Some(Want::Text(text))
    }

    /// The marker of `li`: its first child (or second, after a `::before`
    /// node), or the first child of its first text (an inside marker).
    pub(crate) fn find_marker(&self, li: NodeId) -> Option<NodeId> {
        let ty = self.ctx.registry().find(self.ctx.lookup_atom(MARKER)?)?;
        let is_marker = |c: NodeId| self.ctx.node(c).is_some_and(|n| n.ty == ty);
        let node = self.ctx.node(li)?;
        node.children.iter().take(2).copied().find(|&c| is_marker(c)).or_else(|| {
            node.children.iter().take(2).filter_map(|&c| self.ctx.node(c)?.children.first().copied()).find(|&g| is_marker(g))
        })
    }

    /// True for a node of the type `text` (or one made from it).
    fn is_text(&self, node: NodeId) -> bool {
        let registry = self.ctx.registry();
        registry.find(atoms::TEXT).zip(self.ctx.node(node)).is_some_and(|(text, n)| registry.is_a(n.ty, text))
    }

    /// Where an inside marker of `li` goes: its first text child, when the
    /// first child that is not the marker or a `::before` node is a text.
    fn inside_host(&self, li: NodeId, marker: Option<NodeId>) -> Option<NodeId> {
        let text = self.ctx.registry().find(atoms::TEXT)?;
        let registry = self.ctx.registry();
        let first = self.ctx.node(li)?.children.iter().copied().find(|&c| Some(c) != marker && !self.is_generated(c))?;
        let ty = self.ctx.node(first)?.ty;
        (registry.is_a(ty, text) && !self.is_generated(first) && self.ctx.node(first)?.ty != registry.find(self.ctx.lookup_atom(MARKER)?)?).then_some(first)
    }

    /// Make, change, move or remove the marker of `li`. True when
    /// something changed.
    fn set_list_marker(&mut self, li: NodeId, want: Option<Want>, inside: bool) -> Result<bool, Error> {
        let have = self.find_marker(li);
        let Some(want) = want else {
            return match have {
                Some(m) => self.ctx.destroy(m).map(|_| true),
                None => Ok(false),
            };
        };
        let mut changed = false;
        let m = match have {
            Some(m) => m,
            None => {
                self.marker_type();
                changed = true;
                self.ctx.create(MARKER)?
            }
        };
        // the text, or a picture in it
        let (text, src) = match &want {
            Want::Text(t) => (t.as_str(), None),
            Want::Image(u) => ("", Some(u.as_str())),
            Want::Hidden => ("", None),
        };
        if self.ctx.get_set(m, atoms::TEXT).and_then(Value::as_str).unwrap_or("") != text {
            self.ctx.set(m, atoms::TEXT, text)?;
            changed = true;
        }
        let picture = self.ctx.node(m).and_then(|n| n.children.first().copied());
        match (picture, src) {
            (Some(p), None) => {
                self.ctx.destroy(p)?;
                changed = true;
            }
            (Some(p), Some(src)) => {
                if self.ctx.get_set(p, atoms::SRC).and_then(Value::as_str) != Some(src) {
                    self.ctx.set(p, atoms::SRC, src)?;
                    changed = true;
                }
            }
            (None, Some(src)) => {
                let p = self.ctx.create("image")?;
                self.ctx.set(p, atoms::SRC, src)?;
                self.ctx.insert_child(m, 0, p)?;
                changed = true;
            }
            (None, None) => {}
        }
        // outside: out of the flow; inside: in it, as a word of the first text
        changed |= self.set_word(m, atoms::POSITION, if inside { "static" } else { "absolute" })?;
        // (its end at the start of the item: a logical side, so it is set
        // on the node, where the cascade turns it into left or right)
        let end = rf_core::Length::parse("100%").map_or(Value::Null, Value::Length);
        if self.ctx.get_set(m, atoms::INSET_INLINE_END) != Some(&end) {
            self.ctx.set(m, atoms::INSET_INLINE_END, end)?;
            changed = true;
        }
        let host = if inside { self.inside_host(li, Some(m)).unwrap_or(li) } else { li };
        // (in a text it flows like a word)
        let in_text = host != li || self.is_text(li);
        let display = match want {
            Want::Hidden => "none",
            _ if in_text => "inline",
            _ => "flex",
        };
        changed |= self.set_word(m, atoms::DISPLAY, display)?;
        // first, or second after a `::before` node of the item
        let children = self.ctx.node(host).map_or(&[][..], |n| &n.children);
        let at = if host == li && children.first().is_some_and(|&c| c != m && self.is_generated(c)) { 1 } else { 0 };
        if self.ctx.node(m).and_then(|n| n.parent) != Some(host) || children.get(at) != Some(&m) {
            self.ctx.insert_child(host, at, m)?;
            changed = true;
        }
        Ok(changed)
    }
}

/// The address in a `url(...)` value (quotes removed). `None` for `none`
/// and for what is not a `url()`.
fn url_of(value: &str) -> Option<String> {
    let v = value.trim();
    let inner = v.strip_prefix("url(")?.strip_suffix(')')?.trim();
    let inner = inner.strip_prefix(['"', '\'']).and_then(|s| s.strip_suffix(['"', '\''])).unwrap_or(inner);
    (!inner.is_empty()).then(|| inner.to_string())
}
