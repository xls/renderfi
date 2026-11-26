//! A flat copy of the accessibility tree that can move to the bridge
//! thread, and the differences between two copies.
//!
//! The UI thread only builds a [`Snapshot`] (one walk of the tree, no
//! copies of strings: they move out of the `AccessNode`s). The bridge
//! thread compares it with the one before ([`diff`]) and announces only
//! what changed. Every OS bridge uses the same snapshots and changes.

use renderfi::{AccessNode, NodeId, Rect, Ui, Value};
use rf_util::FastMap;

/// Names one accessible object: a node, or a part inside a native widget
/// (`part` is the id the widget gave it; 0 for the node itself).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccessId {
    pub node: NodeId,
    pub part: u64,
}

impl AccessId {
    /// The node itself.
    pub fn node(node: NodeId) -> AccessId {
        AccessId { node, part: 0 }
    }
}

/// One accessible node.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: AccessId,
    /// None for the root (its parent is the window).
    pub parent: Option<AccessId>,
    pub children: Vec<AccessId>,
    /// The renderfi role keyword ("button", "textbox", ...).
    pub role: String,
    pub name: String,
    /// Text fields: the text. Sliders and spin buttons: the value text.
    pub value: Option<String>,
    /// Sliders and spin buttons: the value as a number and its range.
    pub range: Option<Range>,
    /// Window coordinates (logical px).
    pub bounds: Rect,
    pub focused: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: bool,
    pub multiline: bool,
    /// Tree items and headings: the level (0 when not set).
    pub level: u32,
    /// The renderfi actions: "click", "drag", "dismiss", "edit"; a native
    /// widget's part has its own ("select", "increment"...).
    pub actions: Vec<&'static str>,
}

impl Item {
    pub fn is_text_field(&self) -> bool {
        matches!(self.role.as_str(), "textbox" | "searchbox")
    }

    /// The text a screen reader reads as the content: a field's text, else
    /// the name of text-like nodes.
    pub fn text(&self) -> Option<&str> {
        match self.role.as_str() {
            "textbox" | "searchbox" => Some(self.value.as_deref().unwrap_or("")),
            "text" | "heading" | "link" | "tooltip" | "cell" => Some(&self.name),
            _ => None,
        }
    }

    /// Can it take the keyboard focus? (The tree does not say; this
    /// follows the roles and actions that do in renderfi.)
    pub fn focusable(&self) -> bool {
        self.actions.iter().any(|a| matches!(*a, "click" | "edit"))
            || matches!(self.role.as_str(), "slider" | "spinbutton" | "textbox" | "searchbox" | "tree" | "treeitem" | "listbox" | "option" | "tab" | "checkbox" | "switch" | "radio" | "combobox" | "button" | "menuitem" | "link")
    }

    /// Roles whose children can be selected.
    pub fn selects_children(&self) -> bool {
        matches!(self.role.as_str(), "list" | "listbox" | "tree" | "tablist" | "menu" | "menubar" | "radiogroup")
    }
}

/// A number value with its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// 0 when not set.
    pub step: f64,
}

/// The caret and selection of the field being edited, in characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub node: AccessId,
    pub offset: usize,
    /// Start and end of the selection (equal when nothing is selected).
    pub selection: (usize, usize),
}

/// The whole tree at one frame, in tree order (the root first).
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub items: Vec<Item>,
    index: FastMap<AccessId, usize>,
    pub focus: Option<AccessId>,
    pub caret: Option<Caret>,
}

impl Snapshot {
    /// The tree of the last update of `ui` (None before the first one).
    pub fn capture(ui: &Ui) -> Option<Snapshot> {
        let tree = ui.accessibility_tree()?;
        let mut s = Snapshot::default();
        s.add(ui, tree, None);
        s.focus = s.items.iter().find(|i| i.focused).map(|i| i.id);
        s.caret = ui.selection().and_then(|(node, a, b)| {
            let node = AccessId::node(node);
            let text = s.get(node)?.value.as_deref()?;
            let chars = |byte: usize| text.get(..byte).map_or(0, |t| t.chars().count());
            let (a, b) = (chars(a), chars(b));
            Some(Caret { node, offset: b, selection: (a, b) })
        });
        Some(s)
    }

