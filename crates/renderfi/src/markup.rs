//! Loading markup into the tree.
//!
//! Markup is only another way to call the same API: every element becomes
//! `Context::create`, every attribute `Context::set` (or `Ui::set_style` for
//! `style`). There is no markup-only behaviour to keep in sync.

use crate::data::Template;
use crate::{Diagnostic, Error, Mode, NodeId, Ui, atoms};
use rf_markup::{Attr, AttrValue, Document, NodeKind, Pos};
use std::sync::Arc;

impl Ui {
    /// Parse markup and build its single root element (not attached anywhere).
    /// `<style>` blocks and `<link rel="stylesheet">` files become a
    /// stylesheet named after the new root; `<include src>` files are put in
    /// place (assets/refs.rs). On any error nothing is created and all
    /// problems are returned. Problems with other files are warnings.
    pub fn load_markup(&mut self, src: &str) -> Result<NodeId, Vec<Diagnostic>> {
        self.load_markup_from(src, None)
    }

    /// Like [`Ui::load_markup`], from an asset file. Paths in it are from
    /// the asset root. With a folder as the source the file is watched:
    /// when it (or a file it includes) changes, it is built again and put
    /// in place of the old tree (`AssetEvent::MarkupReplaced`). A URL
    /// returns an `include` node that gets the content when it arrives.
    pub fn load_markup_file(&mut self, path: &str) -> Result<NodeId, Vec<Diagnostic>> {
        let start = Pos { line: 1, col: 1 };
        let path = crate::assets::resolve(None, path).map_err(|e| vec![diag(start, e)])?;
        if !self.assets.is_sync(&path) {
            let node = self.ctx.create(atoms::INCLUDE).map_err(|e| vec![diag(start, e.to_string())])?;
            let _ = self.ctx.set(node, atoms::SRC, path.as_str());
            self.assets.new_includes.push(node);
            self.finish_includes(node, Vec::new());
            return Ok(node);
        }
        let text = self.read_asset(&path).ok_or_else(|| vec![diag(start, format!("{path}: not found in the assets"))])?;
        self.load_markup_from(&String::from_utf8_lossy(&text), Some(&path))
    }

    /// Like [`Ui::load_markup`], for text the app read from the asset
    /// file `file` itself: source positions name the file (the inspector
    /// shows `file:line`, the layout editor writes changes back to it) and
    /// paths in the text are from the asset root. The file is not watched:
    /// for an app that keeps node ids and cannot take a new tree.
    pub fn load_markup_as(&mut self, src: &str, file: &str) -> Result<NodeId, Vec<Diagnostic>> {
        let start = Pos { line: 1, col: 1 };
        let file = crate::assets::resolve(None, file).map_err(|e| vec![diag(start, e)])?;
        self.load_markup_with(src, Some(&file), false)
    }

    pub(crate) fn load_markup_from(&mut self, src: &str, file: Option<&str>) -> Result<NodeId, Vec<Diagnostic>> {
        self.load_markup_with(src, file, true)
    }

