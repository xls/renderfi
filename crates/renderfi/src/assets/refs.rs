//! References between files: `<include src>`, `<link rel="stylesheet">` and
//! CSS `@import`.
//!
//! - A local include is put together with the markup before building: its
//!   nodes take the place of the `<include>` element. An include that has
//!   to wait (a URL) stays an `include` node; its content is built into it
//!   when the file arrives.
//! - A stylesheet slot made of files is a [`SheetSource`]: its top-level
//!   sheets with their imports. It is put together again whenever a part
//!   arrives or a watched file changes. Imported rules come before the
//!   rules of the sheet that imports them, and later sheets win.

use super::{AssetEvent, Got, Use, Waiter, at, is_url, resolve};
use crate::open_component::{Act, Arg, Bound, Env, Names, OpenDef, const_arg, constant, is_path, join_attr, literal, map_name, place, rewrite as open_rewrite, rewrite_binding, rewrite_text, value_attr};
use crate::{NodeId, Ui, Value, atoms};
use rf_markup::{Attr, AttrValue, Document, MarkupNode, NodeKind, Stylesheet};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// A stylesheet slot put together from files.
#[derive(Default)]
pub(crate) struct SheetSource {
    /// Where relative hrefs of the top-level sheets point from (None: the root).
    referrer: Option<String>,
    /// The top-level sheets, in order: `<style>` blocks and `<link>`s of a
    /// markup file, or one import of the file given to `set_stylesheet_file`.
    sheets: Vec<Stylesheet>,
    /// Gets the `on-load` / `on-error` actions of `<link>`s.
    owner: Option<NodeId>,
    /// Files from async sources: path -> text or error.
    fetched: HashMap<String, Result<Arc<str>, String>>,
    /// Requested files not here yet.
    pub(crate) waiting: HashSet<String>,
    /// Paths whose load was reported (events, actions) already.
    reported: HashSet<String>,
    /// The sandboxed document these sheets belong to (its container) and
    /// its style scope (sandbox.rs).
    doc: Option<(NodeId, u32)>,
    /// Files whose bytes were counted for the document's CSS limit, and
    /// the ones that went over it.
    charged: HashSet<String>,
    over: HashSet<String>,
}

/// Includes nest at most this deep in any markup (a file that includes a
/// file...): a server that answers every include with a new one must not
/// keep the app loading for ever.
const MAX_INCLUDE_DEPTH: usize = 32;

/// What a sync include produced, for `on-load` / `on-error` after building.
pub(crate) struct IncludeNote {
    name: String,
    path: String,
    error: Option<String>,
}

/// Copies a document into a new one, putting local includes in place.
struct Expander<'a> {
    ui: &'a mut Ui,
    out: Document,
    /// Sheets of included files, before the including file's own.
    included_sheets: Vec<Stylesheet>,
    /// Local files read (for watching).
    files: Vec<String>,
    chain: Vec<String>,
    notes: Vec<IncludeNote>,
    /// The sandboxed document being built, if any.
    doc: Option<NodeId>,
    /// How deep the node being copied is (included files add up).
    depth: usize,
    /// The file of the document itself.
    top: Option<String>,
    /// The components whose templates are being copied (their names).
    stack: Vec<String>,
    /// `<repeat>`s of the output around the node being copied.
    repeats: usize,
    /// `<show>`s and `<repeat>`s of the output around it: what is in one
    /// is built later.
    templates: usize,
    /// The use of a component the node being copied belongs to
    /// (`MarkupNode::site`); 0: none.
    site: u32,
    /// Uses of documents that were put together before, in the output.
    site_map: HashMap<(usize, u32), u32>,
    /// The node copied next is the child of a use: its `slot` attribute
    /// is not copied.
    strip_slot: bool,
    /// Problems of components and their uses: errors of the load.
    errors: Vec<crate::Diagnostic>,
    /// A component was put in place.
    expanded: bool,
    /// A name `item$1` was written: a row further out than the nearest.
    outer: std::cell::Cell<bool>,
    /// The names of components and files in the notes of the uses.
    texts: HashMap<String, Arc<str>>,
}

fn attr_str<'a>(attrs: &'a [Attr], name: &str) -> Option<&'a str> {
    attrs.iter().find(|a| a.name == name).and_then(|a| match &a.value {
        AttrValue::String(s) => Some(s.as_str()),
        _ => None,
    })
}

/// The warning for a `<script>` in a file that `<include>` loads.
const SCRIPT_IN_INCLUDE: &str = "a <script> in an included file is not loaded: put it in the document that includes the file, or inside a <component>";

