//! Reactive data bindings (fine grained).
//!
//! Markup can bind a property to a data path: `<text text={scene.selected}/>`.
//! `Ui::set_data("scene.selected", "Cube")` stores the value and sets exactly
//! the bound properties. Nothing is diffed or rebuilt: the tree is retained,
//! so a change goes straight to the properties that use it.
//!
//! Paths are dotted names (`a.b.c`).
//!
//! Lists: `<repeat each={scene.objects}>` builds its children once per row.
//! Inside, `{item.name}` means `scene.objects.<row key>.name`, an ordinary
//! data path. `Ui::set_list` stores the rows' fields as data and then syncs
//! every repeat by key: new rows are built, removed rows destroyed, moved
//! rows moved. Nodes of kept rows are never rebuilt.

use crate::{Diagnostic, Error, NodeId, Ui, Value};
use rf_core::Atom;
use rf_markup::Document;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The children of a `<repeat>`, kept as parsed markup.
pub(crate) struct Template {
    pub doc: Arc<Document>,
    pub children: Vec<usize>,
}

struct Repeat {
    node: NodeId,
    template: Arc<Template>,
    /// row key -> the nodes built for that row
    rows: HashMap<String, Vec<NodeId>>,
}

/// One row of a data list: a key (unique in the list) and its fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub fields: Vec<(String, Value)>,
}

impl Row {
    pub fn new(key: impl Into<String>) -> Row {
        Row { key: key.into(), fields: Vec::new() }
    }
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Value>) -> Row {
        self.fields.push((name.into(), value.into()));
        self
    }
}

#[derive(Default)]
pub(crate) struct DataStore {
    values: HashMap<String, Value>,
    /// path -> properties that show it
    bindings: HashMap<String, Vec<(NodeId, Atom)>>,
    /// list path -> row keys in order
    lists: HashMap<String, Vec<String>>,
    /// list path -> repeats showing it
    repeats: HashMap<String, Vec<Repeat>>,
    /// While building a row: what `item` stands for.
    scope: Option<String>,
}

impl DataStore {
    /// Resolve `item.x` against the row being built. None: `item` used outside a repeat.
    pub fn scoped(&self, path: &str) -> Option<String> {
        let rest = match path.strip_prefix("item") {
            Some("") => "",
            Some(r) if r.starts_with('.') => r,
            _ => return Some(path.to_string()),
        };
        self.scope.as_ref().map(|s| format!("{s}{rest}"))
    }
}

