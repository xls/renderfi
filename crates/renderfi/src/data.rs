//! Reactive data bindings (fine grained).
//!
//! Markup can bind a property to a data path: `<text text={scene.selected}/>`.
//! `Ui::set_data("scene.selected", "Cube")` writes the signal of that path
//! (signals.rs), and the flush sets exactly the bound properties. Nothing is
//! diffed or rebuilt: the tree is retained, so a change goes straight to the
//! properties that use it.
//!
//! Paths are dotted names (`a.b.c`).
//!
//! Lists: `<repeat each={scene.objects}>` builds its children once per row.
//! Inside, `{item.name}` means `scene.objects.<row key>.name`, an ordinary
//! signal path. `Ui::set_list` writes the rows' fields as signals, and the
//! flush syncs every repeat by key: new rows are built, removed rows
//! destroyed, moved rows moved. Nodes of kept rows are never rebuilt.

use crate::signals::Sid;
use crate::{Diagnostic, NodeId, Ui, Value, atoms};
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

#[derive(Default)]
pub(crate) struct DataStore {
    /// list path -> repeats showing it
    repeats: HashMap<String, Vec<Repeat>>,
    /// While building a row: what `item` stands for.
    scope: Option<String>,
    /// Node types whose markup children are kept as a template
    /// (`Ui::add_template_type`). Empty for most UIs.
    pub(crate) template_types: Vec<rf_core::TypeId>,
    /// Template node -> its children as parsed markup.
    templates: HashMap<NodeId, Arc<Template>>,
    /// `<show>` nodes of markup: their children as a template.
    shows: rf_util::FastMap<NodeId, Show>,
    /// A `<show>` of markup whose attributes are being set: it gets its
    /// template when they are done.
    pub(crate) show_in_work: Option<NodeId>,
}

/// A `<show>` of markup: its children are built while `when` is true.
struct Show {
    template: Arc<Template>,
    /// What `item` stands for inside it (a show in a row of a repeat).
    scope: Option<String>,
    built: Vec<NodeId>,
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

    /// The row that is being built: what `item` stands for.
    pub(crate) fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }
    pub(crate) fn scope_take(&mut self) -> Option<String> {
        self.scope.take()
    }
    pub(crate) fn scope_replace(&mut self, scope: &str) -> Option<String> {
        self.scope.replace(scope.to_string())
    }
    pub(crate) fn scope_set(&mut self, scope: Option<String>) {
        self.scope = scope;
    }
}

pub(crate) use crate::signals::valid_path;

impl Ui {
    /// Write the fields of rows as signals `<path>.<key>.<field>`, owned
    /// by the list `list`.
    fn write_rows(&mut self, path: &str, list: Sid, rows: &[Row]) {
        let mut name = String::with_capacity(path.len() + 32);
        for row in rows {
            if !valid_path(&row.key) || row.key.contains('.') {
                self.frame.warn(format!("list {path}: the row key '{}' is not a name (letters, digits, '_' and '-'): its fields are '{path}.<key>.<field>' signals, and no expression or set_data can name these", row.key));
            }
            for (field, value) in &row.fields {
                name.clear();
                name.push_str(path);
                name.push('.');
                name.push_str(&row.key);
                name.push('.');
                name.push_str(field);
                let s = self.signals.intern(&name);
                self.signals.set_owner(s, list);
                self.signals.write(s, value.clone());
            }
        }
        self.note_fields(list, rows);
    }

    /// The list signal of `path`. None (with a warning): not a path.
    fn list_signal(&mut self, path: &str) -> Option<Sid> {
        match self.writable(path) {
            Ok(s) => Some(s),
            Err(why) => {
                self.frame.warn(why);
                None
            }
        }
    }

    /// Forget the signals of the rows `gone` of a list.
    fn drop_rows(&mut self, path: &str, list: Sid, gone: &[&String]) {
        let fields = self.signals.list_mut(list).fields.clone();
        for k in gone {
            for f in &fields {
                self.drop_signal(&format!("{path}.{k}.{f}"));
            }
        }
    }