impl Expander<'_> {
    /// The path a reference in `file` means, checked by the rules of the
    /// markup being built (a sandboxed document has its own).
    fn resolve(&self, file: Option<&str>, href: &str, kind: crate::sandbox::RefKind) -> Result<String, String> {
        match self.doc {
            Some(d) => self.ui.document_resolve(d, file, href, kind),
            None => resolve(file, href),
        }
    }

    fn push(&mut self, kind: NodeKind, pos: rf_markup::Pos, parent: Option<usize>) -> usize {
        let i = self.out.nodes.len();
        self.out.nodes.push(MarkupNode { kind, children: Vec::new(), parent, pos, dynamic: false, edge: 0, site: 0 });
        if let Some(spans) = &mut self.out.spans {
            spans.nodes.push(rf_markup::NodeSpan { first_attr: spans.attrs.len() as u32, ..Default::default() });
        }
        match parent {
            Some(p) => self.out.nodes[p].children.push(i),
            None => self.out.roots.push(i),
        }
        i
    }

    /// `attrs` with the values of `names` resolved against `file` (a URL).
    fn rewrite(&mut self, file: Option<&str>, attrs: &[Attr], names: &[&str]) -> Vec<Attr> {
        let mut out = attrs.to_vec();
        for a in out.iter_mut().filter(|a| names.contains(&a.name.as_str())) {
            if let AttrValue::String(v) = &mut a.value
                && v.trim_start().starts_with('<')
                && self.doc.is_some()
            {
                // SVG text as the value, in a sandboxed document: parsed
                // now under the document's limits, and kept under a name
                match self.ui.document_svg(v) {
                    Ok(name) => *v = name,
                    Err(e) => {
                        self.ui.assets_warn(at(file, a.pos, format!("svg: {e}")));
                        v.clear();
                    }
                }
                continue;
            }
            if let AttrValue::String(v) = &mut a.value
                && !v.trim_start().starts_with('<')
                && !v.is_empty()
                && !super::is_data_url(v)
            {
                match self.resolve(file, v, crate::sandbox::RefKind::Image) {
                    Ok(p) => *v = p,
                    Err(e) => {
                        self.ui.assets_warn(at(file, a.pos, e));
                        v.clear();
                    }
                }
            }
        }
        out
    }

    fn include(&mut self, file: Option<&str>, node: &MarkupNode, attrs: &[Attr], parent: Option<usize>, cx: &mut Cx) {
        let pos = node.pos;
        let note = |name: &str, path: &str, error: Option<String>| {
            attr_str(attrs, name).filter(|n| !n.is_empty()).map(|n| IncludeNote { name: n.to_string(), path: path.to_string(), error })
        };
        let Some(src) = attr_str(attrs, "src").filter(|s| !s.trim().is_empty()) else {
            self.ui.assets_warn(at(file, pos, "<include> needs src=\"file.rfml\""));
            return;
        };
        let path = match self.resolve(file, src, crate::sandbox::RefKind::Include) {
            Ok(p) => p,
            Err(e) => {
                self.ui.assets_warn(at(file, pos, format!("<include>: {e}")));
                self.notes.extend(note("on-error", src, Some(e)));
                return;
            }
        };
        if self.chain.contains(&path) {
            let e = format!("include cycle: {} -> {path}", self.chain.join(" -> "));
            self.ui.assets_warn(at(file, pos, &e));
            self.notes.extend(note("on-error", &path, Some(e)));
            return;
        }
        let too_deep = (self.chain.len() >= MAX_INCLUDE_DEPTH).then(|| format!("includes nest more than {MAX_INCLUDE_DEPTH} deep"));
        if let Some(e) = too_deep.or_else(|| self.ui.document_include(self.chain.len()).err()) {
            self.ui.assets_warn(at(file, pos, format!("<include src=\"{path}\">: {e}")));
            self.notes.extend(note("on-error", &path, Some(e)));
            return;
        }
        if !self.ui.assets.is_sync(&path) {
            // wait for it: keep an include node (built later, assets/mod.rs)
            let attrs = self.rewrite(file, attrs, &["src"]);
            let attrs = attrs.into_iter().map(|mut a| {
                if a.name == "src" {
                    a.value = AttrValue::String(path.clone());
                }
                a
            });
            self.push(NodeKind::Element { tag: "include".into(), attrs: attrs.collect() }, pos, parent);
            return;
        }
        let text = match self.ui.assets.fetch(&path, Waiter::Language(String::new())) {
            Got::Now(b) => String::from_utf8_lossy(&b).into_owned(),
            Got::Later | Got::Err(_) => {
                let e = format!("{path}: not found in the assets");
                self.ui.assets_warn(at(file, pos, format!("<include>: {e}")));
                self.notes.extend(note("on-error", &path, Some(e)));
                return;
            }
        };
        self.files.push(path.clone());
        let mut sub = match self.ui.parse_included(&text, self.depth) {
            Ok(d) => d,
            Err(diags) => {
                for d in &diags {
                    self.ui.assets_warn(at(Some(&path), d.pos, &d.message));
                }
                self.notes.extend(note("on-error", &path, Some(format!("{} markup errors", diags.len()))));
                return;
            }
        };
        // the included file's components are defined, not built
        if let Err(diags) = self.ui.take_components(&mut sub, Some(&path)) {
            for d in &diags {
                self.ui.assets_warn(at(Some(&path), d.pos, &d.message));
            }
        }
        if let Some(s) = sub.scripts.first() {
            self.ui.assets_warn(at(Some(&path), s.tag_pos, SCRIPT_IN_INCLUDE));
        }
        self.chain.push(path.clone());
        self.out.files.push((self.out.nodes.len(), path.clone()));
        self.out.deferred |= sub.deferred;
        for &r in &sub.roots {
            self.copy(&sub, Some(&path), r, parent, cx);
        }
        self.out.files.push((self.out.nodes.len(), file.unwrap_or_default().to_string()));
        self.chain.pop();
        // (rules of the file's <style> blocks are noted as this file's)
        self.included_sheets.extend(sub.stylesheets.into_iter().map(|s| {
            let mut own = Stylesheet { imports: s.imports.clone(), scope: s.scope, ..Default::default() };
            own.append(&s, Some(&path));
            own
        }));
        self.notes.extend(note("on-load", &path, None));
    }
}

/// Components nest at most this deep (a use inside a template inside a
/// use ...): a guard, as for includes.
const MAX_USE_DEPTH: usize = 32;

/// The names of the place that is being copied (open_component.rs).
struct Cx<'a> {
    /// The use of a component whose template is being copied, if any.
    env: Option<&'a Env<'a>>,
    /// See [`Names::binders`].
    binders: Vec<usize>,
}

