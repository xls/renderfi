//! Immediate-style building on the retained tree.
//!
//! ```no_run
//! # let mut ui = renderfi::Ui::new();
//! # let panel = ui.add(None, "box", "").unwrap();
//! # struct Obj { id: String, name: String }
//! # let objects: Vec<Obj> = vec![];
//! ui.build(panel, |b| {
//!     for obj in &objects {
//!         b.node("box").key(&obj.id).class("row").on_click("select").children(|b| {
//!             b.text(&obj.name);
//!         });
//!     }
//! });
//! ```
//!
//! Call `build` again whenever the data changes. The description is compared
//! with the existing children: a child with the same key (or, without a key,
//! the same position and type) is reused and only properties whose value
//! changed are set; new children are created and missing ones destroyed.
//! Unchanged parts cost no relayout. Everything goes through `Context::set`.

use crate::{NodeId, Ui, Value};
use rf_core::Atom;
use std::collections::HashMap;

struct Desc {
    ty: String,
    key: Option<String>,
    props: Vec<(String, Value)>,
    children: Vec<Desc>,
}

/// Collects the description of one level of children.
#[derive(Default)]
pub struct Builder {
    level: Vec<Desc>,
}

/// One node being described. Methods chain.
pub struct NodeRef<'a> {
    desc: &'a mut Desc,
}

impl Builder {
    /// Describe a child of type `ty` ("box", "text", or any registered type).
    pub fn node(&mut self, ty: &str) -> NodeRef<'_> {
        self.level.push(Desc { ty: ty.to_string(), key: None, props: Vec::new(), children: Vec::new() });
        NodeRef { desc: self.level.last_mut().unwrap() }
    }

    /// A text node.
    pub fn text(&mut self, text: &str) -> NodeRef<'_> {
        let n = self.node("text");
        n.desc.props.push(("text".into(), Value::from(text)));
        n
    }
}

impl NodeRef<'_> {
    /// Identity across builds (rows of a list). Without a key, the position
    /// and type identify the node.
    pub fn key(self, key: impl ToString) -> Self {
        self.desc.key = Some(key.to_string());
        self
    }
    pub fn set(self, prop: &str, value: impl Into<Value>) -> Self {
        self.desc.props.push((prop.to_string(), value.into()));
        self
    }
    /// CSS declarations: `"width: 20; color: red"`.
    pub fn style(self, decls: &str) -> Self {
        for d in decls.split(';') {
            if let Some((k, v)) = d.split_once(':') {
                self.desc.props.push((k.trim().to_string(), Value::from(v.trim())));
            }
        }
        self
    }
    pub fn class(self, class: &str) -> Self {
        self.set("class", class)
    }
    pub fn id(self, id: &str) -> Self {
        self.set("id", id)
    }
    pub fn on_click(self, action: &str) -> Self {
        self.set("on-click", action)
    }
    /// Describe this node's children.
    pub fn children(self, f: impl FnOnce(&mut Builder)) -> Self {
        let mut b = Builder::default();
        f(&mut b);
        self.desc.children = b.level;
        self
    }
}

/// What the builder knows about a node it created.
#[derive(Default)]
pub(crate) struct Built {
    /// node -> (key, properties the builder set last time)
    nodes: HashMap<NodeId, (Option<String>, Vec<Atom>)>,
}

impl Ui {
    /// Make `parent`'s children match the description `f` gives. See the module docs.
    /// Problems (unknown types or properties) become warnings (`take_warnings`).
    pub fn build(&mut self, parent: NodeId, f: impl FnOnce(&mut Builder)) {
        rf_trace::zone!("load.builder");
        let mut b = Builder::default();
        f(&mut b);
        self.reconcile(parent, b.level);
    }

    fn reconcile(&mut self, parent: NodeId, descs: Vec<Desc>) {
        let old: Vec<NodeId> = self.ctx.node(parent).map(|n| n.children.clone()).unwrap_or_default();
        // children the builder made before, by key or by (type, position among unkeyed)
        let mut keyed: HashMap<String, NodeId> = HashMap::new();
        let mut unkeyed: Vec<NodeId> = Vec::new();
        for &c in &old {
            match self.built.nodes.get(&c) {
                Some((Some(k), _)) => {
                    keyed.insert(k.clone(), c);
                }
                Some((None, _)) => unkeyed.push(c),
                None => {} // made by someone else: left alone
            }
        }
        let mut unkeyed = unkeyed.into_iter();
        let mut used = Vec::with_capacity(descs.len());
        for d in descs {
            let ty = self.ctx.intern(&d.ty);
            let reuse = match &d.key {
                Some(k) => keyed.remove(k),
                None => unkeyed.next(),
            }
            .filter(|&n| self.ctx.node(n).is_some_and(|x| self.ctx.registry().get(x.ty).map(|t| t.name) == Some(ty)));
            let node = match reuse {
                Some(n) => n,
                None => match self.ctx.create(ty) {
                    Ok(n) => n,
                    Err(e) => {
                        self.frame.warn(format!("build: <{}>: {e}", d.ty));
                        continue;
                    }
                },
            };
            // set what is described; reset what was set last time but not now
            let mut set_now = Vec::with_capacity(d.props.len());
            for (name, value) in d.props {
                let a = self.ctx.intern(&name);
                if let Err(e) = self.ctx.set(node, a, value) {
                    self.frame.warn(format!("build: <{}> {name}: {e}", d.ty));
                }
                set_now.push(a);
            }
            if let Some((_, before)) = self.built.nodes.get(&node) {
                for a in before.clone() {
                    if !set_now.contains(&a) {
                        let _ = self.ctx.set(node, a, Value::Null);
                    }
                }
            }
            self.built.nodes.insert(node, (d.key, set_now));
            self.reconcile(node, d.children);
            used.push(node);
        }
        // destroy builder-made children that were not described again
        for c in keyed.into_values().chain(unkeyed) {
            self.forget_built(c);
            let _ = self.ctx.destroy(c);
        }
        // order: append moves a node to the end, so only do it if needed
        let in_order: Vec<NodeId> = self.ctx.node(parent).map(|n| n.children.iter().copied().filter(|c| used.contains(c)).collect()).unwrap_or_default();
        if in_order != used {
            for &n in &used {
                let _ = self.ctx.append_child(parent, n);
            }
        }
    }

    fn forget_built(&mut self, node: NodeId) {
        self.built.nodes.remove(&node);
        if let Some(n) = self.ctx.node(node) {
            for c in n.children.clone() {
                self.forget_built(c);
            }
        }
    }
}