    /// Build markup. `watch`: build it again when its files change.
    fn load_markup_with(&mut self, src: &str, file: Option<&str>, watch: bool) -> Result<NodeId, Vec<Diagnostic>> {
        let _start = rf_trace::startup::span("markup");
        rf_trace::zone!("load.markup");
        let in_file = |mut d: Vec<Diagnostic>| {
            if let Some(f) = file {
                d.iter_mut().for_each(|d| d.message = format!("{f}: {}", d.message));
            }
            d
        };
        rf_trace::zone!(step = "load.parse");
        let mut doc = rf_markup::parse_document_with(src, self.markup_options()).map_err(in_file)?;
        if doc.html {
            self.use_html_preset(); // <link rel="preset" href="html"> (html.rs)
        }
        if doc.bindings {
            self.set_html_bindings();
        }
        for w in std::mem::take(&mut doc.warnings) {
            let f = file.map(|f| format!("{f}: ")).unwrap_or_default();
            self.frame.warn(format!("{f}{w}"));
        }
        // <component> elements and <link rel="component"> (component.rs)
        rf_trace::zone!(step => "load.components");
        let replacing = self.scripts.replacing.take();
        self.fresh(|ui| ui.take_components(&mut doc, file)).map_err(in_file)?;
        // the document's own script sections (script.rs): checked now,
        // loaded before the tree is built
        let blocks = std::mem::take(&mut doc.scripts);
        let old_root = replacing.filter(|&r| self.scripts.has_root(r));
        let pending = if blocks.is_empty() { Vec::new() } else { self.prepare_scripts(blocks, file, doc.html || self.html_preset(), None).map_err(in_file)? };
        self.assets.new_includes.clear();
        self.sandbox.depth = 0;
        let (doc, files, notes, problems) = self.expand_includes(doc, file);
        if !problems.is_empty() {
            return Err(in_file(problems));
        }
        let doc = Arc::new(doc);
        self.note_markup_text(&doc, src, file);
        let roots: Vec<usize> = doc.roots.iter().copied().filter(|&i| matches!(doc.nodes[i].kind, NodeKind::Element { .. })).collect();
        if roots.len() != 1 {
            let pos = roots.get(1).map_or(Pos { line: 1, col: 1 }, |&i| doc.nodes[i].pos);
            return Err(in_file(vec![diag(pos, format!("markup must have exactly one root element, found {}; wrap them in <box>", roots.len()))]));
        }
        let scripts = (!pending.is_empty() || old_root.is_some()).then(|| self.start_scripts(pending, None, old_root.unwrap_or_default(), None));
        let mut errors = Vec::new();
        let mut created = Vec::new();
        rf_trace::zone!(step => "load.build");
        let root = self.fresh(|ui| ui.build_element(&doc, roots[0], &mut errors, &mut created));
        rf_trace::zone!(step => "load.sheets");
        if root.is_none() && errors.is_empty() {
            let mode = self.mode().name();
            errors.push(diag(doc.nodes[roots[0]].pos, format!("the root element is debug-only or editor-only and the mode is {mode}: nothing to build; put the attribute on an element inside the root")));
        }
        match root {
            Some(root) if errors.is_empty() => {
                if self.html.is_some() {
                    self.html_page_built(); // what needs the whole page: datalists (html_elements.rs)
                }
                self.markup_sheets(sheet_name(root), doc.stylesheets.clone(), file, root);
                if let Some(f) = file.filter(|f| watch && self.assets.is_sync(f)) {
                    // hot reload (assets/watch.rs)
                    self.assets.markup.insert(root, f.to_string());
                    for p in std::iter::once(f.to_string()).chain(files) {
                        self.watch_file(&p, crate::assets::Use::Markup(root));
                    }
                }
                let saved = std::mem::take(&mut self.assets.chain);
                self.assets.chain = file.map(|f| vec![f.to_string()]).unwrap_or_default();
                self.finish_includes(root, notes);
                self.assets.chain = saved;
                if let Some(st) = scripts {
                    self.scripts_built(st, root);
                    if replacing.is_none() {
                        self.scripts_ready();
                    } // (else when the new tree is in place: replace_tree)
                }
                Ok(root)
            }
            _ => {
                // all or nothing
                for n in created {
                    let _ = self.ctx.destroy(n);
                }
                self.assets.new_includes.clear();
                if let Some(st) = scripts {
                    self.scripts_failed(st);
                }
                Err(in_file(errors))
            }
        }
    }

    /// Hot reload: build `src`, and if it loads, put it in place of `old`
    /// (same parent position, root status kept). On errors `old` stays.
    pub fn reload_markup(&mut self, old: NodeId, src: &str) -> Result<NodeId, Vec<Diagnostic>> {
        // script sections of the old tree go on in the new one (script.rs)
        self.scripts.replacing = Some(old);
        let new = self.load_markup(src);
        self.scripts.replacing = None;
        let new = new?;
        self.replace_tree(old, new);
        Ok(new)
    }

    /// Build the file of a root from `load_markup_file` again (it changed).
    pub(crate) fn reload_markup_file(&mut self, old: NodeId) {
        let Some(path) = self.assets.markup.get(&old).cloned() else { return };
        if self.ctx.node(old).is_none() {
            self.assets.markup.remove(&old);
            return;
        }
        let Some(text) = self.read_asset(&path) else { return };
        self.scripts.replacing = Some(old);
        let loaded = self.load_markup_from(&String::from_utf8_lossy(&text), Some(&path));
        self.scripts.replacing = None;
        match loaded {
            Ok(new) => {
                self.replace_tree(old, new);
                self.assets.markup.remove(&old);
                self.asset_event(crate::AssetEvent::MarkupReplaced { path, old, new });
            }
            Err(diags) => {
                for d in diags {
                    self.assets_warn(format!("{}:{}: {}", path, d.pos, d.message.trim_start_matches(&format!("{path}: "))));
                }
            }
        }
    }

    /// Put `new` in place of `old` and destroy `old`.
    fn replace_tree(&mut self, old: NodeId, new: NodeId) {
        let parent = self.ctx.node(old).and_then(|n| n.parent);
        let was_root = self.ctx.root() == Some(old);
        if let Some(p) = parent {
            let siblings = self.ctx.node(p).map(|n| n.children.clone()).unwrap_or_default();
            let _ = self.ctx.append_child(p, new);
            // move the new node to the old one's position
            let idx = siblings.iter().position(|&c| c == old).unwrap_or(siblings.len());
            for &after in &siblings[idx + 1..] {
                let _ = self.ctx.append_child(p, after);
            }
        }
        if was_root {
            let _ = self.ctx.set_root(new);
        }
        self.remove_stylesheet(&sheet_name(old));
        let _ = self.ctx.destroy(old);
        if !self.scripts.is_empty() {
            self.scripts_ready(); // the scripts of the new tree: it is in place now
        }
    }