impl Expander<'_> {
    fn copy(&mut self, doc: &Document, file: Option<&str>, idx: usize, parent: Option<usize>, cx: &mut Cx) {
        let node = &doc.nodes[idx];
        let strip = std::mem::take(&mut self.strip_slot);
        if let NodeKind::Element { tag, attrs } = &node.kind {
            if tag == "include" {
                self.include(file, node, attrs, parent, cx);
                return;
            }
            if cfg!(feature = "components") && tag == "slot" && cx.env.is_some() {
                self.slot(doc, file, idx, parent, cx);
                return;
            }
            // (a document that is not trusted does not use the app's
            // components with no node: every element of it is checked
            // against its policy by its own name)
            if self.doc.is_none()
                && let Some(def) = self.ui.open_component(tag)
            {
                self.use_component(doc, file, idx, parent, cx, def);
                return;
            }
        }
        self.copy_node(doc, file, idx, parent, cx, strip);
    }

    /// Copy a node that stays a node, with the names of the place `cx`.
    fn copy_node(&mut self, doc: &Document, file: Option<&str>, idx: usize, parent: Option<usize>, cx: &mut Cx, strip: bool) {
        let node = &doc.nodes[idx];
        let mut kind = match &node.kind {
            NodeKind::Element { tag, attrs } if (file.is_some_and(is_url) || self.doc.is_some()) && matches!(tag.as_str(), "image" | "svg") => {
                // a remote file's images come from its own origin; a
                // sandboxed document's from where its policy allows
                NodeKind::Element { tag: tag.clone(), attrs: self.rewrite(file, attrs, &["src", "placeholder"]) }
            }
            k => k.clone(),
        };
        // (a page reads all the rows around a place as written: nothing to
        // do; and a build without components has no other place)
        let plain = !cfg!(feature = "components") || (cx.env.is_none() && cx.binders.len() == self.repeats);
        let mut dynamic = node.dynamic;
        let mut when = None;
        let mut same_attrs = true;
        match &mut kind {
            NodeKind::Text(t) if dynamic && !plain => {
                let names = Names { env: cx.env, binders: &cx.binders, depth: self.repeats, abs: false, outer: &self.outer };
                match rewrite_text(t, &names) {
                    Ok(Some((new, is_plain))) => {
                        *t = new;
                        dynamic = !is_plain;
                    }
                    Ok(None) => {}
                    Err(e) => self.error(file, node.pos, format!("{}: {e}", rf_markup::plain_text(t))),
                }
            }
            NodeKind::Element { tag, attrs } => {
                let n = attrs.len();
                if strip {
                    attrs.retain(|a| a.name != "slot");
                }
                if !plain {
                    let root = cx.env.is_some_and(|e| e.def.root == Some(idx) && std::ptr::eq(doc, &*e.def.doc));
                    when = self.attrs(tag, attrs, root, file, cx);
                }
                same_attrs = attrs.len() == n;
            }
            _ => {}
        }
        // a bare <show> whose condition is a constant now is no node: its
        // content is there, or nothing is
        if let (Some(on), NodeKind::Element { attrs, .. }) = (when, &kind)
            && attrs.len() == 1
        {
            if on {
                for &c in &node.children {
                    self.copy(doc, file, c, parent, cx);
                }
            }
            return;
        }
        if self.depth >= rf_markup::MAX_DEPTH {
            // (each file is checked by the parser; includes add up)
            self.ui.assets_warn(at(file, node.pos, format!("elements are nested more than {} deep with the includes; the rest is left out", rf_markup::MAX_DEPTH)));
            return;
        }
        let new = self.push(kind, node.pos, parent);
        self.out.nodes[new].dynamic = dynamic;
        self.out.nodes[new].edge = node.edge;
        self.out.nodes[new].site = if self.site != 0 || node.site == 0 { self.site } else { self.site_from(doc, node.site) };
        self.depth += 1;
        // the byte spans follow the node (they are spans of its own file)
        if let (Some(from), Some(to)) = (&doc.spans, &mut self.out.spans) {
            to.nodes[new] = rf_markup::NodeSpan { first_attr: to.attrs.len() as u32, ..from.nodes[idx] };
            if same_attrs {
                to.attrs.extend_from_slice(from.attrs_of(idx));
            } else if let NodeKind::Element { attrs, .. } = &self.out.nodes[new].kind {
                // (attributes came or went: their places are not known)
                to.attrs.extend(std::iter::repeat_n(rf_markup::AttrSpan::default(), attrs.len()));
            }
        }
        // the rows of a <repeat> (and of a widget's template) are a new `item`
        let tag = node.tag().unwrap_or("");
        let rows = tag == "repeat" || self.ui.is_template_tag(tag);
        let later = rows || tag == "show";
        if rows {
            cx.binders.push(self.repeats);
            self.repeats += 1;
        }
        self.templates += later as usize;
        for &c in &node.children {
            self.copy(doc, file, c, Some(new), cx);
        }
        self.templates -= later as usize;
        if rows {
            self.repeats -= 1;
            cx.binders.pop();
        }
        self.depth -= 1;
    }

    /// `text` as a text that the notes of all uses share.
    fn shared(&mut self, text: &str) -> Arc<str> {
        if let Some(t) = self.texts.get(text) {
            return t.clone();
        }
        let t: Arc<str> = Arc::from(text);
        self.texts.insert(text.to_string(), t.clone());
        t
    }

    /// A problem of a component or of a use of one: an error of the load.
    fn error(&mut self, file: Option<&str>, pos: rf_markup::Pos, message: String) {
        let message = match file.filter(|f| Some(*f) != self.top.as_deref()) {
            Some(f) => format!("{f}: {message}"),
            None => message,
        };
        // (a problem inside a component names the use)
        let message = match self.out.sites.get((self.site as usize).wrapping_sub(1)) {
            Some(site) => format!("{message} ({})", crate::open_component::site_chain(site)),
            None => message,
        };
        self.errors.push(crate::Diagnostic { pos, message });
    }

    /// The number in the output of use `site` of `doc` (a document that
    /// was put together before: the template of a `<show>` built later).
    fn site_from(&mut self, doc: &Document, site: u32) -> u32 {
        let key = (doc as *const Document as usize, site);
        if let Some(&s) = self.site_map.get(&key) {
            return s;
        }
        let Some(s) = doc.sites.get(site as usize - 1) else { return 0 };
        self.out.sites.push(s.clone());
        let new = self.out.sites.len() as u32;
        self.site_map.insert(key, new);
        new
    }

    /// Rewrite the attributes of a copied element for the place `cx`.
    /// `root`: it is the root of the template: it takes the attributes
    /// of the use. Returns the value of a `<show>`'s condition when it is
    /// a constant now.
    fn attrs(&mut self, tag: &str, attrs: &mut Vec<Attr>, root: bool, file: Option<&str>, cx: &Cx) -> Option<bool> {
        let names = Names { env: cx.env, binders: &cx.binders, depth: self.repeats, abs: false, outer: &self.outer };
        let mut out: Vec<Attr> = Vec::with_capacity(attrs.len());
        let mut when = None;
        let mut errors = Vec::new();
        for a in attrs.drain(..) {
            match &a.value {
                // the action of the component: what the use site gave for it
                AttrValue::String(s) if a.name.starts_with("on-") && s.starts_with('@') && cx.env.is_some() => {
                    let Some(env) = cx.env else { continue };
                    let act = s[1..].trim();
                    if !env.def.actions.iter().any(|x| x == act) {
                        errors.push((a.pos, format!("{}=\"{s}\": <{}> has no action '{act}'; its actions are: {}", a.name, env.def.name, env.def.actions.join(", "))));
                        continue;
                    }
                    match env.actions.get(act) {
                        Some(Act::Name(n)) => out.push(Attr { value: AttrValue::String(n.clone()), ..a.clone() }),
                        Some(Act::Bound(b)) => match place(b, &names) {
                            Ok(t) => out.push(Attr { value: AttrValue::Binding(t), ..a.clone() }),
                            Err(e) => errors.push((a.pos, e)),
                        },
                        None => {} // the use site gave none: nothing is sent
                    }
                }
                AttrValue::Binding(b) => match rewrite_binding(&a.name, b, tag == "repeat" && a.name == "each", &names) {
                    Ok(Bound::Same) => out.push(a),
                    Ok(Bound::Text(t)) => out.push(Attr { value: AttrValue::Binding(t), ..a.clone() }),
                    Ok(Bound::Value(v)) if tag == "show" && a.name == "when" => {
                        let on = crate::expr::truthy(&v);
                        when = Some(on);
                        out.push(Attr { value: AttrValue::Binding(on.to_string()), ..a.clone() });
                    }
                    Ok(Bound::Value(v)) => match (value_attr(&v), literal(&v)) {
                        (Some(value), _) => out.push(Attr { value, ..a.clone() }),
                        (None, _) if v == Value::Null => {}
                        (None, Some(l)) => out.push(Attr { value: AttrValue::Binding(l), ..a.clone() }),
                        (None, None) => out.push(a),
                    },
                    Err(e) => errors.push((a.pos, format!("{}={{{}}}: {e}", a.name, b.trim()))),
                },
                _ => out.push(a),
            }
        }
        if let (true, Some(env)) = (root, cx.env) {
            for e in &env.extra {
                let value = match &e.value {
                    AttrValue::Binding(b) => match place(b, &names) {
                        Ok(t) => AttrValue::Binding(t),
                        Err(why) => {
                            errors.push((e.pos, why));
                            continue;
                        }
                    },
                    v => v.clone(),
                };
                let joined = matches!(e.name.as_str(), "class" | "style");
                let value = match out.iter().position(|a| a.name == e.name) {
                    Some(i) if joined => {
                        let v = join_attr(&e.name, &out[i].value, &value);
                        out.remove(i);
                        v
                    }
                    Some(i) => {
                        out.remove(i);
                        value
                    }
                    None => value,
                };
                // (a class list or a style of constants is plain text)
                let value = match &value {
                    AttrValue::Binding(b) if !(e.name.starts_with("on-") && crate::expr::is_assignment(b)) => constant(b).and_then(|v| value_attr(&v)).unwrap_or(value),
                    _ => value,
                };
                out.push(Attr { name: e.name.clone(), value, pos: e.pos });
            }
        }
        for (pos, e) in errors {
            self.error(file, pos, e);
        }
        *attrs = out;
        when
    }

    /// `<slot/>` in a template: the children the use site gave for it, with
    /// the names of the use site; with none, what is inside the slot.
    fn slot(&mut self, doc: &Document, file: Option<&str>, idx: usize, parent: Option<usize>, cx: &mut Cx) {
        let Some(env) = cx.env else { return };
        let node = &doc.nodes[idx];
        let NodeKind::Element { attrs, .. } = &node.kind else { return };
        let name = attr_str(attrs, "name").unwrap_or("").trim();
        let Some(kids) = env.slots.get(name).filter(|k| !k.is_empty()) else {
            for &c in &node.children {
                self.copy(doc, file, c, parent, cx);
            }
            return;
        };
        // the place of the use: its names, its file, its use and the
        // components that were being copied there
        let inner = self.stack.split_off(env.stack_len.min(self.stack.len()));
        let site = std::mem::replace(&mut self.site, env.caller_site);
        let mut at_use = Cx { env: env.caller, binders: env.caller_binders.clone() };
        self.out.files.push((self.out.nodes.len(), env.caller_file.unwrap_or_default().to_string()));
        for &k in kids {
            self.strip_slot = true;
            self.copy(env.caller_doc, env.caller_file, k, parent, &mut at_use);
        }
        self.strip_slot = false;
        self.out.files.push((self.out.nodes.len(), file.unwrap_or_default().to_string()));
        self.site = site;
        self.stack.extend(inner);
    }

    /// A use of a component with no node of its own: its template is
    /// copied here, with the names the use gives.
    fn use_component(&mut self, doc: &Document, file: Option<&str>, idx: usize, parent: Option<usize>, cx: &mut Cx, def: Arc<OpenDef>) {
        let node = &doc.nodes[idx];
        let NodeKind::Element { tag, attrs } = &node.kind else { return };
        if self.stack.iter().any(|n| *n == def.name) {
            // it uses itself: the use stays, and is put in place when the
            // <show> or <repeat> around it is built (`Ui::lazy_template`)
            if self.templates == 0 {
                self.error(file, node.pos, format!("<{tag}> uses itself here with nothing that ends it; a component can use itself only inside a <show> or a <repeat>"));
                return;
            }
            self.ui.components.lazy = true;
            self.copy_node(doc, file, idx, parent, cx, false);
            return;
        }
        if self.stack.len() >= MAX_USE_DEPTH {
            self.error(file, node.pos, format!("components are used inside components more than {MAX_USE_DEPTH} deep: {} -> {tag}", self.stack.join(" -> ")));
            return;
        }
        self.expanded = true;
        let abs = Names { env: cx.env, binders: &cx.binders, depth: self.repeats, abs: true, outer: &self.outer };
        let mut args: HashMap<String, Arg> = HashMap::new();
        let mut actions: HashMap<String, Act> = HashMap::new();
        let mut extra: Vec<Attr> = Vec::new();
        let mut errors: Vec<(rf_markup::Pos, String)> = Vec::new();
        for a in attrs {
            if let Some(p) = def.props.iter().find(|p| p.name == a.name) {
                let arg = match &a.value {
                    AttrValue::String(v) => const_arg(p, Some(v)),
                    AttrValue::Flag => const_arg(p, Some("")),
                    AttrValue::Binding(b) => bound_arg(p, b, &abs),
                };
                match arg {
                    Ok(arg) => {
                        args.insert(p.name.clone(), arg);
                    }
                    Err(e) => {
                        errors.push((a.pos, format!("<{tag}> {e}")));
                        args.insert(p.name.clone(), Arg::Const("null".into())); // (said once)
                    }
                }
                continue;
            }
            if let Some(act) = a.name.strip_prefix("on-").filter(|n| def.actions.iter().any(|x| x == n)) {
                let given = match &a.value {
                    // (an action of the component around this one, passed on)
                    AttrValue::String(s) if s.starts_with('@') && cx.env.is_some() => {
                        let name = s[1..].trim();
                        let outer = cx.env.filter(|e| e.def.actions.iter().any(|x| x == name));
                        if outer.is_none() {
                            errors.push((a.pos, format!("{}=\"{s}\": the component here has no action '{name}'", a.name)));
                        }
                        outer.and_then(|e| e.actions.get(name).cloned())
                    }
                    AttrValue::String(s) => Some(Act::Name(s.clone())),
                    AttrValue::Binding(b) => {
                        let t = b.trim();
                        match open_rewrite(t, crate::expr::is_assignment(t), &mut |p, only| map_name(&abs, p, only)) {
                            Ok(new) => Some(Act::Bound(new.unwrap_or_else(|| t.to_string()))),
                            Err(e) => {
                                errors.push((a.pos, format!("{}={{{t}}}: {e}", a.name)));
                                None
                            }
                        }
                    }
                    AttrValue::Flag => None,
                };
                if let Some(g) = given {
                    actions.insert(act.to_string(), g);
                }
                continue;
            }
            if a.name == "slot" {
                continue; // (where this use goes in the component around it)
            }
            // not a prop: for the root element of the template
            let value = match &a.value {
                AttrValue::Binding(b) => {
                    let t = b.trim();
                    let handler = a.name.starts_with("on-") && crate::expr::is_assignment(t);
                    let bind = t.strip_prefix("bind").filter(|r| r.starts_with(char::is_whitespace)).map(str::trim);
                    let new = match bind {
                        Some(path) => map_name(&abs, path, true).map(|n| n.map(|n| format!("bind {n}"))),
                        None => open_rewrite(t, handler, &mut |p, only| map_name(&abs, p, only)),
                    };
                    match new {
                        Ok(new) => AttrValue::Binding(new.unwrap_or_else(|| t.to_string())),
                        Err(e) => {
                            errors.push((a.pos, format!("{}={{{t}}}: {e}", a.name)));
                            continue;
                        }
                    }
                }
                v => v.clone(),
            };
            extra.push(Attr { name: a.name.clone(), value, pos: a.pos });
        }
        for p in &def.props {
            if !args.contains_key(&p.name) {
                match const_arg(p, p.default.as_deref()) {
                    Ok(arg) => {
                        args.insert(p.name.clone(), arg);
                    }
                    Err(e) => errors.push((node.pos, format!("<{tag}>: {e}"))),
                }
            }
        }
        if !extra.is_empty() && def.root.is_none() {
            let names: Vec<&str> = extra.iter().map(|a| a.name.as_str()).collect();
            errors.push((node.pos, format!("<{tag}> {}: not a prop of the component, and its template has no one root element to take it; mark the element with the attribute root", names.join(", "))));
        }
        // the children: each to the slot it names
        let mut slots: HashMap<String, Vec<usize>> = HashMap::new();
        for &c in &node.children {
            let name = match &doc.nodes[c].kind {
                NodeKind::Element { attrs, .. } => attr_str(attrs, "slot").unwrap_or("").trim().to_string(),
                NodeKind::Text(_) => String::new(),
            };
            slots.entry(name).or_default().push(c);
        }
        if slots.get("").is_some_and(|k| k.iter().all(|&c| matches!(&doc.nodes[c].kind, NodeKind::Text(t) if t.trim().is_empty()))) {
            slots.remove("");
        }
        for name in slots.keys() {
            if !def.slots.iter().any(|s| s == name) {
                let what = if name.is_empty() { "no <slot/>: the children of the use are not shown".to_string() } else { format!("no slot '{name}': that child is not shown") };
                let has: Vec<String> = def.slots.iter().map(|s| if s.is_empty() { "the default slot".to_string() } else { s.clone() }).collect();
                errors.push((node.pos, format!("<{tag}> has {what} (it has: {})", if has.is_empty() { "no slots".to_string() } else { has.join(", ") })));
            }
        }
        let failed = !errors.is_empty();
        for (pos, e) in errors {
            self.error(file, pos, e);
        }
        if failed {
            return;
        }
        let outer = if self.site != 0 || node.site == 0 { self.site } else { self.site_from(doc, node.site) };
        let outer = (outer != 0).then(|| self.out.sites[outer as usize - 1].clone());
        let (name, file_name) = (self.shared(&def.name), self.shared(file.unwrap_or_default()));
        self.out.sites.push(Arc::new(rf_markup::Site { name, file: file_name, pos: node.pos, outer }));
        let env = Env { def: def.clone(), args, actions, extra, slots, caller: cx.env, caller_binders: cx.binders.clone(), caller_doc: doc, caller_file: file, caller_site: self.site, stack_len: self.stack.len() };
        let site = std::mem::replace(&mut self.site, self.out.sites.len() as u32);
        self.stack.push(def.name.clone());
        self.out.files.push((self.out.nodes.len(), def.file.clone().unwrap_or_default()));
        let mut inside = Cx { env: Some(&env), binders: Vec::new() };
        for &r in &def.doc.roots {
            self.copy(&def.doc, def.file.as_deref(), r, parent, &mut inside);
        }
        self.out.files.push((self.out.nodes.len(), file.unwrap_or_default().to_string()));
        self.stack.pop();
        self.site = site;
    }
}

