//! The data of a tree-view: items with a parent, children, a label, an
//! icon, and expanded / selected state. Plain Rust, no UI: an app builds
//! it, changes it and gives it to the view.

use crate::sort::value_cmp;
use renderfi::Value;
use std::cmp::Ordering;
use std::sync::Arc;

pub use crate::sort::natural_cmp;

/// An item of a [`TreeModel`]. Ids are given by [`TreeModel::add`] and stay
/// valid until the item is removed (they are never used again).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(pub u32);

impl ItemId {
    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

/// One item. The app may change `label`, `icon`, `expanded`, `flags` and
/// `data` directly through [`TreeModel::item_mut`]; the parent, the
/// children and the selection change only through the model's methods.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub label: String,
    /// The name of an svg registered with `Ui::add_svg`. Empty: no icon.
    pub icon: Arc<str>,
    /// The children are shown.
    pub expanded: bool,
    /// Bit `i` is the state of toggle `i` (see [`TreeModel::toggles`]).
    pub flags: u32,
    /// Free for the app (an object id, an index into its own data).
    pub data: u64,
    /// Named values for the bindings of a row template: `{item.size}`
    /// shows the field "size" (see the tree-view docs). Set them with
    /// [`Item::set_field`]; the view writes the user's edits back here.
    pub fields: Vec<(Arc<str>, Value)>,
    /// The kind of the item, like "folder" or "file". A row is built from
    /// the `<tree-template kind="...">` of its kind (else from the template
    /// without a kind), and has the kind as a class. Empty: no kind.
    pub kind: Arc<str>,
    /// The children are not loaded yet: the row has a twirl, and opening
    /// it shows a loading row and asks the app for them (the `load` event,
    /// or the loader of [`Widgets::set_tree_loader`](crate::Widgets::set_tree_loader)).
    /// Add the children and set it to false (also when there are none).
    pub lazy: bool,
    selected: bool,
    parent: Option<ItemId>,
    children: Vec<ItemId>,
    alive: bool,
}

impl Item {
    pub fn selected(&self) -> bool {
        self.selected
    }
    pub fn parent(&self) -> Option<ItemId> {
        self.parent
    }
    pub fn children(&self) -> &[ItemId] {
        &self.children
    }
    /// The field `name` (None if it was never set).
    pub fn field(&self, name: &str) -> Option<&Value> {
        self.fields.iter().find(|f| &*f.0 == name).map(|f| &f.1)
    }
    /// Set the field `name` (see [`Item::fields`]).
    pub fn set_field(&mut self, name: &str, value: impl Into<Value>) {
        let value = value.into();
        match self.fields.iter_mut().find(|f| &*f.0 == name) {
            Some(f) => f.1 = value,
            None => self.fields.push((name.into(), value)),
        }
    }
}

/// An icon at the right of every row that switches a flag of the item
/// (like the eye and the lock in Blender's outliner).
#[derive(Clone, Debug, PartialEq)]
pub struct Toggle {
    /// What the flag means, like "visible". Sent with the toggle event.
    pub name: Arc<str>,
    /// Icon (svg name) when the flag is on, and when it is off.
    pub on: Arc<str>,
    pub off: Arc<str>,
}

impl Toggle {
    pub fn new(name: &str, on: &str, off: &str) -> Toggle {
        Toggle { name: name.into(), on: on.into(), off: off.into() }
    }
    /// The eye: shown or hidden. Uses the widget icons `rf-eye` and `rf-eye-off`.
    pub fn visible() -> Toggle {
        Toggle::new("visible", "rf-eye", "rf-eye-off")
    }
    /// The lock: locked or free. Uses the widget icons `rf-lock` and `rf-unlock`.
    pub fn lock() -> Toggle {
        Toggle::new("lock", "rf-lock", "rf-unlock")
    }
}

/// Where dropped items go, next to the target item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropPosition {
    /// Before the target, under the same parent.
    Before,
    /// After the target, under the same parent.
    After,
    /// Into the target, as its last children.
    Into,
}

/// Items dragged onto a target: what a `move` event asks for. Apply it
/// with [`TreeModel::apply_move`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeMove {
    /// The moved items in tree order. None of them is inside another.
    pub items: Vec<ItemId>,
    pub target: ItemId,
    pub position: DropPosition,
}