    /// The children of markup node `i` as a template: its elements and its
    /// text (`<b>{item.name}</b>: {item.value}`; space alone makes no
    /// node). When its markup was just read, one row is built and thrown
    /// away, to report template errors at load time ([`Ui::fresh`]).
    fn template_of(&mut self, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>) -> Arc<Template> {
        let children: Vec<usize> = doc.nodes[i].children.clone();
        let host = self.template_host(doc, i);
        let (doc, children, lazy) = &self.lazy_template(doc, i, children);
        let mut template = Template::new(&mut self.data.parts, doc, children.clone(), self.sandbox.building.map(|b| b.doc), host);
        template.outer = self.data.outer_scope();
        let template = Arc::new(template);
        // (a component that uses itself: its template was checked once,
        // and a row of it here would build the next one, without end)
        if self.data.fresh == 0 || *lazy {
            return template;
        }
        let mut check = Vec::new();
        for n in self.instantiate(&template, "item.check", &mut check) {
            let _ = self.ctx.destroy(n);
        }
        errors.extend(check);
        template
    }

    pub(crate) fn build_element(&mut self, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        let mnode = &doc.nodes[i];
        let NodeKind::Element { tag, .. } = &mnode.kind else { return None };
        if self.sandbox.depth >= rf_markup::MAX_DEPTH {
            // (the parser checks each file; includes and rows add up)
            errors.push(diag(mnode.pos, format!("elements are nested more than {} deep", rf_markup::MAX_DEPTH)));
            return None;
        }
        // a sandboxed document: is the element allowed, is there room for it?
        if self.sandbox.building.is_some()
            && let Some(why) = self.document_node(Some(tag))
        {
            errors.push(diag(mnode.pos, why));
            return None;
        }
        self.sandbox.depth += 1;
        let first_error = errors.len();
        let node = self.build_element_inner(doc, i, errors, created);
        self.sandbox.depth -= 1;
        if errors.len() > first_error
            && mnode.site != 0
            && doc.nodes[i].parent.is_none_or(|p| doc.nodes[p].site != mnode.site)
            && let Some(site) = crate::open_component::site_text(doc, i)
        {
            // problems inside a component name its use too
            errors[first_error..].iter_mut().for_each(|d| d.message = format!("{} ({site})", d.message));
        }
        node
    }

