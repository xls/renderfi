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
    /// The tag of the element the `<repeat>` or `<show>` is in (through
    /// other repeats and shows), or `anonymous-text` when it is in a line
    /// of text of a block: with the HTML preset, rows built in a text (a
    /// `p`, a `span`, a line) are pieces of that text.
    pub host: Option<String>,
    /// The rows around the `<repeat>` (what `item$1`, `item$2` stand for
    /// in its rows), when a component put such names into a document
    /// ([`DataStore::outer_items`]): the scope of the place it was made in.
    pub outer: Option<String>,
}

/// A template keeps a small document of its own when that lets go of this
/// many nodes of the document it came from, or more.
const TEMPLATE_SAVES: usize = 256;

impl Template {
    /// The template of the nodes `children` of `doc`. It lives as long as
    /// its `<repeat>` or `<show>`, so it does not hold on to a big
    /// document: it gets a document with only its own nodes
    /// (`Document::subtrees`). A document with source positions is kept
    /// whole: the tools show its nodes by their place in it.
    /// A template inside a template (a `<show>` in the rows of a list)
    /// shares the document of the outer one, which lives as long as the
    /// rows do. The small documents are kept in `parts`: the same markup
    /// built again (the next row of a list) copies nothing.
    /// `host`: see [`Template::host`] ([`Ui::template_host`]).
    pub fn new(parts: &mut TemplateParts, doc: &Arc<Document>, children: Vec<usize>, sandbox: Option<NodeId>, host: Option<String>) -> Template {
        if doc.spans.is_none() && !doc.part && doc.nodes.len() >= TEMPLATE_SAVES {
            return match parts.of(doc, &children) {
                Some((small, tops)) => Template { doc: small, children: tops, sandbox, host, outer: None },
                None => Template { doc: doc.clone(), children, sandbox, host, outer: None },
            };
        }
        Template { doc: doc.clone(), children, sandbox, host, outer: None }
    }
}

/// The small documents of templates ([`Template::new`]), by the document
/// they were cut from and the nodes they hold.
#[derive(Default)]
pub(crate) struct TemplateParts {
    /// (address of the document, first node) -> the parts cut from there
    made: rf_util::FastMap<(usize, usize), Vec<TemplatePart>>,
    count: usize,
    /// `made` is looked through for parts nobody uses when it holds this many.
    room: usize,
}

struct TemplatePart {
    /// The document it was cut from (while this lives, no other document
    /// has its address).
    from: std::sync::Weak<Document>,
    children: Vec<usize>,
    /// The small document and the places of `children` in it. None: the
    /// template keeps the whole document (the part would save too little).
    small: Option<(Arc<Document>, Vec<usize>)>,
}

impl TemplateParts {
    fn of(&mut self, doc: &Arc<Document>, children: &[usize]) -> Option<(Arc<Document>, Vec<usize>)> {
        let key = (Arc::as_ptr(doc) as usize, children.first().copied().unwrap_or(usize::MAX));
        if let Some(p) = self.made.get(&key).and_then(|list| list.iter().find(|p| p.children == children && p.from.upgrade().is_some_and(|d| Arc::ptr_eq(&d, doc)))) {
            return p.small.clone();
        }
        // (the parts of documents that are gone, and the ones no template
        // holds: dropped when the map has doubled)
        if self.count >= self.room {
            self.made.retain(|_, list| {
                list.retain(|p| p.from.strong_count() > 0 && p.small.as_ref().is_none_or(|s| Arc::strong_count(&s.0) > 1));
                !list.is_empty()
            });
            self.count = self.made.values().map(Vec::len).sum();
            self.room = (self.count * 2).max(64);
        }
        let (small, tops) = doc.subtrees(children);
        let small = (small.nodes.len() + TEMPLATE_SAVES <= doc.nodes.len() && small.nodes.len() * 2 <= doc.nodes.len()).then(|| (Arc::new(small), tops));
        self.made.entry(key).or_default().push(TemplatePart { from: Arc::downgrade(doc), children: children.to_vec(), small: small.clone() });
        self.count += 1;
        small
    }
}

pub(crate) struct Repeat {
    pub node: NodeId,
    pub template: Arc<Template>,
    /// row key -> the nodes built for that row (in the tree)
    pub rows: HashMap<String, Vec<NodeId>>,
    /// A virtual list: its window, measures and kept rows (virtual_list.rs).
    pub virt: Option<Box<crate::virtual_list::Virt>>,
}