    /// Replace a list. Every `<repeat each={path}>` follows at the next
    /// flush: rows are matched by key, so kept rows keep their nodes (and
    /// their state). The fields of a row are signals of their own:
    /// `<path>.<key>.<field>`.
    pub fn set_list(&mut self, path: &str, rows: Vec<Row>) {
        let Some(list) = self.list_signal(path) else { return };
        self.write_rows(path, list, &rows);
        let keys: Vec<String> = rows.into_iter().map(|r| r.key).collect();
        let old = std::mem::take(&mut self.signals.list_mut(list).keys);
        if old == keys {
            self.signals.list_mut(list).keys = old;
            return; // the same rows in the same order: only fields changed
        }
        // forget the signals of removed rows
        let new: HashSet<&String> = keys.iter().collect();
        let gone: Vec<&String> = old.iter().filter(|k| !new.contains(k)).collect();
        if !gone.is_empty() {
            self.drop_rows(path, list, &gone);
        }
        self.signals.list_mut(list).keys = keys;
        self.signals.list_changed(list, None);
    }

    /// Change a list in place: take out `remove` rows at `index` and put
    /// `rows` there. Only those rows are built or destroyed; the nodes of
    /// the other rows are not touched, so a change costs what changed, not
    /// the length of the list (virtual lists rebuild only their window). A
    /// key that is taken out and put back keeps its nodes (a move).
    pub fn splice_list(&mut self, path: &str, index: usize, remove: usize, rows: Vec<Row>) {
        let Some(list) = self.list_signal(path) else { return };
        self.write_rows(path, list, &rows);
        let added: Vec<String> = rows.into_iter().map(|r| r.key).collect();
        let keys = &mut self.signals.list_mut(list).keys;
        let index = index.min(keys.len());
        let end = index.saturating_add(remove).min(keys.len());
        let removed: Vec<String> = keys.splice(index..end, added.iter().cloned()).collect();
        if removed.is_empty() && added.is_empty() {
            return;
        }
        let gone: Vec<String> = removed.into_iter().filter(|k| !added.contains(k)).collect();
        self.drop_rows(path, list, &gone.iter().collect::<Vec<_>>());
        self.signals.list_changed(list, Some((index, gone, added)));
    }

    /// Move a row of a list from `from` to `to` (`to` counts after the
    /// row was taken out, like `Vec::remove` and `Vec::insert`). Its nodes
    /// move; no other row is touched.
    pub fn move_list_row(&mut self, path: &str, from: usize, to: usize) {
        let Some(list) = self.signals.find(path).filter(|&s| self.signals.sig(s).list.is_some()) else { return };
        let keys = &mut self.signals.list_mut(list).keys;
        if from >= keys.len() {
            return;
        }
        let k = keys.remove(from);
        let to = to.min(keys.len());
        keys.insert(to, k.clone());
        if from != to {
            self.signals.list_changed(list, Some((to, Vec::new(), vec![k])));
        }
    }

    /// Set fields of the row `key` of a list. The other fields and the
    /// other rows are not touched. A key the list does not have does nothing.
    pub fn patch_row(&mut self, path: &str, key: &str, fields: Vec<(String, Value)>) {
        let Some(list) = self.signals.find(path).filter(|&s| self.signals.sig(s).list.as_ref().is_some_and(|l| l.keys.iter().any(|k| k == key))) else { return };
        self.write_rows(path, list, &[Row { key: key.to_string(), fields }]);
    }

