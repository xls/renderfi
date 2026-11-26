//! Reactive data bindings (fine grained).
//!
//! Markup can bind a property to a data path: `<text text={scene.selected}/>`.
//! `Ui::set_data("scene.selected", "Cube")` stores the value and sets exactly
//! the bound properties. Nothing is diffed or rebuilt: the tree is retained,
//! so a change goes straight to the properties that use it.
//!
//! Paths are dotted names (`a.b.c`). Lists bound to data (`each=`) come later.

use crate::{Error, NodeId, Ui, Value};
use rf_core::Atom;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct DataStore {
    values: HashMap<String, Value>,
    /// path -> properties that show it
    bindings: HashMap<String, Vec<(NodeId, Atom)>>,
}

/// A valid data path: dotted identifiers.
pub(crate) fn valid_path(p: &str) -> bool {
    !p.is_empty()
        && p.split('.').all(|part| {
            let mut cs = part.chars();
            cs.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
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

    /// Number of live bindings (for tests and the inspector).
    pub fn binding_count(&self) -> usize {
        self.data.bindings.values().map(|l| l.iter().filter(|(n, _)| self.ctx.node(*n).is_some()).count()).sum()
    }
}