/// What a prop gets from `name={text}` at a use site.
fn bound_arg(p: &crate::component::PropSpec, text: &str, abs: &Names) -> Result<Arg, String> {
    let t = text.trim();
    let needs_path = p.bind || p.shape != crate::component::Shape::Value;
    let what = || {
        let kind = if p.bind { "a signal to write: {bind path}" } else { "a path, like {item} or {user}" };
        format!("{}={{{t}}}: the prop takes {kind}", p.name)
    };
    if let Some(path) = t.strip_prefix("bind").filter(|r| r.starts_with(char::is_whitespace)) {
        let path = path.trim();
        let new = map_name(abs, path, true).map_err(|e| format!("{}={{{t}}}: {e}", p.name))?;
        return Ok(Arg::Path(new.unwrap_or_else(|| path.to_string())));
    }
    if p.bind {
        return Err(what());
    }
    let new = open_rewrite(t, false, &mut |n, only| map_name(abs, n, only)).map_err(|e| format!("{}={{{t}}}: {e}", p.name))?;
    let new = new.unwrap_or_else(|| t.to_string());
    if is_path(&new) {
        return Ok(Arg::Path(new));
    }
    if needs_path {
        return Err(what());
    }
    Ok(match constant(&new).as_ref().and_then(literal) {
        Some(l) => Arg::Const(l),
        None => Arg::Expr(new),
    })
}