/// One change of a list, as `splice_list` and `move_list_row` made it.
#[derive(Clone, Debug)]
pub(crate) enum ListChange {
    /// At `index`, `removed` rows were taken out (`gone`: the keys that
    /// left the list; a key taken out and put back is a move) and `added`
    /// put in.
    Splice { index: usize, removed: usize, gone: Vec<String>, added: Vec<String> },
    /// A row moved (`to` counts after it was taken out).
    Move { from: usize, to: usize, key: String },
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
    /// list path -> repeats showing it
    pub(crate) repeats: HashMap<String, Vec<Repeat>>,
    /// While building a row: what `item` stands for. With rows around it
    /// that a component's names read (`outer_items`), they follow after a
    /// `|` each, the nearest first: `item$1` is the second.
    scope: Option<String>,
    /// A document has `item$1` names (a component with no node put the
    /// expression of a caller inside a `<repeat>` of its template): the
    /// templates of repeats keep the rows around them from now on.
    pub(crate) outer_items: bool,
    /// While building a row: the host of its template (see
    /// [`Template::host`]), for the templates inside it.
    pub(crate) row_host: Option<String>,
    /// Node types whose markup children are kept as a template
    /// (`Ui::add_template_type`). Empty for most UIs.
    pub(crate) template_types: Vec<rf_core::TypeId>,
    /// Template node -> its children as parsed markup.
    templates: HashMap<NodeId, Arc<Template>>,
    /// `<show>` nodes of markup: their children as a template.
    shows: rf_util::FastMap<NodeId, Show>,
    /// The small documents of the templates.
    pub(crate) parts: TemplateParts,
    /// `shows` is looked through for nodes that are gone when it holds
    /// this many (`Ui::add_show`).
    shows_room: usize,
    /// A `<show>` of markup whose attributes are being set: it gets its
    /// template when they are done.
    pub(crate) show_in_work: Option<NodeId>,
    /// Markup that was just read is being built (a document, an include
    /// that arrived): see [`Ui::fresh`].
    pub(crate) fresh: u32,
    /// Some repeat was virtual once: `sync_virtual` has work.
    pub(crate) has_virtual: bool,
    /// Updates in a row that `sync_virtual` asked for (a limit against loops).
    pub(crate) virtual_passes: u8,
}

/// A `<show>` of markup: its children are built while `when` is true.
struct Show {
    template: Arc<Template>,
    /// What `item` stands for inside it (a show in a row of a repeat).
    scope: Option<String>,
    built: Vec<NodeId>,
}

impl DataStore {
    /// Resolve `item.x` against the row being built, and `item$1.x`
    /// against the row of the repeat around that one. None: `item` used
    /// outside a repeat.
    pub fn scoped(&self, path: &str) -> Option<String> {
        let Some(rest) = path.strip_prefix("item") else { return Some(path.to_string()) };
        let (level, rest) = match rest.as_bytes().first() {
            None | Some(b'.') => (0, rest),
            Some(b'$') => {
                let end = rest.find('.').unwrap_or(rest.len());
                match rest[1..end].parse::<usize>() {
                    Ok(l) => (l, &rest[end..]),
                    Err(_) => return Some(path.to_string()),
                }
            }
            _ => return Some(path.to_string()),
        };
        let row = self.scope.as_ref()?.split('|').nth(level)?;
        Some(format!("{row}{rest}"))
    }