    /// Remember the field names of a list's rows.
    fn note_fields(&mut self, list: Sid, rows: &[Row]) {
        let names = &mut self.signals.list_mut(list).fields;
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
    pub(crate) fn splice_repeats(&mut self, path: &str, index: usize, gone: &[&String], added: &[String]) {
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
            let keys = self.signals.list(path).map_or(&[][..], |l| &l.keys[..]);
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
        self.signals.list(path).map_or(&[], |l| &l.keys[..])
    }

    pub(crate) fn add_repeat(&mut self, node: NodeId, path: &str, template: Arc<Template>) {
        self.data.repeats.entry(path.to_string()).or_default().push(Repeat { node, template, rows: HashMap::new(), window: None });
        self.sync_repeats(path);
    }

    /// The children of the `<show>` node `node` are a template from now on.
    pub(crate) fn add_show(&mut self, node: NodeId, template: Arc<Template>, errors: &mut Vec<Diagnostic>) {
        let ctx = &self.ctx;
        self.data.shows.retain(|n, _| ctx.node(*n).is_some());
        let scope = self.data.scope.clone();
        self.data.shows.insert(node, Show { template: template.clone(), scope: scope.clone(), built: Vec::new() });
        self.data.show_in_work = None;
        self.sync_show(node);
        if self.data.shows.get(&node).is_some_and(|s| s.built.is_empty()) {
            // not shown now: build it once and throw it away, to report
            // the mistakes in it at load time
            let mut check = Vec::new();
            for n in self.instantiate_in(&template, scope, &mut check) {
                let _ = self.ctx.destroy(n);
            }
            errors.extend(check);
        }
    }

    /// A `<show>`: build its children when `when` became true, remove
    /// them when it became false. A show that has no template (made in
    /// code, or inside a component template) hides its children instead.
    pub(crate) fn sync_show(&mut self, node: NodeId) {
        let Some(n) = self.ctx.node(node) else { return };
        if self.data.show_in_work == Some(node) {
            return;
        }
        let when = self.ctx.get(node, atoms::WHEN).is_ok_and(|v| crate::expr::truthy(&v));
        let Some(show) = self.data.shows.get_mut(&node) else {
            // (only <show> nodes have the property)
            if n.ty == self.ctx.registry().find(atoms::SHOW).unwrap_or(rf_core::TypeId(u32::MAX)) || self.is_type(node, atoms::SHOW) {
                let _ = self.ctx.set(node, atoms::DISPLAY, if when { "contents" } else { "none" });
            }
            return;
        };
        if when == !show.built.is_empty() {
            return;
        }
        if !when {
            // (with their exit motion, see `Ui::remove`)
            for n in std::mem::take(&mut show.built) {
                let _ = self.remove(n);
            }
            return;
        }
        let (template, scope) = (show.template.clone(), show.scope.clone());
        let mut errs = Vec::new();
        let nodes = self.instantiate_in(&template, scope, &mut errs);
        for e in errs {
            self.frame.warn(format!("show: {}:{}: {}", e.pos.line, e.pos.col, e.message));
        }
        for &n in &nodes {
            let _ = self.ctx.append_child(node, n);
        }
        if let Some(show) = self.data.shows.get_mut(&node) {
            show.built = nodes;
        }
    }

    /// Build the template once for the row whose data lives under `scope`.
    pub(crate) fn instantiate(&mut self, template: &Template, scope: &str, errors: &mut Vec<Diagnostic>) -> Vec<NodeId> {
        self.instantiate_in(template, Some(scope.to_string()), errors)
    }

    /// Build the template once. `scope`: what `item` stands for in it.
    fn instantiate_in(&mut self, template: &Template, scope: Option<String>, errors: &mut Vec<Diagnostic>) -> Vec<NodeId> {
        let doc = template.doc.clone();
        let previous = std::mem::replace(&mut self.data.scope, scope);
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

    pub(crate) fn sync_repeats(&mut self, path: &str) {
        let Some(mut repeats) = self.data.repeats.remove(path) else { return };
        let count = self.list_keys(path).len();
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
            let keys: Vec<String> = self.list_keys(path)[first..last].to_vec();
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
                let count = self.signals.list(path).map_or(0, |l| l.keys.len());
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

}