    fn build_element_inner(&mut self, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        let mnode = &doc.nodes[i];
        let NodeKind::Element { tag, attrs } = &mnode.kind else { return None };
        // `debug-only` and `editor-only`: in another mode the element and
        // everything inside it are not made at all
        let mode = self.ctx.mode();
        let only = |a: &rf_markup::Attr| match (a.name.as_str(), &a.value) {
            (_, AttrValue::String(v)) if v == "false" => None,
            ("debug-only", _) => Some(Mode::Debug),
            ("editor-only", _) => Some(Mode::Editor),
            _ => None,
        };
        if attrs.iter().filter_map(only).any(|wanted| !mode.fits(wanted)) {
            return None;
        }
        // (the HTML preset: a bare `<text>` is text, as loose text is: a
        // piece of the line it is in, which selectors do not see)
        if let Some((c, text)) = self.html_bare_text(doc, i) {
            let piece = self.ctx.intern(crate::html::ANONYMOUS_SPAN);
            return self.text_child(piece, text, doc, c, errors, created);
        }
        // (the HTML preset makes some inputs widgets of rf-widgets, html.rs)
        let mut placeholder = None;
        let made = match self.html.is_some().then(|| self.html_type(tag, attrs)).transpose() {
            Ok(t) => t.flatten().unwrap_or(tag.as_str()),
            // an HTML page without the widgets loads: the control is a
            // text field (an input) or an inline element, with a warning
            Err(why) if self.html_preset() && self.sandbox.building.is_none() => {
                let what = if tag == "input" {
                    "a text field"
                } else {
                    placeholder = self.html_unknown_element(tag, true);
                    "an inline element, like a span"
                };
                self.frame.warn(format!("{}: {why}; it is {what} now", mnode.pos));
                tag.as_str()
            }
            Err(why) => {
                errors.push(diag(mnode.pos, why));
                return None;
            }
        };
        let node = match placeholder.map_or_else(|| self.ctx.create(made), Ok) {
            Ok(n) => n,
            Err(_) if self.components.open(tag).is_some() => {
                errors.push(diag(mnode.pos, format!("<{tag}> uses itself here with nothing that ends it; a component can use itself only inside a <show> or a <repeat>")));
                return None;
            }
            Err(e) => {
                let file = doc.file_of(i).map(|f| format!("{f}: ")).unwrap_or_default();
                let unknown = matches!(e, Error::UnknownType { .. });
                let why = match (self.missing_elements.get(tag.as_str()), e) {
                    (Some(note), _) => format!(": {note}"),
                    (None, Error::UnknownType { nearest: Some(n), .. }) => format!("; did you mean '{n}'?"),
                    (None, _) => String::new(),
                };
                // an HTML page: an element that neither HTML nor the app
                // knows is inline, like a span, as in a browser
                // (HTMLUnknownElement); the page loads, with a warning
                match unknown.then(|| self.html_unknown_element(tag, false)).flatten() {
                    Some(n) => {
                        self.frame.warn(format!("{}: {file}unknown element <{tag}>{why}; it is an inline element, like a span", mnode.pos));
                        n
                    }
                    None => {
                        errors.push(diag(mnode.pos, format!("{file}unknown element <{tag}>{why}")));
                        return None;
                    }
                }
            }
        };
        created.push(node);
        // (an element the HTML preset made as another type, `<input
        // type="date">` as a `date-picker`: page selectors find it by
        // its HTML name too, `input`)
        if made != tag.as_str() {
            let alias = self.ctx.intern(tag);
            let _ = self.ctx.set_alias(node, alias);
        }
        self.note_source(node, doc, i);
        self.note_site(node, doc, i);
        if self.html_preset() && tag == "br" {
            // the HTML preset: a line break is a span whose text is a new line
            let _ = self.ctx.set(node, atoms::TEXT, "\n");
        } else if self.html_preset() && tag == "wbr" {
            // and a place where the line may break: a zero width space
            let _ = self.ctx.set(node, atoms::TEXT, "\u{200B}");
        }
        if let Some(r) = self.components.record.as_mut() {
            r.push((i, node)); // a component's prototype is being built (component.rs)
        }
        if let Some(b) = self.sandbox.building {
            // the container is the host: the document's own CSS styles the node
            let _ = self.ctx.set_host(node, b.doc);
        }
        if self.is_type(node, atoms::INCLUDE) {
            self.assets.new_includes.push(node); // loaded later (assets/refs.rs)
        }
        let first_error = errors.len();
        let is_repeat = self.is_type(node, atoms::REPEAT);
        let is_show = !is_repeat && self.is_type(node, atoms::SHOW);
        // A `<show>` or a `<repeat>` with no class, id or style (and not a
        // virtual list) is no element at all: no box, and selectors do not
        // see it (`El::is_structural`), as a condition or a list of React.
        // With one of those it is a real element, a box of its own.
        if (is_show || is_repeat) && !attrs.iter().any(|a| makes_element(&a.name)) {
            let _ = self.ctx.set(node, atoms::DISPLAY, "contents");
        }
        if is_show && self.components.record.is_none() {
            self.data.show_in_work = Some(node);
        }
        let mut each = None;
        let ty = self.ctx.node(node).map_or(rf_core::TypeId(0), |n| n.ty);
        let waiting = self.components.is_waiting(ty);
        let has_elements = mnode.children.iter().any(|&c| matches!(doc.nodes[c].kind, NodeKind::Element { .. }));
        // an svg with SVG markup inside: the markup is its picture (html_elements.rs)
        let inline_svg = has_elements && self.is_type(node, atoms::SVG);
        // `width` and `height` of an svg (inline or with `src`) and of an
        // HTML `<img>`, `<video>` or `<canvas>` are hints that CSS wins
        // over (html_elements.rs)
        let size_hints = self.is_type(node, atoms::SVG) || (matches!(tag.as_str(), "img" | "video" | "canvas" | "iframe" | "embed") && self.html_preset());

        let html = self.html_preset();
        let is_svg = html && self.is_type(node, atoms::SVG);
        for a in attrs {
            // an HTML boolean attribute: `disabled=""` and `disabled="disabled"`
            // are `disabled` (React writes them so)
            let flag;
            let a = match &a.value {
                AttrValue::String(v) if html && crate::html_elements::is_boolean_attr(&a.name) && (v.is_empty() || v.eq_ignore_ascii_case(&a.name)) => {
                    flag = Attr { value: AttrValue::Flag, ..a.clone() };
                    &flag
                }
                _ => a,
            };
            if self.sandbox.building.is_some()
                && let Some(why) = self.document_attr(&a.name)
            {
                errors.push(diag(a.pos, why));
                continue;
            }
            if let (AttrValue::Binding(expr), true) = (&a.value, is_repeat && a.name == "each") {
                let path = expr.trim();
                if !crate::data::valid_path(path) {
                    errors.push(diag(a.pos, format!("each={{{expr}}}: a repeat takes the path of a list, like {{scene.objects}}")));
                    continue;
                }
                if let Some(why) = self.document_reads(&[path]) {
                    errors.push(diag(a.pos, why));
                    continue;
                }
                each = Some((self.data.scoped(path), a.pos));
                continue;
            }
            if self.data.fresh > 0 {
                self.check_look_alike(doc, i, a);
            }
            if let AttrValue::Binding(expr) = &a.value {
                // what is between the braces: a path, an expression, `bind
                // path`, or (for on-*) one assignment
                if let Err(why) = self.check_binding(&a.name, expr) {
                    errors.push(diag(a.pos, why));
                    continue;
                }
            }
            // (`viewBox`, `fill` ... of an inline svg are its picture's)
            if inline_svg && self.is_svg_own_attr(node, a) {
                continue;
            }
            if size_hints
                && (a.name == "width" || a.name == "height")
                && let AttrValue::String(v) = &a.value
            {
                self.size_hint(node, &a.name, v);
                continue;
            }
            // (`color="#777"` of an svg: a presentation attribute, which
            // every CSS rule wins over; also with var() or bound to data)
            if is_svg && crate::html_elements::SVG_HINTS.contains(&a.name.as_str()) {
                match &a.value {
                    AttrValue::String(v) => {
                        self.svg_hint(node, &a.name, v);
                        continue;
                    }
                    AttrValue::Binding(expr) => {
                        self.svg_hint(node, &a.name, "");
                        let bound = Attr { name: format!("--svg-hint-{}", a.name), value: AttrValue::Binding(expr.clone()), pos: a.pos };
                        if let Err(e) = self.apply_attr(node, &bound) {
                            errors.push(diag(a.pos, format!("<svg> {}={{..}}: {e}", a.name)));
                        }
                        continue;
                    }
                    AttrValue::Flag => {}
                }
            }
            // the style attribute of an HTML page: a declaration that cannot
            // be read is left out with a warning, as in a browser
            if html
                && a.name == "style"
                && let AttrValue::String(v) = &a.value
            {
                if let Err(e) = self.apply_style(node, v, Some(tag)) {
                    self.frame.warn(format!("<{tag}> style=\"{v}\": {e}; it is left out"));
                }
                continue;
            }
            // what HTML writes another way (html_elements.rs)
            match self.html_attr(node, tag, a) {
                Some(Ok(())) => continue,
                // (an HTML page loads: a value that cannot be read is left out)
                Some(Err(why)) if html && self.sandbox.building.is_none() => {
                    self.frame.warn(format!("<{tag}>: {why}; the attribute is left out"));
                    continue;
                }
                Some(Err(why)) => {
                    errors.push(diag(a.pos, why));
                    continue;
                }
                None => {}
            }
            match self.apply_attr(node, a) {
                // a component whose file is loading: its props come with it
                Err(Error::UnknownProperty { .. }) if waiting => self.components.stash(node, a),
                // an HTML page: an attribute the engine does not know is left
                // out with a warning (pages carry many), not an error
                Err(e @ Error::UnknownProperty { .. }) if self.html_preset() && self.sandbox.building.is_none() => {
                    let why = self.explain_attr_error(&a.name, &e);
                    self.frame.warn(format!("<{tag}>: {why}; it is left out (data-* and aria-* attributes are kept)"));
                }
                // an HTML page: a value that cannot be read is left out
                // with a warning too (`tabindex="x"`, `width="wide"`)
                Err(e) if html && !matches!(e, Error::UnknownProperty { .. }) => {
                    let why = self.explain_attr_error(&a.name, &e);
                    let v = match &a.value {
                        AttrValue::String(v) => format!("=\"{v}\""),
                        AttrValue::Binding(b) => format!("={{{b}}}"),
                        AttrValue::Flag => String::new(),
                    };
                    self.frame.warn(format!("<{tag}> {}{v}: {why}; it is left out", a.name));
                }
                Err(e) => errors.push(diag(a.pos, self.explain_attr_error(&a.name, &e))),
                Ok(()) => {}
            }
        }
        // an HTML canvas is 300 x 150 by default: its `width` and `height`
        // attributes are 300 and 150 when they are not given (HTML)
        if html && tag == "canvas" {
            for (name, v) in [("width", "300"), ("height", "150")] {
                if !attrs.iter().any(|a| a.name == name) {
                    self.size_hint(node, name, v);
                }
            }
        }

        if let Some(f) = doc.file_of(i).filter(|_| doc.files.len() > 1) {
            // problems in an included file name the file
            errors[first_error..].iter_mut().for_each(|d| d.message = format!("{f}: {}", d.message));
        }

        if is_repeat {
            // the children are a template, built once per row of the list
            let Some((Some(path), _)) = each else {
                let pos = each.map_or(mnode.pos, |e| e.1);
                errors.push(diag(pos, "<repeat> needs each={list.path} (a data path)".into()));
                return Some(node);
            };
            let template = self.template_of(doc, i, errors);
            self.add_repeat(node, &path, template);
            return Some(node);
        }

        if is_show && self.components.record.is_none() {
            // the children are a template, built while `when` is true
            let children: Vec<usize> = mnode.children.clone();
            let host = self.template_host(doc, i);
            let (doc, children, lazy) = &self.lazy_template(doc, i, children);
            let template = Arc::new(Template::new(&mut self.data.parts, doc, children.clone(), self.sandbox.building.map(|b| b.doc), host));
            // (a component that uses itself is not built for the check: see `template_of`)
            let fresh = if *lazy { std::mem::take(&mut self.data.fresh) } else { self.data.fresh };
            self.add_show(node, template, errors);
            self.data.fresh = fresh;
            return Some(node);
        }
        if is_show {
            self.sync_show(node); // in a component template: the children are hidden
        }

        if !self.data.template_types.is_empty() && self.ctx.node(node).is_some_and(|n| self.data.template_types.contains(&n.ty)) {
            // the children are a template that a widget builds per row
            let template = self.template_of(doc, i, errors);
            self.add_template(node, template);
            return Some(node);
        }

        let has_text = self.ctx.type_info(node).is_some_and(|t| t.property(atoms::TEXT).is_some());
        if inline_svg {
            self.inline_svg(doc, i, node, errors);
        } else if has_text && has_elements {
            // rich text: every piece of text becomes a span child, in document
            // order; spans nest (`<b>bold <i>both</i></b>`); other elements
            // are boxes that flow in the text
            let boxes = !self.is_type(node, atoms::INPUT);
            for &c in &mnode.children {
                let mut children = Vec::new();
                match &doc.nodes[c].kind {
                    // (with the HTML preset loose text is no element: an
                    // anonymous piece, which selectors do not see)
                    NodeKind::Text(t) => children.extend(self.text_child(if self.html_preset() { self.ctx.intern(crate::html::ANONYMOUS_SPAN) } else { atoms::SPAN }, t, doc, c, errors, created)),
                    NodeKind::Element { .. } => children.extend(self.build_element(doc, c, errors, created)),
                };
                for child in children {
                    if !boxes && !self.is_type(child, atoms::SPAN) {
                        errors.push(diag(doc.nodes[c].pos, format!("only <span>, <b> and <code> can be inside <{tag}>")));
                    }
                    let _ = self.ctx.append_child(node, child);
                }
            }
        } else if has_text {
            let mut text = String::new();
            let mut dynamic = false;
            for &c in &mnode.children {
                match &doc.nodes[c].kind {
                    NodeKind::Text(t) => {
                        if !text.is_empty() {
                            text.push(' ');
                        }
                        text.push_str(t);
                        dynamic |= doc.nodes[c].dynamic;
                        if let Some(r) = self.components.record.as_mut() {
                            r.push((c, node));
                        }
                    }
                    NodeKind::Element { tag: ctag, .. } => {
                        errors.push(diag(doc.nodes[c].pos, in_file_of(doc, c, format!("<{tag}> holds text only; <{ctag}> cannot be inside it"))));
                    }
                }
            }
            if dynamic {
                // `Hello {user.name}`: the text follows the signals
                if let Err(why) = self.bind_markup_text(node, &text) {
                    errors.push(diag(mnode.pos, in_file_of(doc, i, why)));
                }
            } else if !text.is_empty() {
                let _ = self.ctx.set(node, atoms::TEXT, text);
            }
        } else if self.html_block(node) {
            // text and inline elements in an HTML block flow in lines (html.rs)
            self.html_children(doc, i, node, errors, created);
        } else {
            self.build_children(doc, i, node, errors, created);
        }
        if self.components.is_defined(ty) {
            self.component_attach(node); // its template, with these children in its slots
        }
        if self.html_preset() {
            self.html_built(doc, i, node); // a select's option, a picture's source ... (html_elements.rs)
        }
        Some(node)
    }

