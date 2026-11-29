//! Reused nodes for long views: the rows of a tree-view with a row
//! template, and the template cells of a data-grid.
//!
//! Only the rows in view, and a few more, have nodes. They form a pool:
//! row `i` lives in slot `i % slots`, so a scroll by one row gives one
//! slot a new row and leaves the others alone. A slot that shows another
//! row only gets the values that differ ([`Bound`]): the engine then
//! styles and lays out only the nodes that show them.

use renderfi::{Atom, NodeId, Ui, Value};

/// Rows built above and below the view, so small scrolls need no work.
pub(crate) const OVERSCAN: usize = 4;

/// The rows a pool shows at one scroll position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Window {
    /// Rows `[first, last)` have a slot.
    pub first: usize,
    pub last: usize,
    /// How many slots the pool needs for any scroll position at this view
    /// size (never more than there are rows).
    pub slots: usize,
}

impl Window {
    /// `[first, last)`: the rows in view; `fit`: the most rows the view can
    /// show at once; `count`: all rows.
    pub(crate) fn new(first: usize, last: usize, fit: usize, count: usize) -> Window {
        let first = first.saturating_sub(OVERSCAN).min(count);
        let last = (last + OVERSCAN).min(count).max(first);
        // an even number: a slot then shows only odd or only even rows, so
        // its `odd` class (and the styles of all its parts) stays
        let slots = ((fit + 2 + 2 * OVERSCAN) & !1).min(count).max(last - first);
        Window { first, last, slots }
    }

    /// The rows in view for a scroll offset `top` and a `view` height, all
    /// rows `row_h` high.
    pub(crate) fn even(top: f64, view: f64, row_h: f64, count: usize) -> Window {
        let first = (top / row_h).max(0.0) as usize;
        let last = ((top + view) / row_h).ceil().max(0.0) as usize;
        Window::new(first.min(count), last.min(count), (view / row_h).ceil().max(0.0) as usize, count)
    }
}

/// Where a field shows its value.
pub(crate) enum Target {
    /// A data path: the `{item.x}` bindings of a template built with
    /// `Ui::instantiate_template` read it.
    Data(String),
    /// A property of a node (a prop of a component instance).
    Prop(NodeId, Atom),
}

/// A value that a pooled row shows.
pub(crate) struct Field {
    pub target: Target,
    /// What it shows now.
    pub value: Value,
}

/// A property that shows a field.
struct Bind {
    field: usize,
    node: NodeId,
    prop: Atom,
    /// The property's value when it was last set. Another value means
    /// the user changed the widget.
    seen: Value,
}

/// The values a pooled row shows, and the properties that show them.
#[derive(Default)]
pub(crate) struct Bound {
    pub fields: Vec<Field>,
    binds: Vec<Bind>,
}

impl Bound {
    /// The bindings below the data path `scope` of a template made with
    /// `Ui::instantiate_template`: one field per name after the scope.
    /// Returns the names, one per field.
    pub(crate) fn of_scope(ui: &Ui, scope: &str) -> (Bound, Vec<String>) {
        let mut b = Bound::default();
        let mut names: Vec<String> = Vec::new();
        for (name, node, prop) in ui.bindings_under(scope) {
            let field = match names.iter().position(|n| *n == name) {
                Some(i) => i,
                None => {
                    b.fields.push(Field { target: Target::Data(format!("{scope}.{name}")), value: Value::Null });
                    names.push(name);
                    b.fields.len() - 1
                }
            };
            let seen = ui.get(node, prop).unwrap_or(Value::Null);
            b.binds.push(Bind { field, node, prop, seen });
        }
        (b, names)
    }

    /// A property of a node as a field of its own. Returns its index.
    pub(crate) fn add_prop(&mut self, ui: &Ui, node: NodeId, prop: Atom) -> usize {
        let seen = ui.get(node, prop).unwrap_or(Value::Null);
        self.fields.push(Field { target: Target::Prop(node, prop), value: Value::Null });
        self.binds.push(Bind { field: self.fields.len() - 1, node, prop, seen });
        self.fields.len() - 1
    }

    /// A data path as a field of its own (no property reads it yet).
    /// Returns its index.
    pub(crate) fn add_data(&mut self, path: String) -> usize {
        self.fields.push(Field { target: Target::Data(path), value: Value::Null });
        self.fields.len() - 1
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Show `value` in field `i`. Returns true if it was another value.
    pub(crate) fn set(&mut self, ui: &mut Ui, i: usize, value: Value) -> bool {
        let f = &mut self.fields[i];
        if f.value == value {
            return false;
        }
        f.value = value;
        // a property that cannot take the value goes back to its default:
        // else a pooled row would still show the row it showed before
        let failed: Vec<(NodeId, Atom)> = match &f.target {
            Target::Data(path) => {
                let errors = ui.set_data_now(path, f.value.clone());
                errors.into_iter().filter_map(|(node, _)| self.binds.iter().find(|b| b.field == i && b.node == node).map(|b| (node, b.prop))).collect()
            }
            Target::Prop(node, prop) => ui.set(*node, *prop, f.value.clone()).err().map(|_| (*node, *prop)).into_iter().collect(),
        };
        for (node, prop) in failed {
            let _ = ui.set(node, prop, Value::Null);
        }
        self.see(ui, i);
        true
    }

    /// What the properties of field `i` show now: the values as the
    /// engine took them (a number may have become a length).
    fn see(&mut self, ui: &Ui, i: usize) {
        for b in self.binds.iter_mut().filter(|b| b.field == i) {
            b.seen = ui.get(b.node, b.prop).unwrap_or(Value::Null);
        }
    }

    /// The fields whose properties the user changed since the last look (a
    /// checkbox, a slider, a typed number), with the new values. The field
    /// takes the new value, and so do its other properties.
    pub(crate) fn take_edits(&mut self, ui: &mut Ui) -> Vec<(usize, Value)> {
        let mut edits = Vec::new();
        for b in 0..self.binds.len() {
            let Bind { field, node, prop, .. } = self.binds[b];
            let Ok(now) = ui.get(node, prop) else { continue };
            if now == self.binds[b].seen {
                continue;
            }
            let f = &mut self.fields[field];
            f.value = now.clone();
            if let Target::Data(path) = &f.target {
                let _ = ui.set_data_now(path, now.clone());
            }
            self.see(ui, field);
            edits.push((field, now));
        }
        edits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows() {
        // 10 rows of 20 in a view of 100, scrolled to row 50
        let w = Window::even(1000.0, 100.0, 20.0, 1000);
        assert_eq!((w.first, w.last, w.slots), (46, 59, 14));
        // a short list: no more slots than rows
        let w = Window::even(0.0, 100.0, 20.0, 3);
        assert_eq!((w.first, w.last, w.slots), (0, 3, 3));
        assert_eq!(Window::even(0.0, 0.0, 20.0, 0), Window::default());
    }
}