impl Ui {
    /// Put local includes in place (see the module docs). `file` is where
    /// `doc` came from. Cheap when there is nothing to do.
    ///
    /// The uses of components with no node of their own are put in place
    /// too (open_component.rs): a problem of one is an error of the load
    /// (the last value). And the spaces of an HTML document that waited
    /// for that collapse now (`rf_markup::finish_flow`).
    pub(crate) fn expand_includes(&mut self, mut doc: Document, file: Option<&str>) -> (Document, Vec<String>, Vec<IncludeNote>, Vec<crate::Diagnostic>) {
        let has_include = doc.nodes.iter().any(|n| n.tag() == Some("include"));
        let remote = file.is_some_and(is_url) || self.sandbox.building.is_some();
        let has_use = self.has_open_components() && doc.nodes.iter().any(|n| n.tag().is_some_and(|t| self.may_be_open(t)));
        if !has_include && !remote && !has_use {
            if doc.deferred {
                rf_markup::finish_flow(&mut doc, &|_| false);
            }
            // with source positions the nodes know their file
            if let (Some(f), true) = (file, doc.spans.is_some()) {
                doc.files.push((0, f.to_string()));
            }
            return (doc, Vec::new(), Vec::new(), Vec::new());
        }
        let mut chain = self.assets.chain.clone();
        if let Some(f) = file
            && chain.last().map(String::as_str) != Some(f)
        {
            chain.push(f.to_string());
        }
        let sandboxed = self.sandbox.building.map(|b| b.doc);
        let out = Document { spans: doc.spans.as_ref().map(|_| Default::default()), html: doc.html, deferred: doc.deferred, ..Document::default() };
        let mut x = Expander {
            ui: self,
            out,
            included_sheets: Vec::new(),
            files: Vec::new(),
            chain,
            notes: Vec::new(),
            doc: sandboxed,
            depth: 0,
            top: file.map(str::to_string),
            stack: Vec::new(),
            repeats: 0,
            templates: 0,
            site: 0,
            site_map: HashMap::new(),
            strip_slot: false,
            errors: Vec::new(),
            expanded: false,
            outer: std::cell::Cell::new(false),
            texts: HashMap::new(),
        };
        x.out.files.push((0, file.unwrap_or_default().to_string()));
        let mut page = Cx { env: None, binders: Vec::new() };
        for &r in &doc.roots {
            x.copy(&doc, file, r, None, &mut page);
        }
        if x.outer.get() {
            x.ui.data.outer_items = true;
        }
        if x.out.deferred {
            rf_markup::finish_flow(&mut x.out, &|_| false);
        }
        if cfg!(feature = "components") && x.expanded {
            // (the text of a template beside the text a use gave: one text)
            rf_markup::merge_texts(&mut x.out);
        }
        let mut sheets = std::mem::take(&mut x.included_sheets);
        sheets.extend(doc.stylesheets);
        x.out.stylesheets = sheets;
        if x.out.files.iter().all(|(_, f)| f.is_empty()) {
            x.out.files.clear();
        }
        if x.out.files.is_empty()
            && let (Some(f), true) = (file, x.out.spans.is_some())
        {
            x.out.files.push((0, f.to_string()));
        }
        (x.out, x.files, x.notes, x.errors)
    }

