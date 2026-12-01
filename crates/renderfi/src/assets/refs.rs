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
    fn copy(&mut self, doc: &Document, file: Option<&str>, idx: usize, parent: Option<usize>) {
        let node = &doc.nodes[idx];
        let kind = match &node.kind {
            NodeKind::Element { tag, attrs } if tag == "include" => {
                self.include(file, node, attrs, parent);
                return;
            }
            NodeKind::Element { tag, attrs } if (file.is_some_and(is_url) || self.doc.is_some()) && matches!(tag.as_str(), "image" | "svg") => {
                // a remote file's images come from its own origin; a
                // sandboxed document's from where its policy allows
                NodeKind::Element { tag: tag.clone(), attrs: self.rewrite(file, attrs, &["src", "placeholder"]) }
            }
            k => k.clone(),
        };
        if self.depth >= rf_markup::MAX_DEPTH {
            // (each file is checked by the parser; includes add up)
            self.ui.assets_warn(at(file, node.pos, format!("elements are nested more than {} deep with the includes; the rest is left out", rf_markup::MAX_DEPTH)));
            return;
        }
        let new = self.push(kind, node.pos, parent);
        self.out.nodes[new].dynamic = node.dynamic;
        self.depth += 1;
        // the byte spans follow the node (they are spans of its own file)
        if let (Some(from), Some(to)) = (&doc.spans, &mut self.out.spans) {
            to.nodes[new] = rf_markup::NodeSpan { first_attr: to.attrs.len() as u32, ..from.nodes[idx] };
            to.attrs.extend_from_slice(from.attrs_of(idx));
        }
        for &c in &node.children {
            self.copy(doc, file, c, Some(new));
        }
        self.depth -= 1;
    }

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
        self.out.nodes.push(MarkupNode { kind, children: Vec::new(), parent, pos, dynamic: false });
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

    fn include(&mut self, file: Option<&str>, node: &MarkupNode, attrs: &[Attr], parent: Option<usize>) {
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
        for &r in &sub.roots {
            self.copy(&sub, Some(&path), r, parent);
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

impl Ui {
    /// Put local includes in place (see the module docs). `file` is where
    /// `doc` came from. Cheap when there is nothing to do.
    pub(crate) fn expand_includes(&mut self, mut doc: Document, file: Option<&str>) -> (Document, Vec<String>, Vec<IncludeNote>) {
        let has_include = doc.nodes.iter().any(|n| n.tag() == Some("include"));
        let remote = file.is_some_and(is_url) || self.sandbox.building.is_some();
        if !has_include && !remote {
            // with source positions the nodes know their file
            if let (Some(f), true) = (file, doc.spans.is_some()) {
                doc.files.push((0, f.to_string()));
            }
            return (doc, Vec::new(), Vec::new());
        }
        let mut chain = self.assets.chain.clone();
        if let Some(f) = file
            && chain.last().map(String::as_str) != Some(f)
        {
            chain.push(f.to_string());
        }
        let sandboxed = self.sandbox.building.map(|b| b.doc);
        let out = Document { spans: doc.spans.as_ref().map(|_| Default::default()), ..Document::default() };
        let mut x = Expander { ui: self, out, included_sheets: Vec::new(), files: Vec::new(), chain, notes: Vec::new(), doc: sandboxed, depth: 0 };
        x.out.files.push((0, file.unwrap_or_default().to_string()));
        for &r in &doc.roots {
            x.copy(&doc, file, r, None);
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
        (x.out, x.files, x.notes)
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
        let mut doc = rf_markup::parse_document_with(text, self.parse_options()).map_err(|d| d.iter().map(|d| format!("{path}:{d}")).collect::<Vec<_>>().join("; "))?;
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
        let (doc, _files, notes) = self.expand_includes(doc, file);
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