    /// Adds `n` and its subtree. A node id seen before is left out (with
    /// its subtree), so ids stay unique.
    fn add(&mut self, ui: &Ui, n: AccessNode, parent: Option<AccessId>) {
        let id = AccessId { node: n.node, part: n.virtual_id };
        if self.index.contains_key(&id) {
            return;
        }
        // the number of a native widget's part is only in its value text
        let range = matches!(n.role.as_str(), "slider" | "spinbutton").then(|| range_of(ui, id, n.value.as_deref())).flatten();
        let at = self.items.len();
        self.index.insert(id, at);
        self.items.push(Item {
            id,
            parent,
            children: Vec::with_capacity(n.children.len()),
            role: n.role,
            name: n.name,
            value: n.value,
            range,
            bounds: n.bounds,
            focused: n.focused,
            disabled: n.disabled,
            checked: n.checked,
            expanded: n.expanded,
            selected: n.selected,
            multiline: n.multiline,
            level: n.level,
            actions: n.actions,
        });
        for c in n.children {
            let child = AccessId { node: c.node, part: c.virtual_id };
            if !self.index.contains_key(&child) {
                self.items[at].children.push(child);
                self.add(ui, c, Some(id));
            }
        }
    }

    pub fn root(&self) -> Option<&Item> {
        self.items.first()
    }

    pub fn get(&self, id: AccessId) -> Option<&Item> {
        self.index.get(&id).map(|&i| &self.items[i])
    }

    /// The position of `id` among its parent's children.
    pub fn index_in_parent(&self, id: AccessId) -> Option<usize> {
        let parent = self.get(id)?.parent;
        match parent {
            Some(p) => self.get(p)?.children.iter().position(|&c| c == id),
            None => Some(0),
        }
    }

    /// The deepest node at (x, y) in window coordinates.
    pub fn at_point(&self, x: f32, y: f32) -> Option<&Item> {
        // tree order: a later node that contains the point is deeper or on top
        self.items.iter().rev().find(|i| contains(i.bounds, x, y))
    }

    /// The selected items under a container: its descendants with
    /// `selected`, not looking inside nested containers.
    pub fn selected_under(&self, id: AccessId) -> Vec<AccessId> {
        let mut out = Vec::new();
        let mut stack: Vec<AccessId> = self.get(id).map(|i| i.children.iter().rev().copied().collect()).unwrap_or_default();
        while let Some(c) = stack.pop() {
            let Some(item) = self.get(c) else { continue };
            if item.selected {
                out.push(c);
            }
            if !item.selects_children() {
                stack.extend(item.children.iter().rev());
            }
        }
        out
    }
}

fn contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height
}

/// The number of a slider or spin button: its `value`, `min`, `max` and
/// `step` properties when set (rf-widgets sets them), else the number at
/// the start of the value text ("0.35", "1.00 m").
fn range_of(ui: &Ui, id: AccessId, text: Option<&str>) -> Option<Range> {
    let num = |p: &str| match ui.get(id.node, p) {
        Ok(Value::Float(f)) if id.part == 0 => Some(f),
        Ok(Value::Int(i)) if id.part == 0 => Some(i as f64),
        _ => None,
    };
    let from_text = || {
        let t = text?.trim_start();
        let end = t.find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))).unwrap_or(t.len());
        t[..end].parse::<f64>().ok()
    };
    let value = num("value").or_else(from_text)?;
    let (min, max) = match (num("min"), num("max")) {
        (Some(a), Some(b)) if b > a => (a, b),
        _ => (f64::MIN, f64::MAX),
    };
    Some(Range { value, min, max, step: num("step").unwrap_or(0.0) })
}

/// One difference between two snapshots. Ids refer to the new snapshot,
/// except removed children, which are only in the old one.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The children of `parent` (None: the window) changed. Apply
    /// `removed` (old positions, highest first) to the old list, then
    /// `added` (new positions, lowest first) to get the new list.
    Children { parent: Option<AccessId>, removed: Vec<(usize, AccessId)>, added: Vec<(usize, AccessId)> },
    Name(AccessId),
    Role(AccessId),
    /// The value text or number changed.
    Value(AccessId),
    /// Checked, expanded, selected, disabled, or the bounds became empty
    /// or not empty (focus has its own change).
    States(AccessId),
    Bounds(AccessId),
    /// The selected children of this container changed.
    Selection(AccessId),
    Focus { old: Option<AccessId>, new: Option<AccessId> },
    /// The caret of a field moved.
    Caret(AccessId),
    /// The selected text of a field changed.
    TextSelection(AccessId),
}