    /// Build the children of container element `i` into `node`: loose text
    /// becomes a text node of its own.
    pub(crate) fn build_children(&mut self, doc: &Arc<Document>, i: usize, node: NodeId, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) {
        for &c in &doc.nodes[i].children {
            let child = match &doc.nodes[c].kind {
                // space between elements only matters inside text
                NodeKind::Text(t) if t.trim().is_empty() => continue,
                NodeKind::Text(t) => self.text_child(atoms::TEXT, t, doc, c, errors, created),
                NodeKind::Element { .. } => self.build_element(doc, c, errors, created),
            };
            if let Some(child) = child {
                let _ = self.ctx.append_child(node, child);
            }
        }
    }

    /// Set one attribute of markup on `node`: `style` is CSS declarations,
    /// a flag is `true`, `{path}` is a data binding (`item.*` resolved).
    pub(crate) fn apply_attr(&mut self, node: NodeId, a: &Attr) -> Result<(), Error> {
        let r = self.apply_attr_value(node, a);
        // (a text bound before `password`: its signals are secret now)
        if a.name == "password" {
            self.secret_text(node);
        }
        r
    }

    fn apply_attr_value(&mut self, node: NodeId, a: &Attr) -> Result<(), Error> {
        match &a.value {
            AttrValue::String(v) if a.name == "style" => self.set_style(node, v),
            // `--gap="8px"`: a custom property of the node's own style
            AttrValue::String(v) if a.name.starts_with("--") => self.set_css_var(node, &a.name, Some(v)),
            AttrValue::String(v) => self.ctx.set(node, a.name.as_str(), v.as_str()),
            // (`<div data-open>`: "", as in HTML; a bound true is "true")
            AttrValue::Flag if a.name.starts_with("data-") => self.ctx.set(node, a.name.as_str(), ""),
            // (`<div contenteditable>`: a flag on a property that takes text is "")
            AttrValue::Flag => self.ctx.set(node, a.name.as_str(), true).or_else(|e| match e {
                Error::TypeMismatch { .. } => self.ctx.set(node, a.name.as_str(), ""),
                e => Err(e),
            }),
            // a handler: the action name is the assignment, run by the UI
            // itself (`Ui::run_signal_handlers`); no action goes to the app
            AttrValue::Binding(expr) if self.is_handler(&a.name, expr) => {
                let name = format!("{{{}}}@{}", expr.trim(), self.data.scope().unwrap_or(""));
                self.ctx.set(node, a.name.as_str(), name)
            }
            AttrValue::Binding(expr) => self.bind_scoped(node, &a.name, expr, None),
        }
    }