    /// After building markup: send the actions of local includes, and
    /// start loading the include nodes that wait for a file.
    pub(crate) fn finish_includes(&mut self, root: NodeId, notes: Vec<IncludeNote>) {
        // (markup of a sandboxed document: its policy decides, also when
        // `root` is the container, which is a node of the app)
        let doc = self.document_being_built().or_else(|| self.document_for(root));
        for n in notes {
            let (event, payload) = match &n.error {
                None => ("load", n.path.clone()),
                Some(e) => ("error", format!("{}: {e}", n.path)),
            };
            self.queue_action_of(doc, crate::Action { name: n.name.into(), event, node: root, target: root, payload: Value::String(payload.into()), ..Default::default() });
        }
        let chain = self.assets.chain.clone();
        for node in std::mem::take(&mut self.assets.new_includes) {
            let Some(path) = self.ctx.get_set(node, atoms::SRC).and_then(Value::as_str).map(str::to_string) else { continue };
            if path.is_empty() || self.ctx.node(node).is_none() {
                continue;
            }
            self.set_loading(node, true);
            // an include of a sandboxed document follows its policy; one
            // of a remote file stays on that file's origin (redirects too)
            let check = match self.document_for(node) {
                Some(d) => match self.document_resolve(d, None, &path, crate::sandbox::RefKind::Include) {
                    Ok(_) => self.document_fetch_check(d, crate::sandbox::RefKind::Include),
                    Err(e) => {
                        self.include_arrived(node, &path, chain.clone(), Err(&e));
                        continue;
                    }
                },
                None => chain.last().filter(|r| is_url(r)).map(|r| crate::sandbox::same_origin_check(r)),
            };
            match self.assets.fetch_with(&path, Waiter::Include { node, chain: chain.clone() }, check) {
                Got::Now(b) => self.include_arrived(node, &path, chain.clone(), Ok(&b)),
                Got::Later => {}
                Got::Err(e) => self.include_arrived(node, &path, chain.clone(), Err(&e)),
            }
        }
    }

    /// The file of a waiting `<include>` node arrived: build it into the node.
    pub(crate) fn include_arrived(&mut self, node: NodeId, path: &str, chain: Vec<String>, result: Result<&[u8], &str>) {
        if self.ctx.node(node).is_none() {
            return;
        }
        self.set_loading(node, false);
        let built = result.map_err(str::to_string).and_then(|b| {
            let saved = std::mem::replace(&mut self.assets.chain, chain);
            let r = self.build_file_into(node, &String::from_utf8_lossy(b), path);
            self.assets.chain = saved;
            r
        });
        match built {
            Ok(()) => {
                self.asset_event(AssetEvent::Loaded { path: path.to_string() });
                self.send_load_action(node, path, None);
            }
            Err(e) => {
                self.assets_warn(format!("<include src=\"{path}\">: {e}"));
                self.asset_event(AssetEvent::Failed { path: path.to_string(), error: e.clone() });
                self.send_load_action(node, path, Some(&e));
            }
        }
    }

    /// Build markup `text` from file `path` as children of `parent`.
    fn build_file_into(&mut self, parent: NodeId, text: &str, path: &str) -> Result<(), String> {
        if self.sandbox.active() && self.document_for(parent).is_some() {
            // an include of a sandboxed document: built under its policy
            return self.build_document_file(parent, text, Some(path));
        }
        let mut doc = rf_markup::parse_document_with(text, self.markup_options()).map_err(|d| d.iter().map(|d| format!("{path}:{d}")).collect::<Vec<_>>().join("; "))?;
        self.take_components(&mut doc, Some(path)).map_err(|d| d.iter().map(|d| format!("{path}:{d}")).collect::<Vec<_>>().join("; "))?;
        if let Some(s) = doc.scripts.first() {
            self.assets_warn(at(Some(path), s.tag_pos, SCRIPT_IN_INCLUDE));
        }
        for w in std::mem::take(&mut doc.warnings) {
            self.frame.warn(format!("{path}: {w}"));
        }
        self.build_parsed_into(parent, doc, Some(path))
    }

    /// Build parsed markup (from `file`) as children of `parent`.
    pub(crate) fn build_parsed_into(&mut self, parent: NodeId, doc: Document, file: Option<&str>) -> Result<(), String> {
        let path = file.unwrap_or("document");
        if let Some(f) = file {
            let mut chain = self.assets.chain.clone();
            chain.push(f.to_string());
            self.assets.chain = chain;
        }
        // how deep the new nodes are in the tree (the nesting limit)
        let mut depth = 1;
        let mut cur = self.ctx.node(parent).and_then(|n| n.parent);
        while let Some(p) = cur {
            depth += 1;
            cur = self.ctx.node(p).and_then(|n| n.parent);
        }
        let outer_depth = std::mem::replace(&mut self.sandbox.depth, depth);
        let r = self.build_parsed_at(parent, doc, file, path);
        self.sandbox.depth = outer_depth;
        r
    }

