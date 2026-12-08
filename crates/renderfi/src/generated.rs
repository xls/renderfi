//! `::before` and `::after`: generated nodes.
//!
//! A node that fits a `::before` (or `::after`) rule whose `content` is
//! text gets a real child node of the type `pseudo-before` (or
//! `pseudo-after`), a text node, as its first (or last) child. The rule
//! styles that child through the normal cascade (`rf_markup` matches a
//! `x::before` selector against a `pseudo-before` node whose parent fits
//! `x`). Only a selector that names the pseudo-element matches a
//! generated node or a piece of it (`.x > *` does not, as on the web), and
//! selectors do not count generated nodes as children (`:empty`,
//! `:first-child`, `:nth-child()`, `+`, `~`).
//!
//! The children are kept right after each update, for the nodes that were
//! styled in it: only a styled node can fit other rules than before. When
//! one was made, changed or removed, the update runs again. Without a
//! `::before` or `::after` rule in the sheets none of this runs.
//!
//! A `content` with a picture (`url()`, a gradient) makes the generated
//! node a text with pieces: a `span` per run of text and an `image` (or,
//! for a gradient, a `box` with that background) per picture, in order.
//! The quote keywords take their depth from the counter walk
//! (counters.rs). The text after a `/` is what screen readers say in
//! place of the content (access.rs).
//!
//! Generated nodes belong to the engine: the app should not move, change
//! or destroy them.

use crate::frame::{El, ElEnv};
use crate::*;
use rf_markup::{ContentItem, Generated};

/// The generated nodes of one `Ui`.
#[derive(Default)]
pub(crate) struct GeneratedNodes {
    /// Per node with a generated child: its `::before` and `::after` node.
    of: rf_util::FastMap<NodeId, [Option<NodeId>; 2]>,
    /// `Context::structure_version` when dead nodes were last dropped from `of`.
    structure: u64,
    /// How many updates in a row ran again for generated nodes.
    pub depth: u8,
    /// The generated nodes with an alternative text (`content: ... / "alt"`).
    pub alt: rf_util::FastMap<NodeId, String>,
    /// The new nodes whose generated children [`Ui::early_generated`] made
    /// as they will be (sorted): the look after the update passes them
    /// over. With the versions of the tree and its properties then: a
    /// change after that, before the styles, and the list does not count.
    settled: Vec<NodeId>,
    settled_at: (u64, u64, u64),
}

impl GeneratedNodes {
    /// The style index is another one: the rules of the new one were not
    /// asked ([`Ui::early_generated`]).
    pub(crate) fn forget_early(&mut self) {
        self.settled.clear();
    }
}

/// What one generated node of a host should be: (host, 0 before or 1
/// after, what it shows, it shows counters or quotes, its quote steps).
type Wanted = (NodeId, usize, Option<Shown>, bool, Vec<i8>);

/// What a generated node shows: its pieces and its alternative text.
pub(crate) struct Shown {
    items: Vec<ContentItem>,
    alt: Option<String>,
    /// For a node not made yet: its rules make it a box of its own (see
    /// `StyleIndex::generated_is_box`), not a piece of a line.
    boxed: Option<bool>,
}

/// The size of a picture without a size of its own (a gradient), as on
/// the web (the default object size).
const DEFAULT_OBJECT: (f32, f32) = (300.0, 150.0);

/// How often one update may run again because generated nodes changed
/// (a rule whose match depends on its own generated node would go on).
pub(crate) const PASSES: u8 = 4;

