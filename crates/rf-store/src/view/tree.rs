//! A live query as the items of a tree view.

use crate::live::{Diff, LiveQuery, Subscription};
use crate::model::{FieldId, Key, Record};
use crate::StoreError;
use renderfi::{NodeId, Ui};
use rf_util::FastMap;
use rf_widgets::Widgets;
use rf_widgets::tree_view::{ItemId, TreeModel};
use std::sync::Arc;

/// Shows a live query in a `tree-view`: one item per record, under the
/// item of the record its parent field names (a record whose parent is
/// empty or not in the result is a root). Siblings are in the query's
/// order. Every field is an item field, for `{item.name}` in row
/// templates; the label is one field.
///
/// A diff changes only its item: an insert adds one item, an update sets
/// its fields (and moves it when its parent or its place changed).
pub struct TreeView {
    sub: Subscription,
    tree: NodeId,
    label: FieldId,
    parent: Option<FieldId>,
    names: Arc<[Arc<str>]>,
    items: FastMap<Key, (ItemId, Arc<Record>)>,
    by_item: FastMap<ItemId, Key>,
    /// Records whose parent is not there (yet), by the parent's key.
    orphans: FastMap<Key, Vec<Key>>,
}

impl TreeView {
    /// Show `live` in `tree`. `label`: the field shown as the label;
    /// `parent`: the field that holds the parent's key (None: a flat list).
    pub fn new(ui: &mut Ui, widgets: &mut Widgets, tree: NodeId, live: &LiveQuery, label: &str, parent: Option<&str>) -> Result<TreeView, StoreError> {
        let collection = live.collection();
        let field = |n: &str| live.field(n).ok_or_else(|| StoreError::UnknownField(collection.clone(), n.into()));
        let label = field(label)?;
        let parent = parent.map(field).transpose()?;
        let mut v = TreeView { sub: live.subscribe(), tree, label, parent, names: live.field_names(), items: FastMap::default(), by_item: FastMap::default(), orphans: FastMap::default() };
        widgets.set_tree_model(ui, tree, TreeModel::new()).map_err(|e| StoreError::Invalid(format!("TreeView: {e}")))?;
        v.fill(widgets);
        Ok(v)
    }

    /// The item of a record.
    pub fn item(&self, key: &Key) -> Option<ItemId> {
        self.items.get(key).map(|i| i.0)
    }

    /// The record key of an item (for the tree's events).
    pub fn key(&self, item: ItemId) -> Option<&Key> {
        self.by_item.get(&item)
    }

    fn parent_key(&self, r: &Record) -> Option<Key> {
        self.parent.and_then(|p| Key::from_value(r.get(p)))
    }

    fn fill(&mut self, widgets: &mut Widgets) {
        self.items.clear();
        self.by_item.clear();
        self.orphans.clear();
        let rows = self.sub.query().rows();
        let Some(model) = widgets.tree_model_mut(self.tree) else { return };
        let keep = std::mem::take(&mut model.toggles);
        *model = TreeModel::new();
        model.toggles = keep;
        // all items as roots in query order, then each under its parent
        // (appended in query order, so siblings keep it)
        for r in &rows {
            let id = model.add(None, r.text(self.label));
            set_fields(model, id, &self.names, r);
            self.items.insert(r.key().clone(), (id, r.clone()));
            self.by_item.insert(id, r.key().clone());
        }
        for r in &rows {
            let id = self.items[r.key()].0;
            match self.parent_key(r) {
                Some(pk) if pk != *r.key() => match self.items.get(&pk) {
                    Some(&(p, _)) if !model.is_inside(p, id) => {
                        let at = model.children_of(Some(p)).len();
                        model.restore_positions(&[(id, Some(p), at)]);
                    }
                    Some(_) => {}
                    None => self.orphans.entry(pk).or_default().push(r.key().clone()),
                },
                _ => {}
            }
        }
    }

