//! `::before` and `::after`: generated nodes.
//!
//! A node that fits a `::before` (or `::after`) rule whose `content` is
//! text gets a real child node of the type `pseudo-before` (or
//! `pseudo-after`), a text node, as its first (or last) child. The rule
//! styles that child through the normal cascade (`rf_markup` matches a
//! `x::before` selector against a `pseudo-before` node whose parent fits
//! `x`). Selectors do not count generated nodes as children (`:empty`,
//! `:first-child`, `:nth-child()`, `+`, `~`).
//!
//! The children are kept right after each update, for the nodes that were
//! styled in it: only a styled node can fit other rules than before. When
//! one was made, changed or removed, the update runs again. Without a
//! `::before` or `::after` rule in the sheets none of this runs.
//!
//! Generated nodes belong to the engine: the app should not move, change
//! or destroy them.

use crate::frame::{El, ElEnv};
use crate::*;
use rf_markup::Generated;

/// The generated nodes of one `Ui`.
#[derive(Default)]
pub(crate) struct GeneratedNodes {
    /// Per node with a generated child: its `::before` and `::after` node.
    of: rf_util::FastMap<NodeId, [Option<NodeId>; 2]>,
    /// `Context::structure_version` when dead nodes were last dropped from `of`.
    structure: u64,
    /// How many updates in a row ran again for generated nodes.
    pub depth: u8,
}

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
            let content = || vec![PropDesc::new("content", Kind::String, "").with_doc("What the generated node shows: strings, attr(name), counter(name) and counters(name, sep), or none.")];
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
                let Some(g) = g.filter(|&g| self.ctx.node(g).is_some_and(|n| n.parent == Some(host))) else { continue };
                let children = self.ctx.node(host).map_or(&[][..], |n| &n.children);
                let in_place = if k == 0 { children.first() == Some(&g) } else { children.last() == Some(&g) };
                if !in_place {
                    let _ = self.ctx.insert_child(host, if k == 0 { 0 } else { usize::MAX }, g);
                }
            }
        }
    }

    /// Give the nodes styled in the last update the generated children
    /// their rules ask for. True when one was made, changed or removed.
    pub(crate) fn sync_generated(&mut self) -> bool {
        let mut styled = std::mem::take(&mut self.frame.styled_nodes);
        let base = self.frame.generated;
        if (styled.is_empty() && self.counters.changed.is_empty()) || base == 0 {
            return false;
        }
        // the nodes whose counters changed show them again (counters.rs)
        for &n in &self.counters.changed {
            match self.ctx.node(n) {
                Some(node) if node.ty.0.wrapping_sub(base) < 2 => styled.extend(node.parent),
                Some(_) => styled.push(n),
                None => {}
            }
        }
        // the same order whatever was styled first: node ids then come out
        // the same in every UI that shows the same tree
        styled.sort_unstable();
        styled.dedup();
        let version = self.ctx.structure_version();
        if version != self.generated.structure {
            self.generated.structure = version;
            let ctx = &self.ctx;
            self.generated.of.retain(|host, _| ctx.node(*host).is_some());
        }
        // 1. what each styled node should have
        let mut wanted: Vec<(NodeId, usize, Option<String>, bool)> = Vec::new();
        // (the nodes that show counters, and the ones that stopped)
        let mut users: Vec<(NodeId, bool)> = Vec::new();
        {
            let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
            let env = ElEnv { type_names: types, atom_names: names, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: base, starting: rf_core::NodeId::NULL };
            let registry = self.ctx.registry();
            let is = |ty: TypeId, base: Atom| registry.find(base).is_some_and(|b| registry.is_a(ty, b));
            let no_vars = rf_markup::Vars::new();
            for &host in &styled {
                let Some(node) = self.ctx.node(host) else { continue };
                // a generated node has none itself; a span and a text field cannot hold one
                if node.ty.0.wrapping_sub(base) < 2 {
                    continue;
                }
                let index = self.style_index.as_ref().filter(|_| !is(node.ty, atoms::SPAN) && !is(node.ty, atoms::INPUT));
                let el = El { ctx: &self.ctx, id: host, env: &env };
                let vars = self.frame.vars_of(host).map_or(&no_vars, |v| &**v);
                let have = self.generated.of.get(&host).copied().unwrap_or_default();
                for (k, which) in [Generated::Before, Generated::After].into_iter().enumerate() {
                    let value = index.and_then(|i| i.generated_content(el, which, self.viewport, vars));
                    let counting = value.as_deref().is_some_and(rf_markup::content_uses_counters);
                    let g = have[k].filter(|&g| self.ctx.node(g).is_some_and(|n| n.parent == Some(host)));
                    // (the counters at the generated node; before it is made, at the host)
                    let at = g.and_then(|g| self.counters.at(g)).or_else(|| self.counters.at(host));
                    let values = |name: &str| at.and_then(|s| s.iter().find(|(n, _)| &**n == name)).map(|(_, v)| v.clone()).unwrap_or_default();
                    let text = value.and_then(|value| rf_markup::content_text_with(&value, &|name| rf_markup::Element::attr(&el, name).map(str::to_string), Some(&values)));
                    let content = crate::counters::user::CONTENT;
                    if counting || self.counters.is_user(host, content) || g.is_some_and(|g| self.counters.is_user(g, content)) {
                        users.push((host, counting));
                        users.extend(g.map(|g| (g, counting)));
                    }
                    wanted.push((host, k, text, counting));
                }
            }
        }
        // 2. make it so
        let mut changed = false;
        for (host, k, text, counting) in wanted {
            let have = self.generated.of.get(&host).and_then(|g| g[k]).filter(|&g| self.ctx.node(g).is_some_and(|n| n.parent == Some(host)));
            changed |= matches!(self.set_generated(host, k, have, text), Ok(true));
            // (a generated node made just now)
            if counting && let Some(g) = self.generated.of.get(&host).and_then(|g| g[k]) {
                users.push((g, true));
            }
        }
        // a node that shows counters: it and its generated nodes take part
        // in the next walk; one without values yet asks for one more pass
        users.sort_by_key(|u| u.1); // (true wins: it comes last)
        for (n, user) in users {
            self.counters.set_user(n, crate::counters::user::CONTENT, user);
        }
        changed |= self.counters.on && (styled.iter().any(|&h| self.counters.wants(h)) || self.generated.of.values().flatten().flatten().any(|&g| self.counters.wants(g)));
        if !self.style_index.as_ref().is_some_and(|i| i.has_generated()) {
            self.frame.keep_styled = !self.generated.of.is_empty() || self.counters.on;
        }
        changed
    }

    /// Make, change, move or remove generated node number `k` (0 before,
    /// 1 after) of `host`. True when something changed.
    fn set_generated(&mut self, host: NodeId, k: usize, have: Option<NodeId>, text: Option<String>) -> Result<bool, Error> {
        let slot = |ui: &mut Ui, value: Option<NodeId>| {
            let entry = ui.generated.of.entry(host).or_default();
            entry[k] = value;
            if *entry == [None, None] {
                ui.generated.of.remove(&host);
            }
        };
        match (have, text) {
            (None, None) => Ok(false),
            (Some(g), None) => {
                slot(self, None);
                self.ctx.destroy(g).map(|_| true)
            }
            (have, Some(text)) => {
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
                if self.ctx.get_set(g, atoms::TEXT).and_then(Value::as_str).unwrap_or("") != text {
                    self.ctx.set(g, atoms::TEXT, text)?;
                    changed = true;
                }
                // first or last, also after the app put children around it
                let children = self.ctx.node(host).map_or(&[][..], |n| &n.children);
                let in_place = if k == 0 { children.first() == Some(&g) } else { children.last() == Some(&g) };
                if !in_place {
                    self.ctx.insert_child(host, if k == 0 { 0 } else { usize::MAX }, g)?;
                    changed = true;
                }
                Ok(changed)
            }
        }
    }

    /// True for a node made by a `::before` or `::after` rule.
    pub fn is_generated(&self, node: NodeId) -> bool {
        let base = self.frame.generated;
        base != 0 && self.ctx.node(node).is_some_and(|n| n.ty.0.wrapping_sub(base) < 2)
    }
}