impl Ui {
    /// After the rule index was made: turn generated nodes on when a sheet
    /// has `::before` or `::after`. `props` takes the attributes their
    /// `content` reads: a change of one restyles the node.
    pub(crate) fn generated_setup(&mut self, props: &mut Vec<Atom>) {
        // counters (counters.rs) need the styled nodes too
        self.counters.on = self.html_preset() || !self.markers.items.is_empty() || self.style_index.as_ref().is_some_and(|i| i.uses_counters());
        let Some(index) = self.style_index.as_ref().filter(|i| i.has_generated()) else {
            // (the nodes that are left go at the next update: every node is styled then)
            self.frame.keep_styled = !self.generated.of.is_empty() || self.counters.on;
            return;
        };
        props.extend(index.generated_attrs().iter().filter_map(|name| self.ctx.lookup_atom(name)));
        self.frame.keep_styled = true;
        if self.frame.generated == 0 {
            let content = || vec![content_prop()];
            let before = self.ctx.add_type(Generated::Before.tag(), "text", "The node a ::before rule makes: the first child of the node the rule fits.", &[], content());
            let after = self.ctx.add_type(Generated::After.tag(), "text", "The node an ::after rule makes: the last child of the node the rule fits.", &[], content());
            // (the two types are known by one number: they must follow each other)
            if let (Ok(b), Ok(a)) = (before, after)
                && a.0 == b.0 + 1
            {
                self.frame.generated = b.0;
            }
        }
    }

    /// Before the styles of a frame: put the generated nodes of the nodes
    /// whose child list changed back in the first and in the last place
    /// (the app may have put children around them). The selectors count
    /// on these places: with a `::before` node between two children, a
    /// sibling combinator or a `:has()` would not see past it, and what
    /// was styled then would stay wrong.
    pub(crate) fn place_generated(&mut self) {
        if self.generated.of.is_empty() {
            return;
        }
        let tree = self.ctx.tree();
        let hosts: Vec<(NodeId, [Option<NodeId>; 2])> = tree
            .changed()
            .iter()
            .filter(|&&id| tree.get(id).is_some_and(|n| n.dirty & rf_core::tree::dirty::CHILDREN != 0))
            .filter_map(|&id| Some((id, *self.generated.of.get(&id)?)))
            .collect();
        for (host, nodes) in hosts {
            for (k, g) in nodes.into_iter().enumerate() {
                let Some(g) = g.filter(|&g| self.generated_host(g) == Some(host)) else { continue };
                let _ = self.place_generated_node(host, k, g, None);
            }
        }
    }

    /// Before the styles of a frame: the new nodes (no update has styled
    /// them) get the generated children their rules ask for now, when the
    /// `content` can be told without their styles: text. The style pass
    /// then styles them with their hosts, and the look after the update
    /// ([`Ui::sync_generated`]) finds them as they should be: a page of
    /// new rows is one update, not two. A `content` with a counter, a
    /// quote or a picture waits for that look. It also looks again at
    /// every new node when a `content` in the sheets reads a variable or
    /// a rule is in an `@container`; else it passes over the new nodes
    /// that were given their children here (`settled`).
    pub(crate) fn early_generated(&mut self) {
        use rf_core::tree::dirty::SELECTORS;
        self.generated.settled.clear();
        if !self.frame.keep_styled || self.frame.generated == 0 || !self.style_index.as_ref().is_some_and(|i| i.has_generated()) {
            return;
        }
        let (ctx, frame) = (&self.ctx, &self.frame);
        let new_here = |id: NodeId| frame.never_styled(id) && ctx.node(id).is_some_and(|n| n.dirty & SELECTORS != 0);
        // (in the tree: under a node that was styled, through new nodes
        // only; what is known of a new node is kept for the ones below it,
        // so a page of new rows costs one step per node)
        let mut known: rf_util::FastMap<NodeId, bool> = rf_util::FastMap::default();
        let mut path: Vec<NodeId> = Vec::new();
        let mut in_tree = |id: NodeId| {
            path.clear();
            let mut at = id;
            let answer = loop {
                if let Some(&k) = known.get(&at) {
                    break k;
                }
                path.push(at);
                match ctx.node(at).and_then(|n| n.parent) {
                    Some(p) if new_here(p) => at = p,
                    Some(p) => break !frame.never_styled(p),
                    None => break ctx.root() == Some(at),
                }
            };
            for &n in &path {
                known.insert(n, answer);
            }
            answer
        };
        let new: Vec<NodeId> = ctx.tree().changed().iter().copied().filter(|&id| new_here(id) && in_tree(id)).collect();
        if !new.is_empty() {
            self.generated_of(new, true);
            self.generated.settled_at = (self.ctx.structure_version(), self.ctx.layout_version(), self.ctx.paint_version());
        }
    }

