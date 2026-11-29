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

use crate::{Diagnostic, Error, NodeId, Ui, Value, atoms};
use rf_core::Atom;
use rf_markup::Document;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The children of a `<repeat>`, kept as parsed markup.
pub(crate) struct Template {
    pub doc: Arc<Document>,
    pub children: Vec<usize>,
    /// The sandboxed document the template is part of (its container):
    /// rows built later belong to it too.
    pub sandbox: Option<NodeId>,
}

struct Repeat {
    node: NodeId,
    template: Arc<Template>,
    /// row key -> the nodes built for that row
    rows: HashMap<String, Vec<NodeId>>,
    /// Virtual lists: the row range [first, last) that is built.
    window: Option<(usize, usize)>,
}

/// Extra rows built above and below the view, so small scrolls need no work.
const OVERSCAN: usize = 4;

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

/// A queued data change from another thread.
enum DataOp {
    Set(String, Value),
    List(String, Vec<Row>),
}

/// Sends data changes from any thread. They are applied in order at the
/// start of the next `Ui::update`. Cheap to clone.
#[derive(Clone)]
pub struct DataSender {
    queue: Arc<std::sync::Mutex<Vec<DataOp>>>,
}

impl DataSender {
    pub fn set(&self, path: impl Into<String>, value: impl Into<Value>) {
        self.queue.lock().unwrap().push(DataOp::Set(path.into(), value.into()));
    }
    pub fn set_list(&self, path: impl Into<String>, rows: Vec<Row>) {
        self.queue.lock().unwrap().push(DataOp::List(path.into(), rows));
    }
}

#[derive(Default)]
pub(crate) struct DataStore {
    /// Changes sent from other threads, applied at the next update.
    queue: Arc<std::sync::Mutex<Vec<DataOp>>>,
    values: HashMap<String, Value>,
    /// path -> properties that show it
    bindings: HashMap<String, Vec<(NodeId, Atom)>>,
    /// list path -> row keys in order
    lists: HashMap<String, Vec<String>>,
    /// list path -> the field names its rows had (to forget the data of a
    /// removed row without looking at every value)
    list_fields: HashMap<String, Vec<String>>,
    /// list path -> repeats showing it
    repeats: HashMap<String, Vec<Repeat>>,
    /// While building a row: what `item` stands for.
    scope: Option<String>,
    /// Node types whose markup children are kept as a template
    /// (`Ui::add_template_type`). Empty for most UIs.
    pub(crate) template_types: Vec<rf_core::TypeId>,
    /// Template node -> its children as parsed markup.
    templates: HashMap<NodeId, Arc<Template>>,
}

impl DataStore {
    /// For memory reports: about the bytes of the values, bindings and
    /// lists, and how many values there are.
    pub(crate) fn memory(&self) -> (usize, usize) {
        use rf_util::mem::{map_bytes, vec_bytes};
        let values: usize = self.values.iter().map(|(k, v)| k.capacity() + v.as_str().map_or(0, str::len)).sum();
        let bindings: usize = self.bindings.iter().map(|(k, v)| k.capacity() + vec_bytes(v)).sum();
        let lists: usize = self.lists.iter().map(|(k, v)| k.capacity() + vec_bytes(v) + v.iter().map(String::capacity).sum::<usize>()).sum();
        let bytes = map_bytes(&self.values) + values + map_bytes(&self.bindings) + bindings + map_bytes(&self.lists) + lists + map_bytes(&self.repeats) + map_bytes(&self.templates);
        (bytes, self.values.len())
    }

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

