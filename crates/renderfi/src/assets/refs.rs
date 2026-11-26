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
}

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
}

fn attr_str<'a>(attrs: &'a [Attr], name: &str) -> Option<&'a str> {
    attrs.iter().find(|a| a.name == name).and_then(|a| match &a.value {
        AttrValue::String(s) => Some(s.as_str()),
        _ => None,
    })
}

impl Expander<'_> {
    fn copy(&mut self, doc: &Document, file: Option<&str>, idx: usize, parent: Option<usize>) {
        let node = &doc.nodes[idx];
        let kind = match &node.kind {
            NodeKind::Element { tag, attrs } if tag == "include" => {
                self.include(file, node, attrs, parent);
                return;
            }
            NodeKind::Element { tag, attrs } if file.is_some_and(is_url) && matches!(tag.as_str(), "image" | "svg") => {
                // a remote file's images come from its own origin
                NodeKind::Element { tag: tag.clone(), attrs: self.rewrite(file, attrs, &["src", "placeholder"]) }
            }
            k => k.clone(),
        };
        let new = self.push(kind, node.pos, parent);
        // the byte spans follow the node (they are spans of its own file)
        if let (Some(from), Some(to)) = (&doc.spans, &mut self.out.spans) {
            to.nodes[new] = rf_markup::NodeSpan { first_attr: to.attrs.len() as u32, ..from.nodes[idx] };
            to.attrs.extend_from_slice(from.attrs_of(idx));
        }
        for &c in &node.children {
            self.copy(doc, file, c, Some(new));
        }
    }

    fn push(&mut self, kind: NodeKind, pos: rf_markup::Pos, parent: Option<usize>) -> usize {
        let i = self.out.nodes.len();
        self.out.nodes.push(MarkupNode { kind, children: Vec::new(), parent, pos });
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
                && !v.trim_start().starts_with('<')
            {
                match resolve(file, v) {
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
        let path = match resolve(file, src) {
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
        let mut sub = match rf_markup::parse_document_with(&text, self.ui.parse_options()) {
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
        let remote = file.is_some_and(is_url);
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
        let out = Document { spans: doc.spans.as_ref().map(|_| Default::default()), ..Document::default() };
        let mut x = Expander { ui: self, out, included_sheets: Vec::new(), files: Vec::new(), chain, notes: Vec::new() };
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
        for n in notes {
            let (event, payload) = match &n.error {
                None => ("load", n.path.clone()),
                Some(e) => ("error", format!("{}: {e}", n.path)),
            };
            self.queue_action(crate::Action { name: n.name.into(), event, node: root, target: root, payload: Value::String(payload.into()), ..Default::default() });
        }
        let chain = self.assets.chain.clone();
        for node in std::mem::take(&mut self.assets.new_includes) {
            let Some(path) = self.ctx.get_set(node, atoms::SRC).and_then(Value::as_str).map(str::to_string) else { continue };
            if path.is_empty() || self.ctx.node(node).is_none() {
                continue;
            }
            self.set_loading(node, true);
            match self.assets.fetch(&path, Waiter::Include { node, chain: chain.clone() }) {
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
        let mut doc = rf_markup::parse_document_with(text, self.parse_options()).map_err(|d| d.iter().map(|d| format!("{path}:{d}")).collect::<Vec<_>>().join("; "))?;
        self.take_components(&mut doc, Some(path)).map_err(|d| d.iter().map(|d| format!("{path}:{d}")).collect::<Vec<_>>().join("; "))?;
        let mut chain = self.assets.chain.clone();
        chain.push(path.to_string());
        self.assets.chain = chain;
        let (doc, _files, notes) = self.expand_includes(doc, Some(path));
        let doc = Arc::new(doc);
        let (mut errors, mut created, mut roots) = (Vec::new(), Vec::new(), Vec::new());
        for r in doc.roots.clone() {
            if let NodeKind::Element { .. } = doc.nodes[r].kind
                && let Some(n) = self.build_element(&doc, r, &mut errors, &mut created)
            {
                roots.push(n);
            }
        }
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
        self.markup_sheets(format!("include:{:x}", parent.0), doc.stylesheets.clone(), Some(path), parent);
        self.finish_includes(parent, notes);
        Ok(())
    }

    // ---- stylesheets -------------------------------------------------------------

    /// The stylesheets of markup (from `<style>` and `<link>`) into slot
    /// `slot`. Without links this is a plain merge (as it always was).
    pub(crate) fn markup_sheets(&mut self, slot: String, sheets: Vec<Stylesheet>, file: Option<&str>, owner: NodeId) {
        if sheets.is_empty() {
            return;
        }
        if sheets.iter().all(|s| s.imports.is_empty()) {
            let mut merged = Stylesheet::default();
            for s in &sheets {
                merged.append(s, file);
            }
            self.put_stylesheet(&slot, merged);
            return;
        }
        let src = SheetSource { referrer: file.map(str::to_string), sheets, owner: Some(owner), ..Default::default() };
        self.assets.sheets.insert(slot.clone(), src);
        self.assemble(&slot);
    }

    /// A stylesheet given in code: with `@import`s it is put together from
    /// files, else it is used as it is.
    pub(crate) fn set_sheet(&mut self, name: &str, sheet: Stylesheet) {
        if sheet.imports.is_empty() {
            self.assets.sheets.remove(name);
            self.put_stylesheet(name, sheet);
            return;
        }
        self.assets.sheets.insert(name.to_string(), SheetSource { sheets: vec![sheet], ..Default::default() });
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
        let import = rf_markup::Import { href: path, ..Default::default() };
        let sheet = Stylesheet { imports: vec![import], ..Default::default() };
        self.assets.sheets.insert(name.to_string(), SheetSource { sheets: vec![sheet], ..Default::default() });
        self.assemble(name);
        Ok(())
    }

    /// Put slot `slot` together from its parts and use it.
    pub(crate) fn assemble(&mut self, slot: &str) {
        let Some(mut src) = self.assets.sheets.remove(slot) else { return };
        let mut out = Stylesheet::default();
        let mut stack = Vec::new();
        let mut files = Vec::new();
        let (sheets, referrer) = (std::mem::take(&mut src.sheets), src.referrer.clone());
        for sheet in &sheets {
            self.add_sheet(slot, &mut src, sheet, referrer.as_deref(), &mut stack, &mut out, &mut files);
        }
        src.sheets = sheets;
        self.assets.sheets.insert(slot.to_string(), src);
        self.put_stylesheet(slot, out);
        for f in super::unique(files) {
            self.watch_file(&f, Use::Sheet(slot.to_string()));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_sheet(&mut self, slot: &str, src: &mut SheetSource, sheet: &Stylesheet, referrer: Option<&str>, stack: &mut Vec<String>, out: &mut Stylesheet, files: &mut Vec<String>) {
        for imp in &sheet.imports {
            let path = match resolve(referrer, &imp.href) {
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
                None => match self.assets.fetch(&path, Waiter::Sheet(slot.to_string())) {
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
                    let (part, diags) = rf_markup::parse_stylesheet_with(&t, self.parse_options());
                    for d in diags {
                        self.assets_warn(at(Some(&path), d.pos, d.message));
                    }
                    self.link_done(src, imp, &path, None);
                    stack.push(path.clone());
                    self.add_sheet(slot, src, &part, Some(&path), stack, out, files);
                    stack.pop();
                }
                Err(e) => {
                    self.assets_warn(at(referrer, imp.pos, &e));
                    self.link_done(src, imp, &path, Some(&e));
                }
            }
        }
        out.append(sheet, referrer);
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
            self.queue_action(crate::Action { name: name.as_str().into(), event, node: owner, target: owner, payload: Value::String(payload.into()), ..Default::default() });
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