    /// Is `name={text}` a handler that writes a signal (`on-click={open =
    /// !open}`)? An `on-*` attribute with an assignment is. Any other value
    /// in braces is a binding: `on-click={item.action}` binds the name of
    /// the action to a signal.
    pub(crate) fn is_handler(&mut self, name: &str, text: &str) -> bool {
        name.starts_with("on-") && crate::expr::is_assignment(text)
    }

    /// Warn about an attribute that looks like a binding but is not one:
    /// `on-click="{open = !open}"` (in quotes: the name of an action, and
    /// a name in braces does nothing), `class="{a}"` (in quotes: text),
    /// `on-click={open == true}` (a comparison: true or false is the
    /// name of the action). Only when markup loads ([`Ui::fresh`]).
    fn check_look_alike(&mut self, doc: &Document, i: usize, a: &Attr) {
        let at = || format!("{}{}", doc.file_of(i).map(|f| format!("{f}:")).unwrap_or_default(), a.pos);
        match &a.value {
            AttrValue::String(v) if !a.name.starts_with("data-") && !a.name.starts_with("aria-") => {
                let Some(inner) = v.trim().strip_prefix('{').and_then(|r| r.strip_suffix('}')) else { return };
                let why = if a.name.starts_with("on-") {
                    "in quotes it is the name of an action, and an action name in braces does nothing"
                } else if crate::expr::Expr::parse(inner, false).is_ok() {
                    "in quotes it is text, not a binding"
                } else {
                    return;
                };
                self.frame.warn(format!("{}: {}=\"{v}\": {why}; write {}={{{}}} without the quotes", at(), a.name, a.name, inner.trim()));
            }
            AttrValue::Binding(b) if a.name.starts_with("on-") && !crate::expr::is_assignment(b) && self.signals.exprs.get(b.trim(), crate::expr::Form::Value).is_ok_and(|e| e.compares()) => {
                self.frame.warn(format!("{}: {}={{{}}}: a comparison gives true or false as the name of the action; to write a signal, use one '='", at(), a.name, b.trim()));
            }
            _ => {}
        }
    }

