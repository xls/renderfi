//! Questions about the tree that tests, tools and AI agents ask: which
//! nodes a CSS selector matches, and what value a property has after the
//! stylesheets. The frame's own matching and cascade code answers them, so
//! the answers are what the styling saw.

use crate::frame::{El, ElEnv};
use crate::{Diagnostic, NodeId, PaintState, Ui, Value, flags};
use rf_markup::Selector;

impl Ui {
    /// All nodes in the tree that match a CSS selector list (`".row > text,
    /// #save"`), in tree order. State pseudo-classes (`:hover`, `:focus`,
    /// `:checked`) see the current input state.
    pub fn select(&self, selectors: &str) -> Result<Vec<NodeId>, Diagnostic> {
        self.select_in(None, selectors, usize::MAX)
    }

    /// Like `select`, but with a `scope` only its descendants are searched
    /// (`None`: the whole tree, the root included), and at most `limit`
    /// nodes are returned (the walk stops there: `limit` 1 finds the first).
    ///
    /// The nodes of a sandboxed document (`load_document`) are found only
    /// when `scope` is its container or a node inside it: a search of the
    /// app's tree never returns a node that a document named like one of
    /// the app's.
    pub fn select_in(&self, scope: Option<NodeId>, selectors: &str, limit: usize) -> Result<Vec<NodeId>, Diagnostic> {
        let list = rf_markup::parse_selectors(selectors)?;
        let start: Vec<NodeId> = match scope {
            Some(s) => self.ctx.node(s).map(|n| n.children.iter().rev().copied().collect()).unwrap_or_default(),
            None => self.ctx.root().into_iter().collect(),
        };
        Ok(self.select_parsed(&list, start, limit))
    }

    /// True if `node` matches the CSS selector list.
    pub fn matches(&self, node: NodeId, selectors: &str) -> Result<bool, Diagnostic> {
        let list = rf_markup::parse_selectors(selectors)?;
        let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
        Ok(self.ctx.node(node).is_some() && self.match_any(&list, node, types, names))
    }

    /// Walk from `stack` (popped from the end) in tree order.
    fn select_parsed(&self, list: &[Selector], mut stack: Vec<NodeId>, limit: usize) -> Vec<NodeId> {
        let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
        let mut out = Vec::new();
        while let Some(n) = stack.pop() {
            let Some(node) = self.ctx.node(n) else { continue };
            if self.match_any(list, n, types, names) {
                out.push(n);
                if out.len() >= limit {
                    break;
                }
            }
            if self.sandbox.active() && self.sandbox.doc(n).is_some() {
                continue; // the inside of a sandboxed document
            }
            stack.extend(node.children.iter().rev());
        }
        out
    }

    fn match_any(&self, list: &[Selector], id: NodeId, types: &[std::sync::Arc<str>], names: &[std::sync::Arc<str>]) -> bool {
        let el = El { ctx: &self.ctx, id, env: &ElEnv { type_names: types, atom_names: names, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: self.frame.generated, starting: rf_core::NodeId::NULL, names: None } };
        list.iter().any(|s| rf_markup::matches(s, el))
    }

    /// The value of the property `prop` (a CSS name like
    /// `"background-color"`) at `node` after the last update: set on the
    /// node, else from the stylesheets, else inherited, else the type's
    /// default. Colors, the text color and opacity are the values painted in
    /// the last frame, so a running transition shows its current step.
    /// `None` if the node is not laid out or has no such property.
    pub fn computed(&self, node: NodeId, prop: &str) -> Option<Value> {
        let l = self.layout(node)?;
        let paint = &l.style.paint;
        match prop {
            "background-color" => return Some(Value::Color(paint.background)),
            "border-color" => return Some(Value::Color(paint.border_color)),
            "color" => return Some(Value::Color(l.style.text.color)),
            "opacity" => return Some(Value::Float(paint.opacity as f64)),
            _ => {}
        }
        let a = self.ctx.lookup_atom(prop)?;
        let info = self.ctx.type_info(node)?.property(a)?;
        if let Some(v) = self.ctx.get_set(node, a) {
            return Some(v.clone());
        }
        if let Some(v) = self.sheet_value(node, prop) {
            return Some(v);
        }
        let parent = self.ctx.node(node)?.parent;
        if info.flags & flags::INHERITED != 0
            && let Some(p) = parent
        {
            return self.computed(p, prop);
        }
        self.ctx.get(node, a).ok()
    }

    /// The value the stylesheets give `prop` at `node`, converted to the
    /// property's kind.
    fn sheet_value(&self, node: NodeId, prop: &str) -> Option<Value> {
        let index = self.style_index.as_ref()?;
        let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
        let el = El { ctx: &self.ctx, id: node, env: &ElEnv { type_names: types, atom_names: names, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: self.frame.generated, starting: rf_core::NodeId::NULL, names: None } };
        let parent = self.ctx.node(node)?.parent;
        // (the node's own variables count too: one set in its `style` is not
        // in the sheets, and a value of the sheets may read it)
        let parent_vars = self.frame.vars_of(node).or_else(|| parent.and_then(|p| self.frame.vars_of(p))).map(|v| (**v).clone()).unwrap_or_default();
        let mut decls = Vec::new();
        index.cascade_into(el, self.viewport, &[], &parent_vars, &mut decls);
        let (_, v, _) = decls.into_iter().rev().find(|(n, _, _)| *n == prop)?;
        let a = self.ctx.lookup_atom(prop)?;
        self.ctx.convert(node, a, &Value::from(v.as_ref())).ok()
    }

    /// The window size of the last update (logical pixels).
    pub fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    /// A value as `dump_tree` writes it: colors as `#rrggbbaa`, keywords
    /// by name, strings quoted.
    pub fn format_value(&self, value: &Value) -> String {
        crate::frame::fmt_value(&self.ctx, value)
    }

    /// A value that changes whenever the picture would: tree and property
    /// changes, layout, scrolling, hover and focus styles. Tests compare it
    /// before and after a frame to tell whether anything changed.
    pub fn paint_state(&self) -> PaintState {
        self.frame.paint_state(&self.ctx)
    }
}
