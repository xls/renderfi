//! Loading markup into the tree.
//!
//! Markup is only another way to call the same API: every element becomes
//! `Context::create`, every attribute `Context::set` (or `Ui::set_style` for
//! `style`). There is no markup-only behaviour to keep in sync.

use crate::data::Template;
use crate::{Diagnostic, Error, NodeId, Ui, atoms};
use rf_markup::{AttrValue, Document, NodeKind, Pos};
use std::sync::Arc;

impl Ui {
    /// Parse markup and build its single root element (not attached anywhere).
    /// `<style>` blocks become a stylesheet named after the new root.
    /// On any error nothing is created and all problems are returned.
    pub fn load_markup(&mut self, src: &str) -> Result<NodeId, Vec<Diagnostic>> {
        let doc = Arc::new(rf_markup::parse_document(src)?);
        let roots: Vec<usize> = doc.roots.iter().copied().filter(|&i| matches!(doc.nodes[i].kind, NodeKind::Element { .. })).collect();
        if roots.len() != 1 {
            let pos = roots.get(1).map_or(Pos { line: 1, col: 1 }, |&i| doc.nodes[i].pos);
            return Err(vec![diag(pos, format!("markup must have exactly one root element, found {}; wrap them in <box>", roots.len()))]);
        }
        let mut errors = Vec::new();
        let mut created = Vec::new();
        let root = self.build_element(&doc, roots[0], &mut errors, &mut created);
        match root {
            Some(root) if errors.is_empty() => {
                if !doc.stylesheets.is_empty() {
                    let mut merged = rf_markup::Stylesheet::default();
                    for s in &doc.stylesheets {
                        merged.rules.extend(s.rules.iter().cloned());
                        merged.keyframes.extend(s.keyframes.iter().cloned());
                    }
                    self.put_stylesheet(&sheet_name(root), merged);
                }
                Ok(root)
            }
            _ => {
                // all or nothing
                for n in created {
                    let _ = self.ctx.destroy(n);
                }
                Err(errors)
            }
        }
    }

    /// Hot reload: build `src`, and if it loads, put it in place of `old`
    /// (same parent position, root status kept). On errors `old` stays.
    pub fn reload_markup(&mut self, old: NodeId, src: &str) -> Result<NodeId, Vec<Diagnostic>> {
        let new = self.load_markup(src)?;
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
        Ok(new)
    }

    /// The element children of markup node `i` as a template. One row is
    /// built and thrown away now, to report template errors at load time.
    fn template_of(&mut self, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>) -> Arc<Template> {
        let children: Vec<usize> = doc.nodes[i].children.iter().copied().filter(|&c| matches!(doc.nodes[c].kind, NodeKind::Element { .. })).collect();
        let template = Arc::new(Template { doc: doc.clone(), children });
        let mut check = Vec::new();
        for n in self.instantiate(&template, "item.check", &mut check) {
            let _ = self.ctx.destroy(n);
        }
        errors.extend(check);
        template
    }