    /// Right before the styles of a frame: the list of
    /// [`Ui::early_generated`] holds only when nothing changed since.
    pub(crate) fn early_generated_check(&mut self) {
        if !self.generated.settled.is_empty() && self.generated.settled_at != (self.ctx.structure_version(), self.ctx.layout_version(), self.ctx.paint_version()) {
            self.generated.settled.clear();
        }
    }

    /// Give the nodes styled in the last update the generated children
    /// their rules ask for. True when one was made, changed or removed.
    pub(crate) fn sync_generated(&mut self) -> bool {
        let mut styled = std::mem::take(&mut self.frame.styled_nodes);
        let base = self.frame.generated;
        // (every user whose counters changed since the last look: also in
        // a round of the update that ran before this one)
        let counted = std::mem::take(&mut self.counters.for_generated);
        // (the new nodes that have their generated children already)
        let settled = std::mem::take(&mut self.generated.settled);
        if !settled.is_empty() {
            styled.retain(|n| settled.binary_search(n).is_err());
        }
        if (styled.is_empty() && counted.is_empty()) || base == 0 {
            return false;
        }
        // a generated node that was styled: its display tells whether it
        // is a piece of the line of its host or a box (`generated_place`)
        let mut moved = false;
        for &g in &styled {
            if let Some(k) = self.ctx.node(g).map(|n| n.ty.0.wrapping_sub(base)).filter(|&k| k < 2)
                && let Some(host) = self.generated_host(g)
            {
                moved |= matches!(self.place_generated_node(host, k as usize, g, None), Ok(true));
            }
        }
        // the nodes whose counters changed show them again (counters.rs)
        for &n in &counted {
            match self.ctx.node(n) {
                Some(node) if node.ty.0.wrapping_sub(base) < 2 => styled.extend(self.generated_host(n)),
                Some(_) => styled.push(n),
                None => {}
            }
        }
        self.generated_of(styled, false) | moved
    }