    fn build_parsed_at(&mut self, parent: NodeId, doc: Document, file: Option<&str>, path: &str) -> Result<(), String> {
        let (doc, _files, notes, problems) = self.expand_includes(doc, file);
        if !problems.is_empty() {
            return Err(problems.iter().map(|d| format!("{path}:{d}")).collect::<Vec<_>>().join("; "));
        }
        let doc = Arc::new(doc);
        let (mut errors, mut created, mut roots) = (Vec::new(), Vec::new(), Vec::new());
        self.fresh(|ui| {
            for r in doc.roots.clone() {
                if let NodeKind::Element { .. } = doc.nodes[r].kind
                    && let Some(n) = ui.build_element(&doc, r, &mut errors, &mut created)
                {
                    roots.push(n);
                }
            }
        });
        if !errors.is_empty() {
            for n in created {
                let _ = self.ctx.destroy(n);
            }
            self.assets.new_includes.clear();
            return Err(errors.iter().map(|d| format!("{path}:{d}")).collect::<Vec<_>>().join("; "));
        }
        for n in roots {
            let _ = self.ctx.append_child(parent, n);
        }
        self.markup_sheets(format!("include:{:x}", parent.0), doc.stylesheets.clone(), file, parent);
        self.finish_includes(parent, notes);
        Ok(())
    }

    // ---- stylesheets -------------------------------------------------------------

    /// The stylesheets of markup (from `<style>` and `<link>`) into slot
    /// `slot`. Without links this is a plain merge (as it always was).
    pub(crate) fn markup_sheets(&mut self, slot: String, mut sheets: Vec<Stylesheet>, file: Option<&str>, owner: NodeId) {
        if sheets.is_empty() {
            return;
        }
        // the sheets of a sandboxed document: checked, and with its scope
        let doc = self.sandbox.building.and_then(|b| Some((b.doc, self.sandbox.doc(b.doc)?.scope)));
        if let Some((container, _)) = doc {
            self.document_slot(container, &slot);
            for s in &mut sheets {
                self.sanitize_document_sheet(container, s, file);
            }
        }
        if sheets.iter().all(|s| s.imports.is_empty()) {
            let mut merged = Stylesheet { scope: doc.map_or(0, |d| d.1), ..Default::default() };
            for s in &sheets {
                merged.append(s, file);
            }
            self.put_stylesheet(&slot, Arc::new(merged));
            return;
        }
        let src = SheetSource { referrer: file.map(str::to_string), sheets, owner: Some(owner), doc, ..Default::default() };
        self.assets.sheets.insert(slot.clone(), src);
        self.assemble(&slot);
    }

    /// Drop from a document's sheet what its policy does not allow, with warnings.
    fn sanitize_document_sheet(&mut self, container: NodeId, sheet: &mut Stylesheet, file: Option<&str>) {
        let Some(policy) = self.sandbox.doc(container).map(|d| d.policy.clone()) else { return };
        for w in crate::sandbox::sanitize_sheet(&policy, sheet) {
            self.assets_warn(format!("{}:{w}", file.unwrap_or("document")));
        }
    }

    /// A stylesheet given in code: with `@import`s it is put together from
    /// files, else it is used as it is.
    pub(crate) fn set_sheet(&mut self, name: &str, sheet: Arc<Stylesheet>) {
        if sheet.imports.is_empty() {
            self.assets.sheets.remove(name);
            self.put_stylesheet(name, sheet);
            return;
        }
        self.assets.sheets.insert(name.to_string(), SheetSource { sheets: vec![(*sheet).clone()], ..Default::default() });
        self.assemble(name);
    }

    /// Add or replace stylesheet `name` with an asset file and the files it
    /// `@import`s (in order, before its own rules). CSS errors become
    /// warnings with the file and line; the rules that parse are used. A
    /// file from the network applies when it arrives.
    pub fn set_stylesheet_file(&mut self, name: &str, path: &str) -> Result<(), String> {
        let path = resolve(None, path)?;
        if self.assets.is_sync(&path) && !self.assets.local().is_some_and(|s| s.exists(&path)) {
            return Err(format!("{path}: not found in the assets"));
        }
        self.assets.route(&path)?;
        // (the asset file's own spans name it: a name given before goes)
        self.forget_sheet_file(name);
        let import = rf_markup::Import { href: path, ..Default::default() };
        let sheet = Stylesheet { imports: vec![import], ..Default::default() };
        self.assets.sheets.insert(name.to_string(), SheetSource { sheets: vec![sheet], ..Default::default() });
        self.assemble(name);
        Ok(())
    }