/// How a [`TreeModel`] keeps its items sorted (see [`TreeModel::set_sort`]).
/// The children of each item are sorted among themselves: the tree
/// stays a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeSort {
    /// What to sort by: `label` (the item's label) or the name of a field
    /// ([`Item::fields`]). Fields compare by type: numbers by value, text
    /// with [`natural_cmp`] ("file 9" before "file 10"), false before
    /// true. Items without the field come last.
    pub key: Arc<str>,
    pub descending: bool,
    /// Folders come before the other items, in both directions. A folder
    /// is an item with children, a lazy item or one of kind `folder`.
    pub folders_first: bool,
}

impl TreeSort {
    /// Sort by `key`, ascending, folders not first.
    pub fn by(key: &str) -> TreeSort {
        TreeSort { key: key.into(), descending: false, folders_first: false }
    }

    /// Compare two items in this order.
    pub fn compare(&self, a: &Item, b: &Item) -> Ordering {
        let folder = |i: &Item| !i.children.is_empty() || i.lazy || &*i.kind == "folder";
        let by_kind = if self.folders_first { folder(b).cmp(&folder(a)) } else { Ordering::Equal };
        by_kind.then_with(|| {
            let o = if &*self.key == "label" {
                natural_cmp(&a.label, &b.label)
            } else {
                match (a.field(&self.key).filter(|v| **v != Value::Null), b.field(&self.key).filter(|v| **v != Value::Null)) {
                    (Some(x), Some(y)) => value_cmp(x, y),
                    // items without a value last, in both directions
                    (x, y) => return x.is_none().cmp(&y.is_none()),
                }
            };
            if self.descending { o.reverse() } else { o }
        })
    }
}

/// A tree of items.
#[derive(Clone, Debug, Default)]
pub struct TreeModel {
    items: Vec<Item>,
    roots: Vec<ItemId>,
    /// The icons at the right of every row.
    pub toggles: Vec<Toggle>,
    /// The item the keyboard is on (Blender's active object).
    active: Option<ItemId>,
    /// The selected items, in no order (so clearing costs only what is selected).
    selection: Vec<ItemId>,
    /// The order the items are kept in (see [`TreeModel::set_sort`]),
    /// a count of its changes, and whether items came or moved since
    /// the last sort.
    sort: Option<TreeSort>,
    sort_version: u32,
    unsorted: bool,
}

impl TreeModel {
    pub fn new() -> TreeModel {
        TreeModel::default()
    }

    /// A model with toggle icons at the right of every row.
    pub fn with_toggles(toggles: Vec<Toggle>) -> TreeModel {
        TreeModel { toggles, ..TreeModel::default() }
    }

    /// Add an item as the last child of `parent` (or as the last root).
    pub fn add(&mut self, parent: Option<ItemId>, label: impl Into<String>) -> ItemId {
        let id = ItemId(self.items.len() as u32);
        self.items.push(Item { label: label.into(), parent, alive: true, ..Item::default() });
        match parent {
            Some(p) => self.items[p.index()].children.push(id),
            None => self.roots.push(id),
        }
        self.unsorted = true;
        id
    }

    /// Set a field of an item, for row templates (see [`Item::fields`]).
    pub fn set_field(&mut self, id: ItemId, name: &str, value: impl Into<Value>) {
        self.item_mut(id).set_field(name, value);
        self.unsorted |= self.sort.as_ref().is_some_and(|s| &*s.key == name);
    }

    /// Like [`TreeModel::add`], with a kind (see [`Item::kind`]).
    pub fn add_kind(&mut self, parent: Option<ItemId>, label: impl Into<String>, kind: &str) -> ItemId {
        let id = self.add(parent, label);
        self.items[id.index()].kind = kind.into();
        id
    }

    /// An item whose children come later (see [`Item::lazy`]).
    pub fn add_lazy(&mut self, parent: Option<ItemId>, label: impl Into<String>) -> ItemId {
        let id = self.add(parent, label);
        self.items[id.index()].lazy = true;
        id
    }

    /// The children of `id` arrived: add them with [`TreeModel::add`]
    /// first, then call this (also when there are none).
    pub fn set_loaded(&mut self, id: ItemId) {
        self.item_mut(id).lazy = false;
    }

    /// Like [`TreeModel::add`], with an icon.
    pub fn add_with_icon(&mut self, parent: Option<ItemId>, label: impl Into<String>, icon: &str) -> ItemId {
        let id = self.add(parent, label);
        self.items[id.index()].icon = icon.into();
        id
    }