    /// Give the nodes `styled` the generated children their rules ask
    /// for. True when one was made, changed or removed. `early`: before
    /// the nodes were styled ([`Ui::early_generated`]): a `content` with
    /// counters or quotes is left for later.
    fn generated_of(&mut self, mut styled: Vec<NodeId>, early: bool) -> bool {
        let base = self.frame.generated;
        // (see `early_generated`: the size of the window is the one of this update)
        let viewport = if early { self.gate_viewport } else { self.viewport };
        let mut settled: Vec<NodeId> = Vec::new();
        let settles = early && self.style_index.as_ref().is_some_and(|i| !i.generated_reads_styles());
        // the same order whatever was styled first: node ids then come out
        // the same in every UI that shows the same tree
        rf_util::sort::sort(&mut styled);
        styled.dedup();
        let version = self.ctx.structure_version();
        if version != self.generated.structure {
            self.generated.structure = version;
            let ctx = &self.ctx;
            self.generated.of.retain(|host, _| ctx.node(*host).is_some());
            self.generated.alt.retain(|g, _| ctx.node(*g).is_some());
        }
        // 1. what each styled node should have
        let mut wanted: Vec<Wanted> = Vec::new();
        // (the nodes that show counters, and the ones that stopped)
        let mut users: Vec<(NodeId, bool)> = Vec::new();
        {
            let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
            let env = ElEnv { type_names: types, atom_names: names, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: base, starting: rf_core::NodeId::NULL, names: None };
            let registry = self.ctx.registry();
            let is = |ty: TypeId, base: Atom| registry.find(base).is_some_and(|b| registry.is_a(ty, b));
            let no_vars = rf_markup::Vars::new();
            let styles = self.style_index.as_ref().map(|i| i.counter_styles()).filter(|s| !s.is_empty());
            for &host in &styled {
                let Some(node) = self.ctx.node(host) else { continue };
                // a generated node has none itself; a text field cannot hold one
                // (a span can: its node is a box in its text, or an item of an
                // inline-flex span)
                if node.ty.0.wrapping_sub(base) < 2 {
                    continue;
                }
                let el = El { ctx: &self.ctx, id: host, env: &env };
                // (a new node that no rule can fit by its id, classes and
                // tag: it gets none, and it has none to take away)
                if early && self.style_index.as_ref().is_some_and(|i| !i.generated_may_fit(el)) {
                    if settles {
                        settled.push(host);
                    }
                    continue;
                }
                let index = self.style_index.as_ref().filter(|_| !is(node.ty, atoms::INPUT));
                let vars = self.frame.vars_of(host).map_or(&no_vars, |v| &**v);
                let have = self.generated.of.get(&host).copied().unwrap_or_default();
                let mut waits = false;
                for (k, which) in [Generated::Before, Generated::After].into_iter().enumerate() {
                    let value = index.and_then(|i| i.generated_content(el, which, viewport, vars));
                    let parsed = value.as_deref().and_then(rf_markup::parse_content);
                    let steps: Vec<i8> = parsed.as_ref().map(|c| c.quote_steps().collect()).unwrap_or_default();
                    let counting = parsed.as_ref().is_some_and(|c| c.uses_counters()) || !steps.is_empty();
                    // (the counters are walked after the styles; the
                    // nodes of a picture are made before the hooks of
                    // their types run)
                    if early && (counting || parsed.as_ref().is_some_and(|c| c.has_images())) {
                        waits = true;
                        continue;
                    }
                    let g = have[k].filter(|&g| self.generated_host(g) == Some(host));
                    // (the counters at the generated node; before it is made, at the host)
                    let at = g.and_then(|g| self.counters.at(g)).or_else(|| self.counters.at(host));
                    let values = |name: &str| at.and_then(|s| s.iter().find(|(n, _)| &**n == name)).map(|(_, v)| v.clone()).unwrap_or_default();
                    let quotes = if steps.is_empty() { Vec::new() } else { self.quote_pairs(g.unwrap_or(host)) };
                    let attr = |name: &str| rf_markup::Element::attr(&el, name).map(str::to_string);
                    let env = rf_markup::ContentEnv { attr: &attr, counters: Some(&values), styles, quotes: Some(&quotes), depth: g.map_or(0, |g| self.counters.quote_depth(g)) };
                    // (a new node of a host whose content starts or ends
                    // with words: is it a piece of that line? Its rules,
                    // and before the host's styles, the host's `display`)
                    let boxed = || {
                        let i = index.filter(|_| g.is_none())?;
                        self.edge_line(host, k)?;
                        let items = || {
                            let set = self.ctx.get_set(host, atoms::DISPLAY).and_then(|v| self.word(v));
                            let display = set.or_else(|| i.declared(el, viewport, "display")).unwrap_or_default();
                            ["flex", "grid", "inline-flex", "inline-grid"].iter().any(|d| display.starts_with(d))
                        };
                        Some(i.generated_is_box(el, which, viewport) || (self.frame.computed_style(host).is_none() && items()))
                    };
                    let shown = parsed.and_then(|c| c.eval(&env)).map(|(items, alt)| Shown { items, alt, boxed: boxed() });
                    let content = crate::counters::user::CONTENT;
                    if counting || self.counters.is_user(host, content) || g.is_some_and(|g| self.counters.is_user(g, content)) {
                        users.push((host, counting));
                        users.extend(g.map(|g| (g, counting)));
                    }
                    wanted.push((host, k, shown, counting, steps));
                }
                if settles && !waits {
                    settled.push(host);
                }
            }
        }
        // 2. make it so
        let mut changed = false;
        for (host, k, shown, counting, steps) in wanted {
            let have = self.generated.of.get(&host).and_then(|g| g[k]).filter(|&g| self.generated_host(g) == Some(host));
            changed |= matches!(self.set_generated(host, k, have, shown), Ok(true));
            let now = self.generated.of.get(&host).and_then(|g| g[k]);
            // (a generated node made just now)
            if counting && let Some(g) = now {
                users.push((g, true));
            }
            if let Some(g) = now.or(have) {
                self.counters.set_quotes(g, if now.is_some() { steps } else { Vec::new() });
            }
        }
        // a node that shows counters: it and its generated nodes take part
        // in the next walk; one without values yet asks for one more pass
        rf_util::sort::sort_by_key(&mut users, |u| u.1); // (true wins: it comes last)
        for (n, user) in users {
            self.counters.set_user(n, crate::counters::user::CONTENT, user);
        }
        if early {
            self.generated.settled = settled;
            return changed;
        }
        changed |= self.counters.on && (styled.iter().any(|&h| self.counters.wants(h)) || self.generated.of.values().flatten().flatten().any(|&g| self.counters.wants(g)));
        if !self.style_index.as_ref().is_some_and(|i| i.has_generated()) {
            self.frame.keep_styled = !self.generated.of.is_empty() || self.counters.on;
        }
        changed
    }