    /// Where `r` goes among the children of `parent`: by the query's order.
    fn place(&self, model: &TreeModel, parent: Option<ItemId>, r: &Record, skip: ItemId) -> usize {
        let q = self.sub.query();
        let sibs: Vec<ItemId> = model.children_of(parent).iter().copied().filter(|&s| s != skip).collect();
        sibs.partition_point(|s| self.by_item.get(s).and_then(|k| self.items.get(k)).is_some_and(|(_, sr)| q.compare(sr, r).is_lt()))
    }

    /// Put an item under its parent (or at the roots), in order.
    fn settle(&mut self, model: &mut TreeModel, key: &Key) {
        let Some((id, r)) = self.items.get(key).cloned() else { return };
        let parent = match self.parent_key(&r) {
            Some(pk) if pk != *key => match self.items.get(&pk) {
                Some(&(p, _)) if !model.is_inside(p, id) => Some(p),
                Some(_) => None,
                None => {
                    self.orphans.entry(pk).or_default().push(key.clone());
                    None
                }
            },
            _ => None,
        };
        let at = self.place(model, parent, &r, id);
        model.restore_positions(&[(id, parent, at)]);
    }

    /// Apply the query's changes to the tree. Returns true if anything changed.
    pub fn sync(&mut self, widgets: &mut Widgets) -> bool {
        let diffs = self.sub.take();
        if diffs.is_empty() {
            return false;
        }
        if diffs.iter().any(|d| matches!(d, Diff::Reset)) {
            self.fill(widgets);
            return true;
        }
        let Some(model) = widgets.tree_model_mut(self.tree) else { return false };
        let mut model_owned = std::mem::take(model);
        for d in diffs {
            match d {
                Diff::Insert { record, .. } => {
                    let key = record.key().clone();
                    let id = model_owned.add(None, record.text(self.label));
                    set_fields(&mut model_owned, id, &self.names, &record);
                    self.items.insert(key.clone(), (id, record));
                    self.by_item.insert(id, key.clone());
                    self.settle(&mut model_owned, &key);
                    // children that waited for this record
                    for child in self.orphans.remove(&key).unwrap_or_default() {
                        if self.items.contains_key(&child) {
                            self.settle(&mut model_owned, &child);
                        }
                    }
                }
                Diff::Remove { record, .. } => {
                    let key = record.key();
                    let Some((id, _)) = self.items.remove(key) else { continue };
                    self.by_item.remove(&id);
                    // the children become roots until their parent is back
                    let kids: Vec<ItemId> = model_owned.children_of(Some(id)).to_vec();
                    for k in kids {
                        if let Some(ck) = self.by_item.get(&k).cloned() {
                            self.settle(&mut model_owned, &ck);
                        }
                    }
                    model_owned.remove(id);
                }
                Diff::Move { record, .. } => {
                    if let Some(e) = self.items.get_mut(record.key()) {
                        e.1 = record.clone();
                    }
                    self.settle(&mut model_owned, record.key());
                }
                Diff::Update { before, after, .. } => {
                    let key = after.key().clone();
                    let Some(e) = self.items.get_mut(&key) else { continue };
                    e.1 = after.clone();
                    let id = e.0;
                    model_owned.item_mut(id).label = after.text(self.label).to_string();
                    set_fields(&mut model_owned, id, &self.names, &after);
                    if self.parent.is_some_and(|p| before.get(p) != after.get(p)) {
                        self.settle(&mut model_owned, &key);
                    }
                }
                Diff::Reset => {}
            }
        }
        if let Some(model) = widgets.tree_model_mut(self.tree) {
            *model = model_owned;
        }
        true
    }
}

fn set_fields(model: &mut TreeModel, id: ItemId, names: &[Arc<str>], r: &Record) {
    let item = model.item_mut(id);
    for (n, v) in names.iter().zip(r.values()) {
        if item.field(n) != Some(v) {
            item.set_field(n, v.clone());
        }
    }
}