/// A valid data path: dotted names (row keys may start with a digit).
pub(crate) fn valid_path(p: &str) -> bool {
    !p.is_empty()
        && p.split('.').all(|part| {
            let mut cs = part.chars();
            cs.next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                && cs.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

impl Ui {
    /// Set a data value and update every property bound to `path`.
    /// Returns the errors of bound properties that could not take the value.
    pub fn set_data(&mut self, path: &str, value: impl Into<Value>) -> Vec<(NodeId, Error)> {
        let value = value.into();
        self.data.values.insert(path.to_string(), value.clone());
        let mut errors = Vec::new();
        if let Some(list) = self.data.bindings.get_mut(path) {
            // forget bindings of destroyed nodes
            list.retain(|(n, _)| self.ctx.node(*n).is_some());
            for &(node, prop) in list.iter() {
                if let Err(e) = self.ctx.set(node, prop, value.clone()) {
                    errors.push((node, e));
                }
            }
        }
        errors
    }

    pub fn data(&self, path: &str) -> Option<&Value> {
        self.data.values.get(path)
    }

    /// Bind `prop` of `node` to `path`. Applies the current value now, if any.
    pub fn bind(&mut self, node: NodeId, prop: &str, path: &str) -> Result<(), Error> {
        if !valid_path(path) {
            return Err(Error::InvalidArgument("data path must be dotted names, like scene.selected"));
        }
        let atom = self.ctx.intern(prop);
        // check the property exists on this node
        if self.ctx.type_info(node).and_then(|t| t.property(atom)).is_none() {
            return Err(if self.ctx.node(node).is_none() { Error::InvalidHandle } else { Error::UnknownProperty });
        }
        let list = self.data.bindings.entry(path.to_string()).or_default();
        if !list.contains(&(node, atom)) {
            list.push((node, atom));
        }
        if let Some(v) = self.data.values.get(path).cloned() {
            self.ctx.set(node, atom, v)?;
        }
        Ok(())
    }

    /// Replace a list. Every `<repeat each={path}>` updates: rows are matched
    /// by key, so kept rows keep their nodes (and their state).
    pub fn set_list(&mut self, path: &str, rows: Vec<Row>) -> Vec<(NodeId, Error)> {
        let mut errors = Vec::new();
        // fields become ordinary data values: bound properties update now
        for row in &rows {
            for (name, value) in &row.fields {
                errors.extend(self.set_data(&format!("{path}.{}.{name}", row.key), value.clone()));
            }
        }
        let keys: Vec<String> = rows.into_iter().map(|r| r.key).collect();
        // forget data of removed rows
        if let Some(old) = self.data.lists.get(path) {
            let gone: HashSet<&String> = old.iter().filter(|k| !keys.contains(k)).collect();
            if !gone.is_empty() {
                let prefixes: Vec<String> = gone.iter().map(|k| format!("{path}.{k}.")).collect();
                self.data.values.retain(|p, _| !prefixes.iter().any(|x| p.starts_with(x)));
            }
        }
        self.data.lists.insert(path.to_string(), keys);
        self.sync_repeats(path);
        errors
    }

    /// Row keys of a list, in order.
    pub fn list_keys(&self, path: &str) -> &[String] {
        self.data.lists.get(path).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub(crate) fn add_repeat(&mut self, node: NodeId, path: &str, template: Arc<Template>) {
        self.data.repeats.entry(path.to_string()).or_default().push(Repeat { node, template, rows: HashMap::new() });
        self.sync_repeats(path);
    }

    /// Build the template once for the row whose data lives under `scope`.
    pub(crate) fn instantiate(&mut self, template: &Template, scope: &str, errors: &mut Vec<Diagnostic>) -> Vec<NodeId> {
        let doc = template.doc.clone();
        let previous = self.data.scope.replace(scope.to_string());
        let mut created = Vec::new();
        let roots: Vec<NodeId> = template.children.iter().filter_map(|&c| self.build_element(&doc, c, errors, &mut created)).collect();
        self.data.scope = previous;
        roots
    }

    fn sync_repeats(&mut self, path: &str) {
        let Some(mut repeats) = self.data.repeats.remove(path) else { return };
        let keys = self.data.lists.get(path).cloned().unwrap_or_default();
        repeats.retain(|r| self.ctx.node(r.node).is_some());
        for r in &mut repeats {
            // remove rows that are gone
            let gone: Vec<String> = r.rows.keys().filter(|k| !keys.contains(k)).cloned().collect();
            for k in gone {
                for n in r.rows.remove(&k).unwrap_or_default() {
                    let _ = self.ctx.destroy(n);
                }
            }
            // build new rows
            for k in &keys {
                if !r.rows.contains_key(k) {
                    let mut errs = Vec::new();
                    let nodes = self.instantiate(&r.template, &format!("{path}.{k}"), &mut errs);
                    for e in errs {
                        self.frame.warn(format!("repeat {path}: {}:{}: {}", e.pos.line, e.pos.col, e.message));
                    }
                    r.rows.insert(k.clone(), nodes);
                }
            }
            // order children by key order (append moves a node to the end)
            let want: Vec<NodeId> = keys.iter().flat_map(|k| r.rows[k].iter().copied()).collect();
            let have = self.ctx.node(r.node).map(|n| n.children.clone()).unwrap_or_default();
            if have != want {
                for n in want {
                    let _ = self.ctx.append_child(r.node, n);
                }
            }
        }
        self.data.repeats.insert(path.to_string(), repeats);
    }

    /// Number of live bindings (for tests and the inspector).
    pub fn binding_count(&self) -> usize {
        self.data.bindings.values().map(|l| l.iter().filter(|(n, _)| self.ctx.node(*n).is_some()).count()).sum()
    }
}