    /// Make, change, move or remove generated node number `k` (0 before,
    /// 1 after) of `host`. True when something changed.
    fn set_generated(&mut self, host: NodeId, k: usize, have: Option<NodeId>, shown: Option<Shown>) -> Result<bool, Error> {
        let slot = |ui: &mut Ui, value: Option<NodeId>| {
            let entry = ui.generated.of.entry(host).or_default();
            entry[k] = value;
            if *entry == [None, None] {
                ui.generated.of.remove(&host);
            }
        };
        match (have, shown) {
            (None, None) => Ok(false),
            (Some(g), None) => {
                slot(self, None);
                self.generated.alt.remove(&g);
                self.ctx.destroy(g).map(|_| true)
            }
            (have, Some(shown)) => {
                let mut changed = false;
                let g = match have {
                    Some(g) => g,
                    None => {
                        let g = self.ctx.create(if k == 0 { Generated::Before.tag() } else { Generated::After.tag() })?;
                        slot(self, Some(g));
                        changed = true;
                        g
                    }
                };
                // one text: the node's own text; else pieces
                let one = matches!(shown.items.as_slice(), [ContentItem::Text(_)]);
                let text = match shown.items.as_slice() {
                    [ContentItem::Text(t)] => t.as_str(),
                    _ => "",
                };
                if self.ctx.get_set(g, atoms::TEXT).and_then(Value::as_str).unwrap_or("") != text {
                    self.ctx.set(g, atoms::TEXT, text)?;
                    changed = true;
                }
                changed |= self.set_content_pieces(g, if one { &[] } else { &shown.items })?;
                changed |= self.set_alt(g, shown.alt)?;
                // first or last, also after the app put children around it
                // (or in the line the host's content starts or ends with)
                changed |= self.place_generated_node(host, k, g, shown.boxed)?;
                Ok(changed)
            }
        }
    }

    /// The children of generated node `g` show `pieces`: a span per text,
    /// an image per `url()`, a box with the gradient per gradient. They
    /// are made again only when they differ. True when they changed.
    pub(crate) fn set_content_pieces(&mut self, g: NodeId, pieces: &[ContentItem]) -> Result<bool, Error> {
        let kids: Vec<NodeId> = self.ctx.node(g).map(|n| n.children.clone()).unwrap_or_default();
        if kids.is_empty() && pieces.is_empty() {
            return Ok(false);
        }
        let image_atom = self.ctx.intern("image");
        let registry = self.ctx.registry();
        let (span, image, boxed) = (registry.find(atoms::SPAN), registry.find(image_atom), registry.find(atoms::BOX));
        let string = |n: NodeId, p: Atom| self.ctx.get_set(n, p).and_then(Value::as_str).unwrap_or("").to_string();
        let same = kids.len() == pieces.len()
            && kids.iter().zip(pieces).all(|(&c, p)| {
                let t = self.ctx.node(c).map(|n| n.ty);
                match p {
                    ContentItem::Text(s) => t == span && string(c, atoms::TEXT) == *s,
                    ContentItem::Url(u) => t == image && string(c, atoms::SRC) == *u,
                    ContentItem::Gradient(x) => t == boxed && string(c, atoms::BACKGROUND_IMAGE) == *x,
                }
            });
        if same {
            return Ok(false);
        }
        for c in kids {
            self.ctx.destroy(c)?;
        }
        for p in pieces {
            let c = match p {
                ContentItem::Text(s) => {
                    let c = self.ctx.create("span")?;
                    self.ctx.set(c, atoms::TEXT, s.as_str())?;
                    c
                }
                ContentItem::Url(u) => {
                    let c = self.ctx.create("image")?;
                    self.ctx.set(c, atoms::SRC, u.as_str())?;
                    c
                }
                ContentItem::Gradient(x) => {
                    let c = self.ctx.create("box")?;
                    self.ctx.set(c, atoms::BACKGROUND_IMAGE, x.as_str())?;
                    self.ctx.set(c, atoms::WIDTH, format!("{}px", DEFAULT_OBJECT.0))?;
                    self.ctx.set(c, atoms::HEIGHT, format!("{}px", DEFAULT_OBJECT.1))?;
                    c
                }
            };
            self.ctx.insert_child(g, usize::MAX, c)?;
        }
        Ok(true)
    }