/// What changed from `old` to `new`, in an order that can be announced:
/// structure first, then properties, then focus and caret.
pub fn diff(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    let mut out = Vec::new();
    // the window's child
    let (a, b) = (old.root().map(|r| r.id), new.root().map(|r| r.id));
    if a != b {
        out.push(Change::Children { parent: None, removed: a.map(|a| (0, a)).into_iter().collect(), added: b.map(|b| (0, b)).into_iter().collect() });
    }
    let mut selection_parents = Vec::new();
    for n in &new.items {
        let Some(o) = old.get(n.id) else { continue };
        if o.children != n.children {
            out.push(children_change(n.id, &o.children, &n.children));
        }
        if o.name != n.name {
            out.push(Change::Name(n.id));
        }
        if o.role != n.role {
            out.push(Change::Role(n.id));
        }
        if o.value != n.value || o.range != n.range {
            out.push(Change::Value(n.id));
        }
        let empty = |r: Rect| r.width <= 0.0 || r.height <= 0.0;
        if o.checked != n.checked || o.expanded != n.expanded || o.selected != n.selected || o.disabled != n.disabled || o.multiline != n.multiline || empty(o.bounds) != empty(n.bounds) {
            out.push(Change::States(n.id));
        }
        if o.bounds != n.bounds {
            out.push(Change::Bounds(n.id));
        }
        if o.selected != n.selected
            && let Some(p) = n.parent
            && !selection_parents.contains(&p)
        {
            selection_parents.push(p);
        }
    }
    out.extend(selection_parents.into_iter().map(Change::Selection));
    if old.focus != new.focus {
        out.push(Change::Focus { old: old.focus, new: new.focus });
    }
    if let Some(c) = new.caret {
        let before = old.caret.filter(|o| o.node == c.node);
        if before.map(|o| o.offset) != Some(c.offset) {
            out.push(Change::Caret(c.node));
        }
        if before.map(|o| o.selection) != Some(c.selection) && (c.selection.0 != c.selection.1 || before.is_some_and(|o| o.selection.0 != o.selection.1)) {
            out.push(Change::TextSelection(c.node));
        }
    }
    out
}

/// The removals and additions that turn `old` into `new`. When the kept
/// children changed order, all old ones are removed and all new ones added.
fn children_change(parent: AccessId, old: &[AccessId], new: &[AccessId]) -> Change {
    let removed: Vec<(usize, AccessId)> = old.iter().enumerate().rev().filter(|(_, c)| !new.contains(c)).map(|(i, &c)| (i, c)).collect();
    let added: Vec<(usize, AccessId)> = new.iter().enumerate().filter(|(_, c)| !old.contains(c)).map(|(i, &c)| (i, c)).collect();
    let kept_old = old.iter().filter(|c| new.contains(c));
    let kept_new = new.iter().filter(|c| old.contains(c));
    if kept_old.eq(kept_new) {
        Change::Children { parent: Some(parent), removed, added }
    } else {
        Change::Children { parent: Some(parent), removed: old.iter().copied().enumerate().rev().collect(), added: new.iter().copied().enumerate().collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[u64]) -> Vec<AccessId> {
        v.iter().map(|&i| AccessId { node: NodeId(1), part: i }).collect()
    }

    fn apply(old: &[AccessId], c: &Change) -> Vec<AccessId> {
        let Change::Children { removed, added, .. } = c else { panic!() };
        let mut l = old.to_vec();
        for &(i, id) in removed {
            assert_eq!(l.remove(i), id);
        }
        for &(i, id) in added {
            l.insert(i, id);
        }
        l
    }

    #[test]
    fn children_changes_apply_in_order() {
        for (a, b) in [(vec![1, 2, 3], vec![1, 3]), (vec![1, 3], vec![0, 1, 2, 3, 4]), (vec![1, 2, 3], vec![3, 2, 1]), (vec![], vec![5]), (vec![1, 2], vec![2, 9])] {
            let (a, b) = (ids(&a), ids(&b));
            assert_eq!(apply(&a, &children_change(AccessId::node(NodeId(100)), &a, &b)), b);
        }
        // no reorder: only the real changes
        let p = AccessId::node(NodeId(100));
        let c = children_change(p, &ids(&[1, 2, 3]), &ids(&[1, 3, 4]));
        assert_eq!(c, Change::Children { parent: Some(p), removed: ids(&[2]).into_iter().map(|i| (1, i)).collect(), added: ids(&[4]).into_iter().map(|i| (2, i)).collect() });
    }
}