    /// Remove an item and everything inside it.
    pub fn remove(&mut self, id: ItemId) {
        if !self.contains(id) {
            return;
        }
        self.detach(id);
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            let item = &mut self.items[i.index()];
            item.alive = false;
            stack.append(&mut item.children);
        }
        let items = &mut self.items;
        self.selection.retain(|&i| {
            let keep = items[i.index()].alive;
            items[i.index()].selected &= keep;
            keep
        });
        if self.active.is_some_and(|a| !self.contains(a)) {
            self.active = None;
        }
    }

    /// Sort the children of every item, and the roots, with `compare`,
    /// once. Stable: equal items keep their order. It ends the order of
    /// [`TreeModel::set_sort`]: items added later are not sorted (the
    /// sort arrow of the tree-view stays).
    pub fn sort_by(&mut self, compare: impl FnMut(&Item, &Item) -> Ordering) {
        self.sort = None;
        self.sort_lists(compare);
    }

    fn sort_lists(&mut self, mut compare: impl FnMut(&Item, &Item) -> Ordering) {
        let mut lists = std::mem::take(&mut self.roots);
        lists.sort_by(|a, b| compare(&self.items[a.index()], &self.items[b.index()]));
        self.roots = lists;
        for i in 0..self.items.len() {
            if self.items[i].children.len() < 2 {
                continue;
            }
            let mut kids = std::mem::take(&mut self.items[i].children);
            kids.sort_by(|a, b| compare(&self.items[a.index()], &self.items[b.index()]));
            self.items[i].children = kids;
        }
        self.unsorted = false;
    }

    /// Sort the items now and keep them in this order: items that are
    /// added or moved later, and items whose sort field
    /// [`TreeModel::set_field`] changes, are put in place before the
    /// tree-view shows them. None: no order (the items stay where they
    /// are). A tree-view shows the order as the arrow of the column with
    /// the same `sort` key. A click on a column header calls this.
    /// After changing labels or fields through [`TreeModel::item_mut`],
    /// call it again.
    pub fn set_sort(&mut self, sort: Option<TreeSort>) {
        self.sort = sort;
        self.sort_version = self.sort_version.wrapping_add(1);
        self.unsorted = true;
        self.keep_sorted();
    }

    /// The order of [`TreeModel::set_sort`], if any.
    pub fn sorting(&self) -> Option<&TreeSort> {
        self.sort.as_ref()
    }

    /// Changes with every [`TreeModel::set_sort`] (so a view sees a new order).
    pub(crate) fn sort_version(&self) -> u32 {
        self.sort_version
    }

    /// Sort again if items came or moved since the last sort. Returns
    /// true if it sorted.
    pub(crate) fn keep_sorted(&mut self) -> bool {
        if !std::mem::take(&mut self.unsorted) {
            return false;
        }
        let Some(sort) = self.sort.take() else { return false };
        self.sort_lists(|a, b| sort.compare(a, b));
        self.sort = Some(sort);
        true
    }

    /// True if `id` is an item of this model (not removed).
    pub fn contains(&self, id: ItemId) -> bool {
        self.items.get(id.index()).is_some_and(|i| i.alive)
    }

    /// The item. Panics if it was removed.
    pub fn item(&self, id: ItemId) -> &Item {
        let item = &self.items[id.index()];
        assert!(item.alive, "tree item {id:?} was removed");
        item
    }

    pub fn item_mut(&mut self, id: ItemId) -> &mut Item {
        let item = &mut self.items[id.index()];
        assert!(item.alive, "tree item {id:?} was removed");
        item
    }

    pub fn roots(&self) -> &[ItemId] {
        &self.roots
    }

    /// The children of `parent`, or the roots.
    pub fn children_of(&self, parent: Option<ItemId>) -> &[ItemId] {
        match parent {
            Some(p) => &self.items[p.index()].children,
            None => &self.roots,
        }
    }

    pub fn parent(&self, id: ItemId) -> Option<ItemId> {
        self.items[id.index()].parent
    }

    /// Number of items (removed ones not counted).
    pub fn len(&self) -> usize {
        self.items.iter().filter(|i| i.alive).count()
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// One more than the largest id ever given: the size for tables indexed by id.
    pub(crate) fn capacity(&self) -> usize {
        self.items.len()
    }

    /// Levels above `id` (a root is 0).
    pub fn depth(&self, id: ItemId) -> usize {
        std::iter::successors(self.parent(id), |&p| self.parent(p)).count()
    }

    /// True if `item` is `ancestor` or inside it.
    pub fn is_inside(&self, item: ItemId, ancestor: ItemId) -> bool {
        std::iter::successors(Some(item), |&p| self.parent(p)).any(|p| p == ancestor)
    }

    /// Every item in tree order (parents before children), expanded or not.
    pub fn preorder(&self) -> Vec<ItemId> {
        let mut out = Vec::with_capacity(self.items.len());
        let mut stack: Vec<ItemId> = self.roots.iter().rev().copied().collect();
        while let Some(i) = stack.pop() {
            out.push(i);
            stack.extend(self.items[i.index()].children.iter().rev());
        }
        out
    }

    // ---- state ------------------------------------------------------------

    pub fn set_expanded(&mut self, id: ItemId, on: bool) {
        self.item_mut(id).expanded = on;
    }

    /// Expand or collapse `id` and everything inside it.
    pub fn set_expanded_all(&mut self, id: ItemId, on: bool) {
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            let item = &mut self.items[i.index()];
            item.expanded = on;
            stack.extend(item.children.iter().copied());
        }
    }

    /// The selected items in tree order.
    pub fn selected(&self) -> Vec<ItemId> {
        match self.selection.len() {
            0 => Vec::new(),
            1 => self.selection.clone(),
            _ => self.preorder().into_iter().filter(|&i| self.items[i.index()].selected).collect(),
        }
    }

    /// The selected items in no particular order (cheap).
    pub fn selection(&self) -> &[ItemId] {
        &self.selection
    }

    pub fn is_selected(&self, id: ItemId) -> bool {
        self.items[id.index()].selected
    }

    /// Select or deselect one item. Returns true if that changed it.
    pub fn set_selected(&mut self, id: ItemId, on: bool) -> bool {
        let item = self.item_mut(id);
        if item.selected == on {
            return false;
        }
        item.selected = on;
        if on {
            self.selection.push(id);
        } else if let Some(at) = self.selection.iter().position(|&i| i == id) {
            self.selection.swap_remove(at);
        }
        true
    }

    pub fn clear_selection(&mut self) {
        for i in self.selection.drain(..) {
            self.items[i.index()].selected = false;
        }
    }

    /// Select only `id` and make it the active item.
    pub fn select_only(&mut self, id: ItemId) {
        self.clear_selection();
        self.set_selected(id, true);
        self.active = Some(id);
    }

    /// The item the keyboard is on.
    pub fn active(&self) -> Option<ItemId> {
        self.active.filter(|&a| self.contains(a))
    }

    pub fn set_active(&mut self, id: Option<ItemId>) {
        self.active = id.filter(|&a| self.contains(a));
    }

    /// The state of toggle `toggle` of an item.
    pub fn flag(&self, id: ItemId, toggle: usize) -> bool {
        self.item(id).flags & (1 << toggle) != 0
    }

    pub fn set_flag(&mut self, id: ItemId, toggle: usize, on: bool) {
        let f = &mut self.item_mut(id).flags;
        *f = if on { *f | (1 << toggle) } else { *f & !(1 << toggle) };
    }

    // ---- moving -----------------------------------------------------------

    /// Take `id` out of its parent's children (or the roots).
    fn detach(&mut self, id: ItemId) {
        let parent = self.items[id.index()].parent;
        let list = match parent {
            Some(p) => &mut self.items[p.index()].children,
            None => &mut self.roots,
        };
        list.retain(|&c| c != id);
        self.items[id.index()].parent = None;
    }

    /// True if the move can be done: every item exists, and the target is
    /// not one of them nor inside one.
    pub fn can_move(&self, m: &TreeMove) -> bool {
        self.contains(m.target) && !m.items.is_empty() && m.items.iter().all(|&i| self.contains(i) && !self.is_inside(m.target, i))
    }

    /// Move items next to or into a target (see [`TreeMove`]). Returns
    /// false (and changes nothing) if the move is not possible.
    pub fn apply_move(&mut self, m: &TreeMove) -> bool {
        if !self.can_move(m) {
            return false;
        }
        // items inside other moved items move with them
        let items: Vec<ItemId> = m.items.iter().copied().filter(|&i| !m.items.iter().any(|&o| o != i && self.is_inside(i, o))).collect();
        for &i in &items {
            self.detach(i);
        }
        let (parent, at) = match m.position {
            DropPosition::Into => (Some(m.target), self.items[m.target.index()].children.len()),
            DropPosition::Before | DropPosition::After => {
                let parent = self.parent(m.target);
                let at = self.children_of(parent).iter().position(|&c| c == m.target).unwrap_or(0);
                (parent, if m.position == DropPosition::After { at + 1 } else { at })
            }
        };
        for &i in &items {
            self.items[i.index()].parent = parent;
        }
        let list = match parent {
            Some(p) => &mut self.items[p.index()].children,
            None => &mut self.roots,
        };
        list.splice(at..at, items);
        self.unsorted = true;
        true
    }

    /// Where an item is: its parent and its index among the parent's
    /// children (or the roots). Keep these before a move to undo it with
    /// [`TreeModel::restore_positions`].
    pub fn position(&self, id: ItemId) -> (Option<ItemId>, usize) {
        let parent = self.parent(id);
        (parent, self.children_of(parent).iter().position(|&c| c == id).unwrap_or(0))
    }

    /// Put items back where [`TreeModel::position`] said they were (the
    /// undo of a move). All are taken out first, then put back in index
    /// order, so the indexes hold again.
    pub fn restore_positions(&mut self, places: &[(ItemId, Option<ItemId>, usize)]) {
        let mut places: Vec<_> = places.iter().copied().filter(|p| self.contains(p.0) && p.1.is_none_or(|q| self.contains(q))).collect();
        places.sort_by_key(|p| p.2);
        for &(id, ..) in &places {
            self.detach(id);
        }
        for (id, parent, at) in places {
            self.items[id.index()].parent = parent;
            let list = match parent {
                Some(p) => &mut self.items[p.index()].children,
                None => &mut self.roots,
            };
            list.insert(at.min(list.len()), id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(m: &TreeModel, ids: &[ItemId]) -> Vec<String> {
        ids.iter().map(|&i| m.item(i).label.clone()).collect()
    }

    #[test]
    fn add_move_remove() {
        let mut m = TreeModel::new();
        let a = m.add(None, "a");
        let b = m.add(None, "b");
        let a1 = m.add(Some(a), "a1");
        let a2 = m.add(Some(a), "a2");
        assert_eq!(m.depth(a2), 1);
        assert_eq!(labels(&m, &m.preorder()), ["a", "a1", "a2", "b"]);
        // a2 before a1, then b into a
        assert!(m.apply_move(&TreeMove { items: vec![a2], target: a1, position: DropPosition::Before }));
        assert!(m.apply_move(&TreeMove { items: vec![b], target: a, position: DropPosition::Into }));
        assert_eq!(labels(&m, &m.preorder()), ["a", "a2", "a1", "b"]);
        assert_eq!(m.parent(b), Some(a));
        // not into itself or its own child
        assert!(!m.apply_move(&TreeMove { items: vec![a], target: a1, position: DropPosition::Into }));
        // not next to one of the moved items either
        assert!(!m.apply_move(&TreeMove { items: vec![a1, a], target: a, position: DropPosition::After }));
        // a child moved with its parent stays inside it
        let c = m.add(None, "c");
        assert!(m.apply_move(&TreeMove { items: vec![a, a1], target: c, position: DropPosition::After }));
        assert_eq!(labels(&m, &m.preorder()), ["c", "a", "a2", "a1", "b"]);
        // undo a move: two items move before a third and come back
        let mut u = TreeModel::new();
        let ids: Vec<ItemId> = ["p", "q", "r", "s"].iter().map(|l| u.add(None, *l)).collect();
        let before: Vec<_> = [ids[2], ids[3]].iter().map(|&i| (i, u.position(i).0, u.position(i).1)).collect();
        assert!(u.apply_move(&TreeMove { items: vec![ids[2], ids[3]], target: ids[0], position: DropPosition::Before }));
        assert_eq!(labels(&u, &u.preorder()), ["r", "s", "p", "q"]);
        u.restore_positions(&before);
        assert_eq!(labels(&u, &u.preorder()), ["p", "q", "r", "s"]);
        m.remove(a);
        assert_eq!(labels(&m, &m.preorder()), ["c"]);
        assert!(!m.contains(a1));
        assert_eq!(m.len(), 1);
    }
}