    /// The alternative text of generated node `g`: its accessible name;
    /// empty: screen readers leave the node out. True when it changed.
    fn set_alt(&mut self, g: NodeId, alt: Option<String>) -> Result<bool, Error> {
        if self.generated.alt.get(&g) == alt.as_ref() {
            return Ok(false);
        }
        let (label, role) = match &alt {
            Some(a) if a.is_empty() => (Value::Null, Value::from("none")),
            Some(a) => (Value::from(a.as_str()), Value::Null),
            None => (Value::Null, Value::Null),
        };
        self.ctx.set(g, atoms::LABEL, label)?;
        self.ctx.set(g, atoms::ROLE, role)?;
        match alt {
            Some(a) => self.generated.alt.insert(g, a),
            None => self.generated.alt.remove(&g),
        };
        Ok(true)
    }

    /// The quotation marks at `node`: its `quotes` (inherited), with the
    /// marks of its language (`lang`) for `auto`.
    pub(crate) fn quote_pairs(&self, node: NodeId) -> Vec<(String, String)> {
        let value = self.inherited_value(node, atoms::QUOTES).and_then(|v| self.word(&v)).unwrap_or_default();
        let lang_atom = self.ctx.lookup_atom("lang");
        let lang = std::iter::successors(Some(node), |&n| self.ctx.node(n).and_then(|x| x.parent))
            .find_map(|n| lang_atom.and_then(|a| self.ctx.get_set(n, a)).and_then(Value::as_str).filter(|l| !l.is_empty()).map(str::to_string))
            .unwrap_or_default();
        rf_markup::parse_quotes(&value, &lang).unwrap_or_else(|| rf_markup::parse_quotes("auto", &lang).unwrap_or_default())
    }

    /// True for a node made by a `::before` or `::after` rule.
    pub fn is_generated(&self, node: NodeId) -> bool {
        let base = self.frame.generated;
        base != 0 && self.ctx.node(node).is_some_and(|n| n.ty.0.wrapping_sub(base) < 2)
    }

    /// The `::before` (`k` 0) or `::after` (1) node of `host`, where it
    /// stands ([`Ui::generated_place`]).
    #[cfg(test)]
    pub(crate) fn generated_child(&self, host: NodeId, k: usize) -> Option<NodeId> {
        self.generated.of.get(&host).and_then(|g| g[k]).filter(|&g| self.generated_host(g) == Some(host))
    }

    /// Is `node` of the type named `ty` or one made from it?
    fn is_named_type(&self, node: NodeId, ty: &str) -> bool {
        self.ctx.lookup_atom(ty).is_some_and(|a| self.is_type(node, a))
    }

    /// The node generated node `g` belongs to: its parent, or the parent
    /// of the anonymous text it stands in (see [`Ui::generated_place`]).
    pub(crate) fn generated_host(&self, g: NodeId) -> Option<NodeId> {
        let p = self.ctx.node(g)?.parent?;
        if self.is_named_type(p, crate::html::ANONYMOUS) { self.ctx.node(p)?.parent } else { Some(p) }
    }

