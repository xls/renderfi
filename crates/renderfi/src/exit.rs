//! Exit motion of removed nodes: [`Ui::remove`] and `:exiting`.
//!
//! The web has no way to keep a removed element on screen. React apps use
//! Framer Motion's `AnimatePresence` (an `exit` prop) or React Transition
//! Group for it. Here a node that is removed with `Ui::remove` gets the
//! state `:exiting` when a rule of the sheets matches it with that state.
//! It stays in the tree, shown and inert, while the transitions and
//! animations that `:exiting` starts on it and in its subtree run. When
//! they are over, it is destroyed. With no such rule the node is
//! destroyed at once, as with `Ui::destroy`.
//!
//! Nothing is done for nodes without `:exiting` rules: the check is one
//! bit of the style index.

use crate::{Error, NodeId, Ui};
use rf_markup::state::EXITING;

/// The nodes that leave (see the module doc).
#[derive(Default)]
pub(crate) struct Exits {
    nodes: Vec<Exit>,
}

struct Exit {
    node: NodeId,
    /// An update styled it with `:exiting`: its exit motion has started.
    styled: bool,
}

impl Exits {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn contains(&self, node: NodeId) -> bool {
        self.nodes.iter().any(|e| e.node == node)
    }
}

impl Ui {
    /// Remove `node` with its subtree, after its exit motion.
    ///
    /// When a stylesheet has a rule with `:exiting` that matches the node
    /// (for example `.item:exiting { opacity: 0 }` with a `transition`,
    /// or an `animation`), the node gets that state and stays in place
    /// until the transitions and animations it starts, on the node and
    /// inside it, have ended. Meanwhile it takes no input and cannot have
    /// the focus. Then it is destroyed. Without such a rule, or with
    /// nothing that moves, it is destroyed as by [`Ui::destroy`] (at
    /// once, or in the next update). A node that leaves the flow in its
    /// `:exiting` style (`position: absolute`) gives its place to the
    /// others at once.
    ///
    /// `<show when>` and `<repeat>` remove their nodes this way. From C:
    /// `rfRemoveNode`.
    pub fn remove(&mut self, node: NodeId) -> Result<(), Error> {
        if self.ctx.node(node).is_none() {
            return Err(Error::InvalidHandle { node });
        }
        self.sync_styles();
        let rules = self.style_index.as_ref().is_some_and(|i| i.state_bits() & EXITING != 0);
        if !rules || self.ctx.node(node).and_then(|n| n.parent).is_none() {
            return self.destroy(node);
        }
        if self.exits.contains(node) || self.leaving(node) {
            return Ok(());
        }
        let el_matches = {
            let names = self.frame.names(&self.ctx);
            let env = crate::frame::ElEnv { type_names: &names.types, atom_names: &names.atoms, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: self.frame.generated, starting: NodeId::NULL, names: None };
            let el = crate::frame::El { ctx: &self.ctx, id: node, env: &env };
            self.style_index.as_ref().is_some_and(|i| i.reacts_to_state(el, EXITING))
        };
        if !el_matches {
            return self.destroy(node);
        }
        // the focus leaves it
        if self.input.focused.is_some_and(|f| self.ctx.tree().is_ancestor(node, f)) {
            self.focus(None);
        }
        let changed = self.update_bits(Vec::new(), vec![node], EXITING);
        self.restyle(&changed, EXITING);
        self.exits.nodes.push(Exit { node, styled: false });
        Ok(())
    }

    /// `node` or a node above it is leaving (`:exiting`).
    pub fn leaving(&self, node: NodeId) -> bool {
        !self.exits.is_empty() && self.exits.nodes.iter().any(|e| self.ctx.tree().is_ancestor(e.node, node))
    }

    /// At the start of an update: destroy the nodes whose exit motion is
    /// over. Nothing to do while no node leaves.
    pub(crate) fn exits_before_update(&mut self) {
        if self.exits.is_empty() {
            return;
        }
        let mut done = Vec::new();
        let now = self.animation_time();
        let mut nodes = std::mem::take(&mut self.exits.nodes);
        nodes.retain(|e| {
            if self.ctx.node(e.node).is_none() {
                return false;
            }
            // (a node that cannot be seen goes at once: nobody sees its motion)
            if e.styled && (self.frame.unseen(&self.ctx, &self.input.scroll, e.node) || !self.frame.moves_under(&self.ctx, e.node, now)) {
                done.push(e.node);
                return false;
            }
            true
        });
        self.exits.nodes = nodes;
        for n in done {
            self.update_bits(vec![n], Vec::new(), EXITING);
            let _ = self.destroy(n);
        }
    }

    /// After the style pass: the leaving nodes are styled with
    /// `:exiting`, so their motion has started.
    pub(crate) fn exits_after_update(&mut self) {
        for e in &mut self.exits.nodes {
            e.styled = true;
        }
    }

    /// Nodes are leaving: the app should draw again (they go when their
    /// motion ends).
    pub(crate) fn exits_pending(&self) -> bool {
        !self.exits.is_empty()
    }

    /// The new order of the children of a list (`want`, the rows in their
    /// order) when some of the children now (`have`) are leaving: a
    /// leaving node stays before the node that came after it.
    pub(crate) fn order_with_leaving(&self, have: &[NodeId], want: Vec<NodeId>) -> Vec<NodeId> {
        if self.exits.is_empty() || !have.iter().any(|&c| self.exits.contains(c)) {
            return want;
        }
        let mut out = Vec::with_capacity(have.len().max(want.len()));
        // (each leaving node with the node after it that stays: its anchor)
        let mut waiting: Vec<NodeId> = Vec::new();
        let mut anchored: Vec<(NodeId, Vec<NodeId>)> = Vec::new();
        for &c in have {
            if self.exits.contains(c) {
                waiting.push(c);
            } else if !waiting.is_empty() {
                anchored.push((c, std::mem::take(&mut waiting)));
            }
        }
        for n in want {
            if let Some(i) = anchored.iter().position(|(a, _)| *a == n) {
                out.extend(anchored.swap_remove(i).1);
            }
            out.push(n);
        }
        // (the anchors that are gone, then the ones at the end)
        out.extend(anchored.into_iter().flat_map(|(_, l)| l));
        out.extend(waiting);
        out
    }
}