    pub(crate) fn build_element(&mut self, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        let mnode = &doc.nodes[i];
        let NodeKind::Element { tag, attrs } = &mnode.kind else { return None };
        let node = match self.ctx.create(tag.as_str()) {
            Ok(n) => n,
            Err(_) => {
                let known: Vec<String> = self.type_names();
                errors.push(diag(mnode.pos, format!("unknown element <{tag}>{}", suggest(tag, &known))));
                return None;
            }
        };
        created.push(node);
        let is_repeat = self.is_type(node, atoms::REPEAT);
        let mut each = None;

        for a in attrs {
            let r = match &a.value {
                AttrValue::Binding(expr) if is_repeat && a.name == "each" => {
                    each = Some((self.data.scoped(expr.trim()), a.pos));
                    continue;
                }
                AttrValue::String(v) if a.name == "style" => self.set_style(node, v),
                AttrValue::String(v) => self.ctx.set(node, a.name.as_str(), v.as_str()),
                AttrValue::Flag => self.ctx.set(node, a.name.as_str(), true),
                AttrValue::Binding(expr) => {
                    let path = expr.trim();
                    if !crate::data::valid_path(path) {
                        errors.push(diag(a.pos, format!("{}={{{expr}}}: a binding is a data path like {{scene.selected}}", a.name)));
                        continue;
                    }
                    let Some(path) = self.data.scoped(path) else {
                        errors.push(diag(a.pos, format!("{{{path}}}: item.* only works inside <repeat each={{...}}>")));
                        continue;
                    };
                    self.bind(node, &a.name, &path)
                }
            };
            if let Err(e) = r {
                errors.push(diag(a.pos, self.explain_attr_error(node, &a.name, &e)));
            }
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

        if !self.data.template_types.is_empty() && self.ctx.node(node).is_some_and(|n| self.data.template_types.contains(&n.ty)) {
            // the children are a template that a widget builds per row
            let template = self.template_of(doc, i, errors);
            self.add_template(node, template);
            return Some(node);
        }

        let has_text = self.ctx.type_info(node).is_some_and(|t| t.property(atoms::TEXT).is_some());
        let is_span = self.is_type(node, atoms::SPAN);
        let has_elements = mnode.children.iter().any(|&c| matches!(doc.nodes[c].kind, NodeKind::Element { .. }));
        if has_text && !is_span && has_elements {
            // rich text: every piece of text becomes a span child, in document
            // order; other elements are boxes that flow in the text
            let boxes = !self.is_type(node, atoms::INPUT);
            for &c in &mnode.children {
                let child = match &doc.nodes[c].kind {
                    NodeKind::Text(t) => self.text_child(atoms::SPAN, t, doc.nodes[c].pos, errors, created),
                    NodeKind::Element { .. } => self.build_element(doc, c, errors, created),
                };
                let Some(child) = child else { continue };
                if !boxes && !self.is_type(child, atoms::SPAN) {
                    errors.push(diag(doc.nodes[c].pos, format!("only <span>, <b> and <code> can be inside <{tag}>")));
                }
                let _ = self.ctx.append_child(node, child);
            }
        } else if has_text {
            let mut text = String::new();
            for &c in &mnode.children {
                match &doc.nodes[c].kind {
                    NodeKind::Text(t) => {
                        if !text.is_empty() {
                            text.push(' ');
                        }
                        text.push_str(t);
                    }
                    NodeKind::Element { tag: ctag, .. } => {
                        errors.push(diag(doc.nodes[c].pos, format!("<{tag}> holds text only; <{ctag}> cannot be inside it")));
                    }
                }
            }
            if !text.is_empty() {
                let _ = self.ctx.set(node, atoms::TEXT, text);
            }
        } else {
            for &c in &mnode.children {
                // loose text inside a container becomes its own text node
                let child = match &doc.nodes[c].kind {
                    // space between elements only matters inside text
                    NodeKind::Text(t) if t.trim().is_empty() => continue,
                    NodeKind::Text(t) => self.text_child(atoms::TEXT, t, doc.nodes[c].pos, errors, created),
                    NodeKind::Element { .. } => self.build_element(doc, c, errors, created),
                };
                if let Some(child) = child {
                    let _ = self.ctx.append_child(node, child);
                }
            }
        }
        Some(node)
    }

    /// A new node of type `ty` (text or span) holding `text`.
    fn text_child(&mut self, ty: rf_core::Atom, text: &str, pos: Pos, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        match self.ctx.create(ty) {
            Ok(n) => {
                created.push(n);
                let _ = self.ctx.set(n, atoms::TEXT, text);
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

    fn type_names(&self) -> Vec<String> {
        let r = self.ctx.registry();
        r.ids().filter_map(|t| r.get(t).and_then(|i| self.ctx.atom_name(i.name))).map(|s| s.to_string()).collect()
    }

    fn explain_attr_error(&self, node: NodeId, name: &str, e: &Error) -> String {
        match e {
            Error::UnknownProperty => {
                let props: Vec<String> = self
                    .ctx
                    .type_info(node)
                    .map(|t| t.props.iter().filter_map(|p| self.ctx.atom_name(p.name)).map(|s| s.to_string()).collect())
                    .unwrap_or_default();
                format!("unknown attribute '{name}'{}", suggest(name, &props))
            }
            other => format!("attribute '{name}': {other}"),
        }
    }
}

/// Stylesheet slot used for a markup root's `<style>` blocks.
fn sheet_name(root: NodeId) -> String {
    format!("markup:{:x}", root.0)
}

fn diag(pos: Pos, message: String) -> Diagnostic {
    Diagnostic { pos, message }
}

/// "; did you mean 'x'?" for the closest name, if it is close enough.
fn suggest(word: &str, options: &[String]) -> String {
    let best = options.iter().map(|o| (edit_distance(word, o), o)).min_by_key(|(d, _)| *d);
    match best {
        Some((d, o)) if d <= 2.max(word.len() / 3) => format!("; did you mean '{o}'?"),
        _ => String::new(),
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, &cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + (ca != cb) as usize).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}