    /// Put slot `slot` together from its parts and use it.
    pub(crate) fn assemble(&mut self, slot: &str) {
        let Some(mut src) = self.assets.sheets.remove(slot) else { return };
        let mut out = Stylesheet { scope: src.doc.map_or(0, |d| d.1), ..Default::default() };
        let mut stack = Vec::new();
        let mut files = Vec::new();
        let (sheets, referrer) = (std::mem::take(&mut src.sheets), src.referrer.clone());
        for sheet in &sheets {
            self.add_sheet(slot, &mut src, sheet, referrer.as_deref(), &mut stack, &mut out, &mut files);
        }
        src.sheets = sheets;
        self.assets.sheets.insert(slot.to_string(), src);
        self.put_stylesheet(slot, Arc::new(out));
        for f in super::unique(files) {
            self.watch_file(&f, Use::Sheet(slot.to_string()));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_sheet(&mut self, slot: &str, src: &mut SheetSource, sheet: &Stylesheet, referrer: Option<&str>, stack: &mut Vec<String>, out: &mut Stylesheet, files: &mut Vec<String>) {
        for imp in &sheet.imports {
            let resolved = match src.doc {
                Some((d, _)) => self.document_resolve(d, referrer, &imp.href, crate::sandbox::RefKind::Style),
                None => resolve(referrer, &imp.href),
            };
            let path = match resolved {
                Ok(p) => p,
                Err(e) => {
                    self.assets_warn(at(referrer, imp.pos, format!("@import: {e}")));
                    self.link_done(src, imp, &imp.href, Some(&e));
                    continue;
                }
            };
            if stack.contains(&path) {
                self.assets_warn(at(referrer, imp.pos, format!("import cycle: {} -> {path}", stack.join(" -> "))));
                continue;
            }
            let text: Result<Arc<str>, String> = match src.fetched.get(&path) {
                Some(r) => r.clone(),
                None => match self.fetch_sheet(&path, slot, src.doc.map(|d| d.0), referrer) {
                    Got::Now(b) => {
                        if self.assets.is_sync(&path) {
                            files.push(path.clone());
                        }
                        Ok(Arc::from(String::from_utf8_lossy(&b).as_ref()))
                    }
                    Got::Later => {
                        src.waiting.insert(path);
                        continue;
                    }
                    Got::Err(e) => Err(e),
                },
            };
            match text {
                Ok(t) => {
                    if let Some((d, _)) = src.doc
                        && src.charged.insert(path.clone())
                        && !self.document_css_bytes(d, t.len())
                    {
                        src.over.insert(path.clone());
                    }
                    if src.over.contains(&path) {
                        let e = "the stylesheets of this document are over its size limit".to_string();
                        self.assets_warn(at(referrer, imp.pos, format!("{path}: {e}")));
                        self.link_done(src, imp, &path, Some(&e));
                        continue;
                    }
                    let (mut part, diags) = rf_markup::parse_stylesheet_with(&t, self.parse_options());
                    for d in diags {
                        self.assets_warn(at(Some(&path), d.pos, d.message));
                    }
                    if let Some((d, _)) = src.doc {
                        self.sanitize_document_sheet(d, &mut part, Some(&path));
                    }
                    self.link_done(src, imp, &path, None);
                    stack.push(path.clone());
                    if imp.layer.is_none() && imp.supports.is_none() && imp.media.is_none() {
                        self.add_sheet(slot, src, &part, Some(&path), stack, out, files);
                    } else {
                        // `@import url(x.css) layer(base) supports(...) (min-width: 600px)`:
                        // the file and what it imports, in that layer and under those conditions
                        let mut wrapped = Stylesheet { scope: out.scope, ..Default::default() };
                        self.add_sheet(slot, src, &part, Some(&path), stack, &mut wrapped, files);
                        wrapped.wrap_import(imp);
                        out.append(&wrapped, Some(&path));
                    }
                    stack.pop();
                }
                Err(e) => {
                    self.assets_warn(at(referrer, imp.pos, &e));
                    self.link_done(src, imp, &path, Some(&e));
                }
            }
        }
        // (a `url()` in a sheet is relative to the sheet's own file)
        match referrer.and_then(|r| rebased(sheet, r)) {
            Some(own) => out.append(&own, referrer),
            None => out.append(sheet, referrer),
        }
    }

    /// Get a stylesheet file. For a sandboxed document, and for a file
    /// that a remote sheet imports, the request carries a check (redirects
    /// must follow the same rules as the URL).
    fn fetch_sheet(&mut self, path: &str, slot: &str, doc: Option<NodeId>, referrer: Option<&str>) -> Got {
        let check = match doc {
            Some(d) => self.document_fetch_check(d, crate::sandbox::RefKind::Style),
            None => referrer.filter(|r| is_url(r)).map(crate::sandbox::same_origin_check),
        };
        self.assets.fetch_with(path, Waiter::Sheet(slot.to_string()), check)
    }

    /// Report a `<link>`'s or import's file once: its action and event.
    fn link_done(&mut self, src: &mut SheetSource, imp: &rf_markup::Import, path: &str, error: Option<&str>) {
        if !src.reported.insert(path.to_string()) {
            return;
        }
        if src.fetched.contains_key(path) || error.is_some() {
            self.asset_event(match error {
                None => AssetEvent::Loaded { path: path.to_string() },
                Some(e) => AssetEvent::Failed { path: path.to_string(), error: e.to_string() },
            });
        }
        let name = if error.is_none() { &imp.on_load } else { &imp.on_error };
        if let (Some(name), Some(owner)) = (name.as_ref().filter(|n| !n.is_empty()), src.owner) {
            let payload = match error {
                None => path.to_string(),
                Some(e) => format!("{path}: {e}"),
            };
            let event = if error.is_none() { "load" } else { "error" };
            self.queue_action_of(src.doc.map(|d| d.0), crate::Action { name: name.as_str().into(), event, node: owner, target: owner, payload: Value::String(payload.into()), ..Default::default() });
        }
    }

    /// A file a stylesheet slot waited for arrived: put the slot together again.
    pub(crate) fn sheet_part_arrived(&mut self, slot: &str, path: &str, result: Result<&[u8], &str>) {
        let Some(src) = self.assets.sheets.get_mut(slot) else { return };
        src.waiting.remove(path);
        let r = result.map(|b| Arc::from(String::from_utf8_lossy(b).as_ref())).map_err(str::to_string);
        src.fetched.insert(path.to_string(), r);
        self.assemble(slot);
    }
}

/// The sheet with its relative `url()`s made to point from the root of the
/// assets (or the full URL), when the file `file` it came from is not in
/// the root: CSS reads a `url()` relative to the sheet's own file. `None`:
/// no `url()` to change.
fn rebased(sheet: &Stylesheet, file: &str) -> Option<Stylesheet> {
    if !is_url(file) && !file.contains('/') {
        return None;
    }
    let has = |d: &rf_markup::Declaration| d.value.contains("url(");
    if !sheet.rules.iter().any(|r| r.declarations.iter().any(has)) && !sheet.keyframes.iter().any(|k| k.frames.iter().any(|f| f.1.iter().any(has))) {
        return None;
    }
    let mut own = sheet.clone();
    let fix = |d: &mut rf_markup::Declaration| {
        if has(d) {
            d.value = rebase_urls(&d.value, file);
        }
    };
    own.rules.iter_mut().flat_map(|r| r.declarations.iter_mut()).for_each(fix);
    own.keyframes.iter_mut().flat_map(|k| k.frames.iter_mut().flat_map(|f| f.1.iter_mut())).for_each(fix);
    Some(own)
}

/// `value` with each relative `url(x)` resolved against `file`.
fn rebase_urls(value: &str, file: &str) -> String {
    let mut out = String::with_capacity(value.len() + 16);
    let mut rest = value;
    while let Some(i) = rest.find("url(") {
        let (before, after) = rest.split_at(i + 4);
        out.push_str(before);
        let Some(end) = after.find(')') else { break };
        let arg = after[..end].trim();
        let (quote, name) = match arg.chars().next() {
            Some(q @ ('"' | '\'')) if arg.len() >= 2 && arg.ends_with(q) => (q, &arg[1..arg.len() - 1]),
            _ => ('"', arg),
        };
        let local = !is_url(file);
        let skip = name.is_empty() || (local && name.starts_with('/')) || name.starts_with('#') || is_url(name) || super::is_data_url(name);
        let path = if skip {
            None
        } else if local {
            // (the folder of the file, then the name)
            let dir = file.rsplit_once('/').map_or("", |d| d.0);
            super::normalize_path(&format!("{dir}/{name}"))
        } else {
            resolve(Some(file), name).ok()
        };
        match path {
            Some(path) => out.push_str(&format!("{quote}{path}{quote}")),
            None => out.push_str(&after[..end]),
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}