    /// The rows a new template keeps (see [`Template::outer`]).
    pub(crate) fn outer_scope(&self) -> Option<String> {
        if self.outer_items { self.scope.clone() } else { None }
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
        let count = removed.len();
        let gone: Vec<String> = removed.into_iter().filter(|k| !added.contains(k)).collect();
        self.drop_rows(path, list, &gone.iter().collect::<Vec<_>>());
        self.signals.list_changed(list, Some(ListChange::Splice { index, removed: count, gone, added }));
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
            self.signals.list_changed(list, Some(ListChange::Move { from, to, key: k }));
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

    /// Follow the changes of a list (splices and moves, in order) in every
    /// repeat of it. A plain repeat follows one change by itself: it
    /// destroys the nodes of `gone` rows and builds (or moves) the rows put
    /// in; more changes sync it as a whole. A virtual repeat follows them
    /// all in its measures and builds only its window.
    pub(crate) fn follow_list_changes(&mut self, path: &str, changes: &[ListChange]) {
        let Some(mut repeats) = self.data.repeats.remove(path) else { return };
        self.drop_dead_repeats(&mut repeats);
        let mut whole = false;
        for r in &mut repeats {
            if let Some(cfg) = self.virt_config(r.node) {
                self.data.has_virtual = true;
                if r.virt.is_none() {
                    self.unvirtual(r);
                }
                self.virt_follow(path, r, cfg, Some(changes));
                continue;
            }
            if r.virt.is_some() {
                self.unvirtual(r);
            }
            let (index, gone, added): (usize, &[String], &[String]) = match changes {
                [ListChange::Splice { index, gone, added, .. }] => (*index, gone, added),
                [ListChange::Move { to, key, .. }] => (*to, &[], std::slice::from_ref(key)),
                _ => {
                    whole = true;
                    continue;
                }
            };
            for k in gone {
                // (with its exit motion, see `Ui::remove`)
                for n in r.rows.remove(k).unwrap_or_default() {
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
        self.put_repeats(path, repeats);
        if whole {
            self.sync_repeats(path);
        }
    }

    /// Forget the repeats whose node is gone, with the rows a virtual one
    /// kept out of the tree.
    pub(crate) fn drop_dead_repeats(&mut self, repeats: &mut Vec<Repeat>) {
        let mut i = 0;
        while i < repeats.len() {
            if self.ctx.node(repeats[i].node).is_some() {
                i += 1;
                continue;
            }
            let mut r = repeats.swap_remove(i);
            self.unvirtual(&mut r);
        }
    }

    /// A repeat stops being virtual (or goes): the rows it kept out of the
    /// tree are destroyed, and so are its rows, which a plain repeat builds
    /// again in the flow.
    fn unvirtual(&mut self, r: &mut Repeat) {
        let Some(v) = r.virt.take() else { return };
        for n in v.into_kept() {
            let _ = self.ctx.destroy(n);
        }
        for (_, nodes) in r.rows.drain() {
            for n in nodes {
                let _ = self.ctx.destroy(n);
            }
        }
    }

    /// Put the repeats of `path` back (with any that were added meanwhile).
    pub(crate) fn put_repeats(&mut self, path: &str, mut repeats: Vec<Repeat>) {
        if let Some(added) = self.data.repeats.remove(path) {
            repeats.extend(added);
        }
        self.data.repeats.insert(path.to_string(), repeats);
    }

    /// Row keys of a list, in order.
    pub fn list_keys(&self, path: &str) -> &[String] {
        self.signals.list(path).map_or(&[], |l| &l.keys[..])
    }

    pub(crate) fn add_repeat(&mut self, node: NodeId, path: &str, template: Arc<Template>) {
        self.data.repeats.entry(path.to_string()).or_default().push(Repeat { node, template, rows: HashMap::new(), virt: None });
        self.sync_repeats(path);
    }

    /// Build markup that was just read: a document, or an include that
    /// arrived. Each part of it that is not built now (a `<show>` that is
    /// false, the template of a `<repeat>`) is built once and thrown away,
    /// so its mistakes are reported now, and the expressions parsed stay
    /// for when the part is built (`expr::Cache::keep`). A part built
    /// again later, or once per row, is not checked again.
    pub(crate) fn fresh<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.data.fresh += 1;
        let keep = std::mem::replace(&mut self.signals.exprs.keep, true);
        let r = f(self);
        self.signals.exprs.keep = keep;
        self.data.fresh -= 1;
        r
    }

    /// The children of the `<show>` node `node` are a template from now on.
    pub(crate) fn add_show(&mut self, node: NodeId, template: Arc<Template>, errors: &mut Vec<Diagnostic>) {
        // (the shows of nodes that are gone are dropped when the map has
        // doubled: a new show costs the same in a long list as in a short one)
        if self.data.shows.len() >= self.data.shows_room {
            let ctx = &self.ctx;
            self.data.shows.retain(|n, _| ctx.node(*n).is_some());
            self.data.shows_room = (self.data.shows.len() * 2).max(64);
        }
        let scope = self.data.scope.clone();
        self.data.shows.insert(node, Show { template: template.clone(), scope: scope.clone(), built: Vec::new() });
        self.data.show_in_work = None;
        self.sync_show(node);
        if self.data.fresh > 0 && self.data.shows.get(&node).is_some_and(|s| s.built.is_empty()) {
            // not shown now: build it once and throw it away, to report
            // the mistakes in it at load time (once: a show built again
            // later, or one in a row, was checked when its markup loaded)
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
                // (a show with a class or an id is a real element: while
                // true, its display is the one its CSS gives it)
                let real = n.get_set(atoms::CLASS).is_some() || n.get_set(atoms::ID).is_some();
                let shown = if real { rf_core::Value::Null } else { rf_core::Value::from("contents") };
                let _ = self.ctx.set(node, atoms::DISPLAY, if when { shown } else { rf_core::Value::from("none") });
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
        let scope = match &template.outer {
            Some(outer) => format!("{scope}|{outer}"),
            None => scope.to_string(),
        };
        self.instantiate_in(template, Some(scope), errors)
    }

    /// Build the template once. `scope`: what `item` stands for in it.
    fn instantiate_in(&mut self, template: &Template, scope: Option<String>, errors: &mut Vec<Diagnostic>) -> Vec<NodeId> {
        let doc = template.doc.clone();
        let previous = std::mem::replace(&mut self.data.scope, scope);
        let host = std::mem::replace(&mut self.data.row_host, template.host.clone());
        let outer = self.sandbox.enter_rows(template.sandbox);
        let mut created = Vec::new();
        // A `<show>` and a `<repeat>` have no box: their content is built
        // as the content of a box is (loose text becomes text nodes; with
        // the HTML preset text and inline elements flow in lines)
        let roots: Vec<NodeId> = if self.html_preset() && template.host.as_deref().is_some_and(|t| self.html_text_host(t)) {
            // (rows in a text are pieces of it, as the text's own children
            // are: spans, and loose text as anonymous pieces)
            self.html_pieces(&doc, &template.children, errors, &mut created)
        } else if self.html_preset() {
            self.html_nodes(&doc, &template.children, false, errors, &mut created)
        } else {
            let mut roots = Vec::new();
            for &c in &template.children {
                roots.extend(match &doc.nodes[c].kind {
                    rf_markup::NodeKind::Text(t) if t.trim().is_empty() => None,
                    rf_markup::NodeKind::Text(t) => self.text_child(atoms::TEXT, t, &doc, c, errors, &mut created),
                    rf_markup::NodeKind::Element { .. } => self.build_element(&doc, c, errors, &mut created),
                });
            }
            roots
        };
        self.sandbox.building = outer;
        self.data.scope = previous;
        self.data.row_host = host;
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

    /// Where the row markup of the `<repeat>`s of list `path` is: `file:line`
    /// of its first element (`<markup>:line` for markup given as text);
    /// empty when the list has no repeat (causes.rs).
    pub(crate) fn repeat_markup(&self, path: &str) -> String {
        let Some(t) = self.data.repeats.get(path).and_then(|r| r.first()).map(|r| &r.template) else { return String::new() };
        let first = t.children.iter().copied().find(|&i| matches!(t.doc.nodes[i].kind, rf_markup::NodeKind::Element { .. })).or(t.children.first().copied());
        first.map_or(String::new(), |i| format!("{}:{}", t.doc.file_of(i).unwrap_or("<markup>"), t.doc.nodes[i].pos.line))
    }

    pub(crate) fn sync_repeats(&mut self, path: &str) {
        let Some(mut repeats) = self.data.repeats.remove(path) else { return };
        self.drop_dead_repeats(&mut repeats);
        for r in &mut repeats {
            if let Some(cfg) = self.virt_config(r.node) {
                // a virtual list builds only its window (virtual_list.rs)
                self.data.has_virtual = true;
                if r.virt.is_none() {
                    self.unvirtual(r);
                }
                self.virt_follow(path, r, cfg, None);
                continue;
            }
            if r.virt.is_some() {
                self.unvirtual(r);
            }
            let keys: Vec<String> = self.list_keys(path).to_vec();
            // remove rows that are gone
            let wanted: HashSet<&String> = keys.iter().collect();
            let gone: Vec<String> = r.rows.keys().filter(|k| !wanted.contains(k)).cloned().collect();
            for k in gone {
                // (with its exit motion, see `Ui::remove`)
                for n in r.rows.remove(&k).unwrap_or_default() {
                    let _ = self.remove(n);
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
            // order children by key order (append moves a node to the end)
            let want: Vec<NodeId> = keys.iter().flat_map(|k| r.rows[k].iter().copied()).collect();
            let have = self.ctx.node(r.node).map(|n| n.children.clone()).unwrap_or_default();
            // (rows that leave keep their place among the others)
            let want = self.order_with_leaving(&have, want);
            if have != want {
                // Only the nodes that are not in their place move: a list
                // set again with one more row at its end (the way a web
                // app sets its state) puts in that row and touches no
                // other. A node that moves is styled again with all below
                // it, so moving every row would style the whole list.
                // (Children that are no rows and come first, a `::before`
                // node, stay first.)
                let rows: HashSet<NodeId> = want.iter().copied().collect();
                let first = have.iter().take_while(|n| !rows.contains(n)).count();
                for (i, n) in want.into_iter().enumerate() {
                    let at = first + i;
                    if self.ctx.node(r.node).is_some_and(|p| p.children.get(at) != Some(&n)) {
                        let _ = self.ctx.insert_child(r.node, at, n);
                    }
                }
            }
        }
        self.put_repeats(path, repeats);
    }

}