    /// Every data path that has a value, a binding or a list, sorted. For
    /// tools: code completion offers them inside `{...}`.
    pub fn data_paths(&self) -> Vec<String> {
        let d = &self.data;
        let mut out: Vec<String> = d.values.keys().chain(d.bindings.keys()).chain(d.lists.keys()).cloned().collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Bind `prop` of `node` to `path`. Applies the current value now, if any.
    pub fn bind(&mut self, node: NodeId, prop: &str, path: &str) -> Result<(), Error> {
        if !valid_path(path) {
            return Err(Error::InvalidArgument("data path must be dotted names, like scene.selected"));
        }
        let atom = self.ctx.intern(prop);
        // check the property exists on this node
        if self.ctx.type_info(node).and_then(|t| t.property(atom)).is_none() {
            // (reading the property makes the error that names it)
            return Err(self.ctx.get(node, atom).err().unwrap_or(Error::InvalidHandle { node }));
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

    /// The data path that `prop` of `node` is bound to, if any (for undo:
    /// a widget changes its own property, the store still has the old value).
    pub fn binding_of(&self, node: NodeId, prop: Atom) -> Option<&str> {
        self.data.bindings.iter().find(|(_, list)| list.contains(&(node, prop))).map(|(p, _)| p.as_str())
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
        self.note_fields(path, &rows);
        let keys: Vec<String> = rows.into_iter().map(|r| r.key).collect();
        // forget data of removed rows
        if let Some(old) = self.data.lists.get(path) {
            let new: HashSet<&String> = keys.iter().collect();
            let gone: HashSet<&String> = old.iter().filter(|k| !new.contains(k)).collect();
            if !gone.is_empty() {
                let prefixes: Vec<String> = gone.iter().map(|k| format!("{path}.{k}.")).collect();
                self.data.values.retain(|p, _| !prefixes.iter().any(|x| p.starts_with(x)));
            }
        }
        self.data.lists.insert(path.to_string(), keys);
        self.sync_repeats(path);
        errors
    }

    /// Change a list in place: take out `remove` rows at `index` and put
    /// `rows` there (C: no call yet; Rust views such as rf-store's use it).
    /// Only those rows are built or destroyed; the nodes of the other rows
    /// are not touched, so a change costs what changed, not the length of
    /// the list (virtual lists rebuild only their window). A key that is
    /// taken out and put back keeps its nodes (a move).
    pub fn splice_list(&mut self, path: &str, index: usize, remove: usize, rows: Vec<Row>) -> Vec<(NodeId, Error)> {
        let mut errors = Vec::new();
        for row in &rows {
            for (name, value) in &row.fields {
                errors.extend(self.set_data(&format!("{path}.{}.{name}", row.key), value.clone()));
            }
        }
        self.note_fields(path, &rows);
        let added: Vec<String> = rows.into_iter().map(|r| r.key).collect();
        let keys = self.data.lists.entry(path.to_string()).or_default();
        let index = index.min(keys.len());
        let end = index.saturating_add(remove).min(keys.len());
        let removed: Vec<String> = keys.splice(index..end, added.iter().cloned()).collect();
        let gone: Vec<&String> = removed.iter().filter(|k| !added.contains(k)).collect();
        if let Some(names) = self.data.list_fields.get(path) {
            for k in &gone {
                for n in names {
                    self.data.values.remove(&format!("{path}.{k}.{n}"));
                }
            }
        }
        self.splice_repeats(path, index, &gone, &added);
        errors
    }

    /// Move a row of a list from `from` to `to` (`to` counts after the
    /// row was taken out, like `Vec::remove` and `Vec::insert`). Its nodes
    /// move; no other row is touched.
    pub fn move_list_row(&mut self, path: &str, from: usize, to: usize) {
        let Some(keys) = self.data.lists.get_mut(path) else { return };
        if from >= keys.len() {
            return;
        }
        let k = keys.remove(from);
        let to = to.min(keys.len());
        keys.insert(to, k.clone());
        self.splice_repeats(path, to, &[], &[k]);
    }

    /// Remember the field names of a list's rows.
    fn note_fields(&mut self, path: &str, rows: &[Row]) {
        let names = self.data.list_fields.entry(path.to_string()).or_default();
        let mut last: Option<&Row> = None;
        for row in rows {
            let same = last.is_some_and(|l| l.fields.len() == row.fields.len() && l.fields.iter().zip(&row.fields).all(|(a, b)| a.0 == b.0));
            if !same {
                for (n, _) in &row.fields {
                    if !names.contains(n) {
                        names.push(n.clone());
                    }
                }
            }
            last = Some(row);
        }
    }

    /// Follow a splice in every repeat of a list: destroy the nodes of
    /// `gone` rows, and build (or move) the rows `added` at `index`.
    fn splice_repeats(&mut self, path: &str, index: usize, gone: &[&String], added: &[String]) {
        let Some(mut repeats) = self.data.repeats.remove(path) else { return };
        repeats.retain(|r| self.ctx.node(r.node).is_some());
        let mut windowed = false;
        for r in &mut repeats {
            if r.window.is_some() {
                windowed = true; // a virtual list rebuilds its window below
                continue;
            }
            for k in gone {
                // (with its exit motion, see `Ui::remove`)
                for n in r.rows.remove(*k).unwrap_or_default() {
                    let _ = self.remove(n);
                }
            }
            // the first node of the row after the new ones, and its place
            let keys = self.data.lists.get(path).map(Vec::as_slice).unwrap_or(&[]);
            let next = keys.get(index + added.len()).and_then(|k| r.rows.get(k)).and_then(|n| n.first().copied());
            let children = self.ctx.node(r.node).map_or(&[][..], |n| &n.children[..]);
            let per_row = r.rows.values().next().map_or(1, Vec::len).max(1);
            let mut at = match next {
                // rows have the same number of nodes, so the guess is
                // nearly always right; else look for it
                Some(n) if children.get(index * per_row) == Some(&n) => index * per_row,
                Some(n) => children.iter().position(|&c| c == n).unwrap_or(children.len()),
                None => children.len(),
            };
            for k in added {
                let nodes = match r.rows.get(k) {
                    Some(nodes) => nodes.clone(),
                    None => {
                        let mut errs = Vec::new();
                        let nodes = self.instantiate(&r.template, &format!("{path}.{k}"), &mut errs);
                        for e in errs {
                            self.frame.warn(format!("repeat {path}: {}:{}: {}", e.pos.line, e.pos.col, e.message));
                        }
                        r.rows.insert(k.clone(), nodes.clone());
                        nodes
                    }
                };
                for n in nodes {
                    // a node that moves forward leaves a gap before its new place
                    let before = self.ctx.node(r.node).and_then(|p| p.children.iter().position(|&c| c == n)).is_some_and(|i| i < at);
                    if before {
                        at -= 1;
                    }
                    let _ = self.ctx.insert_child(r.node, at, n);
                    at += 1;
                }
            }
        }
        self.data.repeats.insert(path.to_string(), repeats);
        if windowed {
            self.sync_repeats(path);
        }
    }

    /// Row keys of a list, in order.
    pub fn list_keys(&self, path: &str) -> &[String] {
        self.data.lists.get(path).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub(crate) fn add_repeat(&mut self, node: NodeId, path: &str, template: Arc<Template>) {
        self.data.repeats.entry(path.to_string()).or_default().push(Repeat { node, template, rows: HashMap::new(), window: None });
        self.sync_repeats(path);
    }

    /// Build the template once for the row whose data lives under `scope`.
    pub(crate) fn instantiate(&mut self, template: &Template, scope: &str, errors: &mut Vec<Diagnostic>) -> Vec<NodeId> {
        let doc = template.doc.clone();
        let previous = self.data.scope.replace(scope.to_string());
        let outer = self.sandbox.enter_rows(template.sandbox);
        let mut created = Vec::new();
        let roots: Vec<NodeId> = template.children.iter().filter_map(|&c| self.build_element(&doc, c, errors, &mut created)).collect();
        self.sandbox.building = outer;
        self.data.scope = previous;
        roots
    }

    // ---- templates for widgets (a tree-view's rows) ------------------------

    /// Make `ty` a template type: markup keeps the children of such an
    /// element as a template instead of building them, like the children
    /// of `<repeat>`. A widget builds them later, once per row it shows,
    /// with [`Ui::instantiate_template`].
    pub fn add_template_type(&mut self, ty: rf_core::TypeId) {
        if !self.data.template_types.contains(&ty) {
            self.data.template_types.push(ty);
        }
    }

    pub(crate) fn add_template(&mut self, node: NodeId, template: Arc<Template>) {
        let ctx = &self.ctx;
        self.data.templates.retain(|n, _| ctx.node(*n).is_some());
        self.data.templates.insert(node, template);
    }

    /// Does `node` (of a template type) hold a template from markup?
    pub fn has_template(&self, node: NodeId) -> bool {
        self.data.templates.contains_key(&node)
    }

    /// Build the template kept by `node` once. `{item.x}` inside it is
    /// bound to the data path `<scope>.x`: show another row in the same
    /// nodes with `set_data("<scope>.x", ...)`. Returns the new nodes
    /// (not attached to a parent). Problems become warnings.
    pub fn instantiate_template(&mut self, node: NodeId, scope: &str) -> Vec<NodeId> {
        let Some(template) = self.data.templates.get(&node).cloned() else { return Vec::new() };
        if !valid_path(scope) {
            self.frame.warn(format!("template scope '{scope}' is not a data path"));
            return Vec::new();
        }
        let mut errs = Vec::new();
        let nodes = self.instantiate(&template, scope, &mut errs);
        for e in errs {
            self.frame.warn(format!("template: {}:{}: {}", e.pos.line, e.pos.col, e.message));
        }
        nodes
    }

    /// The data bindings of the nodes in `nodes`: (node, property, path).
    pub(crate) fn data_bindings_of<V>(&self, nodes: &HashMap<NodeId, V>) -> Vec<(NodeId, Atom, String)> {
        let mut out = Vec::new();
        for (path, list) in &self.data.bindings {
            out.extend(list.iter().filter(|(n, _)| nodes.contains_key(n)).map(|&(n, a)| (n, a, path.clone())));
        }
        out
    }

    /// The bindings whose data path is below `scope`: (the rest of the
    /// path, node, property). For widgets that write edits back.
    pub fn bindings_under(&self, scope: &str) -> Vec<(String, NodeId, Atom)> {
        let mut out = Vec::new();
        for (path, list) in &self.data.bindings {
            if let Some(rest) = path.strip_prefix(scope).and_then(|r| r.strip_prefix('.')) {
                out.extend(list.iter().filter(|(n, _)| self.ctx.node(*n).is_some()).map(|&(n, a)| (rest.to_string(), n, a)));
            }
        }
        out
    }

    fn sync_repeats(&mut self, path: &str) {
        let Some(mut repeats) = self.data.repeats.remove(path) else { return };
        let all: &[String] = self.data.lists.get(path).map(|v| v.as_slice()).unwrap_or(&[]);
        let count = all.len();
        repeats.retain(|r| self.ctx.node(r.node).is_some());
        for r in &mut repeats {
            let row_height = match self.ctx.get(r.node, atoms::ROW_HEIGHT) {
                Ok(v) => v.as_f32().unwrap_or(0.0),
                Err(_) => 0.0,
            };
            // a virtual list builds only its window; it is as tall as all rows
            let (first, last) = match (row_height > 0.0, r.window) {
                (true, Some((a, b))) => (a.min(count), b.min(count)),
                (true, None) => (0, count.min(64)),
                (false, _) => (0, count),
            };
            // only the window's keys (all of them for normal lists)
            let keys: Vec<String> = self.data.lists.get(path).map(|v| v[first..last].to_vec()).unwrap_or_default();
            if row_height > 0.0 {
                let _ = self.ctx.set(r.node, atoms::HEIGHT, count as f32 * row_height);
                let _ = self.ctx.set(r.node, atoms::FLEX_SHRINK, 0.0);
                r.window = Some((first, last));
            }
            // remove rows that are gone (or outside the window)
            let wanted: HashSet<&String> = keys.iter().collect();
            let gone: Vec<String> = r.rows.keys().filter(|k| !wanted.contains(k)).cloned().collect();
            for k in gone {
                // (with its exit motion, see `Ui::remove`; not the rows a virtual list leaves out)
                for n in r.rows.remove(&k).unwrap_or_default() {
                    let _ = if row_height > 0.0 { self.ctx.destroy(n) } else { self.remove(n) };
                }
            }
            // build new rows
            for k in keys.iter() {
                if !r.rows.contains_key(k) {
                    let mut errs = Vec::new();
                    let nodes = self.instantiate(&r.template, &format!("{path}.{k}"), &mut errs);
                    for e in errs {
                        self.frame.warn(format!("repeat {path}: {}:{}: {}", e.pos.line, e.pos.col, e.message));
                    }
                    r.rows.insert(k.clone(), nodes);
                }
            }
            if row_height > 0.0 {
                // rows sit at their index, whatever is built above them
                for (i, k) in keys.iter().enumerate() {
                    let top = (first + i) as f32 * row_height;
                    for &n in &r.rows[k] {
                        let _ = self.ctx.set(n, atoms::POSITION, "absolute");
                        let _ = self.ctx.set(n, atoms::TOP, top);
                        let _ = self.ctx.set(n, atoms::LEFT, 0.0);
                        let _ = self.ctx.set(n, atoms::RIGHT, 0.0);
                        let _ = self.ctx.set(n, atoms::HEIGHT, row_height);
                    }
                }
            }
            // order children by key order (append moves a node to the end)
            let want: Vec<NodeId> = keys.iter().flat_map(|k| r.rows[k].iter().copied()).collect();
            let have = self.ctx.node(r.node).map(|n| n.children.clone()).unwrap_or_default();
            // (rows that leave keep their place among the others)
            let want = self.order_with_leaving(&have, want);
            if have != want {
                for n in want {
                    let _ = self.ctx.append_child(r.node, n);
                }
            }
        }
        self.data.repeats.insert(path.to_string(), repeats);
    }

    /// After layout: move each virtual list's window to what its scroll
    /// container shows. Returns true if rows were built or removed.
    pub(crate) fn sync_virtual(&mut self) -> bool {
        let mut changed_paths = Vec::new();
        for (path, repeats) in &mut self.data.repeats {
            for r in repeats.iter_mut() {
                let Some((first, last)) = r.window else { continue };
                let row_height = self.ctx.get(r.node, atoms::ROW_HEIGHT).ok().and_then(|v| v.as_f32()).unwrap_or(0.0);
                let Some(rl) = self.frame.layout(r.node) else { continue };
                if row_height <= 0.0 {
                    continue;
                }
                // nearest scroll container above the list
                let mut cur = self.ctx.node(r.node).and_then(|n| n.parent);
                let mut view = None;
                while let Some(c) = cur {
                    if let Some(l) = self.frame.layout(c)
                        && l.style.layout.overflow == rf_layout::Overflow::Scroll
                    {
                        // (past an edge while a rubber band is pulled)
                        let sy = self.input.scroll.get(&c).map_or(0.0, |s| s.1.max(0.0));
                        view = Some((l.rect.y + sy, l.rect.height));
                        break;
                    }
                    cur = self.ctx.node(c).and_then(|n| n.parent);
                }
                // no scroll container: the window is the whole viewport height
                let (view_top, view_h) = view.unwrap_or((0.0, self.viewport.1));
                let top = (view_top - rl.rect.y).max(0.0);
                let count = self.data.lists.get(path).map_or(0, |k| k.len());
                let a = ((top / row_height) as usize).saturating_sub(OVERSCAN).min(count);
                let b = (((top + view_h) / row_height).ceil() as usize + OVERSCAN).min(count);
                if (a, b) != (first, last) {
                    r.window = Some((a, b));
                    changed_paths.push(path.clone());
                }
            }
        }
        changed_paths.sort();
        changed_paths.dedup();
        for p in &changed_paths {
            self.sync_repeats(p);
        }
        !changed_paths.is_empty()
    }

    /// A sender for data changes from other threads (see [`DataSender`]).
    pub fn data_sender(&self) -> DataSender {
        DataSender { queue: self.data.queue.clone() }
    }

    /// Apply data sent from other threads. Called by `update`.
    /// True when no data change from another thread waits for the next update.
    pub(crate) fn data_queue_is_empty(&self) -> bool {
        self.data.queue.lock().unwrap().is_empty()
    }

    pub(crate) fn apply_sent_data(&mut self) {
        let ops = std::mem::take(&mut *self.data.queue.lock().unwrap());
        for op in ops {
            let errors = match op {
                DataOp::Set(p, v) => self.set_data(&p, v),
                DataOp::List(p, rows) => self.set_list(&p, rows),
            };
            for (n, e) in errors {
                self.frame.warn(format!("data from another thread: node {n:?}: {e}"));
            }
        }
    }

    /// Number of live bindings (for tests and the inspector).
    pub fn binding_count(&self) -> usize {
        self.data.bindings.values().map(|l| l.iter().filter(|(n, _)| self.ctx.node(*n).is_some()).count()).sum()
    }
}