    /// Where generated node `g`, number `k` (0 before, 1 after) of `host`,
    /// stands: its parent and its place (`usize::MAX`: the last).
    ///
    /// It is the first or the last child of `host`. On a page of the HTML
    /// preset an inline `::before` of a block whose content starts with
    /// loose text or inline elements is a piece of that line, as in CSS:
    /// `<div>` with `.item::before { content: "✓" }` shows `✓ One project`
    /// on one line. The words of a block are in an anonymous text there
    /// (html.rs), so the generated node goes into that text, at its start
    /// (after the marker of a list item). An `::after` goes to the end of
    /// the last such text. A `::before` with `display: block`, a positioned
    /// one, and one of a flex or grid box stay children of `host` (a box,
    /// an item). Before the first styles the rules tell whether the node is inline
    /// (`boxed`), and `host` is taken as a block; the look after the styles
    /// moves the node when not.
    /// `boxed`: what the rules say of a node that was not styled yet.
    fn generated_place(&self, host: NodeId, k: usize, g: NodeId, boxed: Option<bool>) -> (NodeId, usize) {
        let edge = if k == 0 { 0 } else { usize::MAX };
        let Some(line) = self.edge_line(host, k) else { return (host, edge) };
        let marker = |c: NodeId| self.is_named_type(c, crate::markers::MARKER);
        // (a block holds lines: not a flex or grid box, whose words are
        // items; before its styles `boxed` tells)
        let block = self.frame.computed_style(host).is_none_or(|s| s.layout.display == rf_layout::Display::Block && !s.items);
        // (an inline node is a piece of the line; a block or a positioned one is a box of the host)
        let inline = match self.frame.computed_style(g) {
            Some(s) => !s.block && !s.items && !s.layout.position.out_of_flow(),
            None => boxed.map_or(self.ctx.node(g).and_then(|n| n.parent) == Some(line), |b| !b),
        };
        if !block || !inline {
            return (host, edge);
        }
        let at = if k == 0 { self.ctx.node(line).map_or(0, |n| n.children.iter().take_while(|&&c| c != g && marker(c)).count()) } else { usize::MAX };
        (line, at)
    }

    /// The anonymous text (HTML preset) that the content of `host` starts
    /// (`k` 0) or ends (1) with, if it does: its first or last child other
    /// than a generated node and a list marker.
    fn edge_line(&self, host: NodeId, k: usize) -> Option<NodeId> {
        let marker = |c: NodeId| self.is_named_type(c, crate::markers::MARKER);
        let mut others = self.ctx.node(host)?.children.iter().copied().filter(|&c| !self.is_generated(c) && !marker(c));
        let line = if k == 0 { others.next() } else { others.next_back() };
        line.filter(|&c| self.is_named_type(c, crate::html::ANONYMOUS))
    }

    /// Put generated node `g` (number `k` of `host`) in its place
    /// ([`Ui::generated_place`]). True when it moved.
    fn place_generated_node(&mut self, host: NodeId, k: usize, g: NodeId, boxed: Option<bool>) -> Result<bool, Error> {
        let (parent, at) = self.generated_place(host, k, g, boxed);
        let kids = self.ctx.node(parent).map_or(&[][..], |n| &n.children);
        let in_place = self.ctx.node(g).and_then(|n| n.parent) == Some(parent) && if at == usize::MAX { kids.last() == Some(&g) } else { kids.get(at) == Some(&g) };
        if in_place {
            return Ok(false);
        }
        self.ctx.insert_child(parent, at, g)?;
        Ok(true)
    }
}

/// The `content` property of the nodes `::before`, `::after` and
/// `::marker` make.
pub(crate) fn content_prop() -> PropDesc {
    PropDesc::new("content", Kind::String, "").with_doc("What the generated node shows: strings, attr(name), counter(name), counters(name, sep), open-quote and close-quote, url() and gradients, then / and the alternative text; normal or none.")
}