    /// Check what is between the braces of `name={...}`, before anything
    /// is bound: it parses, `item` has a row, and a document that is not
    /// trusted may read and write the paths.
    fn check_binding(&mut self, name: &str, text: &str) -> Result<(), String> {
        use crate::expr::Form;
        let text = text.trim();
        let at = |why: String| format!("{name}={{{text}}}: {why}");
        if self.is_handler(name, text) {
            let e = self.signals.exprs.get(text, Form::Handler).map_err(|e| at(e.to_string()))?;
            let target = e.assign.as_deref().unwrap_or("");
            if self.data.scoped(target).is_none() || e.names.iter().any(|n| self.data.scoped(n).is_none()) {
                return Err(at("item.* only works inside <repeat each={...}>".into()));
            }
            if target.starts_with("env.") && !crate::locales::is_locale_signal(target) {
                return Err(at(format!("'{target}' is read-only: the env.* signals are written by renderfi")));
            }
            let names: Vec<&str> = e.names.iter().map(|n| &**n).collect();
            if let Some(why) = self.document_reads(&names).or_else(|| self.document_writes(target)) {
                return Err(why);
            }
            return Ok(());
        }
        if let Some(path) = text.strip_prefix("bind").filter(|r| r.starts_with(char::is_whitespace)) {
            let path = path.trim();
            if !crate::data::valid_path(path) || path.contains('-') {
                return Err(at("a two-way binding takes the path of a signal, like {bind form.name}".into()));
            }
            if self.data.scoped(path).is_none() {
                return Err(at("item.* only works inside <repeat each={...}>".into()));
            }
            return match self.document_reads(&[path]).or_else(|| self.document_writes(path)) {
                Some(why) => Err(why),
                None => Ok(()),
            };
        }
        let e = self.signals.exprs.get(text, Form::Value).map_err(|e| at(e.to_string()))?;
        if e.names.iter().any(|n| self.data.scoped(n).is_none()) {
            return Err(at("item.* only works inside <repeat each={...}>".into()));
        }
        let names: Vec<&str> = e.names.iter().map(|n| &**n).collect();
        match self.document_reads(&names) {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    /// Bind the text of `node` to a text of markup with bindings
    /// (`Hello {user.name}`). Err: why it cannot be.
    pub(crate) fn bind_markup_text(&mut self, node: NodeId, text: &str) -> Result<(), String> {
        let e = self.signals.exprs.get(text, crate::expr::Form::Text).map_err(|e| format!("{}: {e}", rf_markup::plain_text(text)))?;
        if self.sandbox.building.is_some() {
            let names: Vec<&str> = e.names.iter().map(|n| &**n).collect();
            if let Some(why) = self.document_reads(&names) {
                return Err(why);
            }
        }
        self.bind_text(node, text, None).map_err(|why| format!("{}: {why}", rf_markup::plain_text(text)))
    }

    /// A new node of type `ty` (text or span) holding `text`, the text of
    /// node `i` of `doc`.
    pub(crate) fn text_child(&mut self, ty: rf_core::Atom, text: &str, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        let (idx, pos) = (i, doc.nodes[i].pos);
        if self.sandbox.building.is_some()
            && let Some(why) = self.document_node(None)
        {
            errors.push(diag(pos, why));
            return None;
        }
        match self.ctx.create(ty) {
            Ok(n) => {
                created.push(n);
                if let Some(b) = self.sandbox.building {
                    let _ = self.ctx.set_host(n, b.doc);
                }
                self.note_source(n, doc, i);
                self.note_site(n, doc, i);
                if doc.nodes[i].dynamic && text.contains('{') {
                    if let Err(why) = self.bind_markup_text(n, text) {
                        errors.push(diag(pos, in_file_of(doc, i, why)));
                    }
                } else {
                    let _ = self.ctx.set(n, atoms::TEXT, text);
                }
                if let Some(r) = self.components.record.as_mut() {
                    r.push((idx, n));
                }
                Some(n)
            }
            Err(e) => {
                errors.push(diag(pos, e.to_string()));
                None
            }
        }
    }

    /// Is `node` of type `ty` (or derived from it)?
    pub(crate) fn is_type(&self, node: NodeId, ty: rf_core::Atom) -> bool {
        match (self.ctx.node(node), self.ctx.registry().find(ty)) {
            (Some(n), Some(t)) => self.ctx.registry().is_a(n.ty, t),
            _ => false,
        }
    }

    /// Say why an element type is not there. Markup that uses `<tag>`
    /// then gets `note` in its "unknown element" error. Widget crates
    /// use it for the widgets of Cargo features that are off: `"needs the
    /// rf-widgets feature 'tree-view'"`.
    pub fn explain_missing_element(&mut self, tag: &str, note: &str) {
        self.missing_elements.insert(tag.into(), note.into());
    }

    pub(crate) fn explain_attr_error(&self, name: &str, e: &Error) -> String {
        match e {
            Error::UnknownProperty { nearest: Some(n), .. } => format!("unknown attribute '{name}'; did you mean '{n}'?"),
            Error::UnknownProperty { .. } => format!("unknown attribute '{name}'"),
            Error::TypeMismatch { expected, got, .. } => format!("attribute '{name}': expected a {expected} value, got {got}"),
            other => format!("attribute '{name}': {other}"),
        }
    }
}

/// Stylesheet slot used for a markup root's `<style>` blocks.
fn sheet_name(root: NodeId) -> String {
    format!("markup:{:x}", root.0)
}

/// Does attribute `name` make a `<show>` or a `<repeat>` a real element
/// (a box that selectors see): a class, an id, a style, or the attributes
/// of a virtual list, which places its rows itself.
pub(crate) fn makes_element(name: &str) -> bool {
    matches!(name, "class" | "id" | "style" | "item-size" | "virtual" | "estimate-size")
}

/// `why`, a problem of node `i` of `doc`, with the name of its file
/// first when the document is made of more files (includes).
fn in_file_of(doc: &Document, i: usize, why: String) -> String {
    match doc.file_of(i).filter(|_| doc.files.len() > 1) {
        Some(f) => format!("{f}: {why}"),
        None => why,
    }
}

fn diag(pos: Pos, message: String) -> Diagnostic {
    Diagnostic { pos, message }
}

