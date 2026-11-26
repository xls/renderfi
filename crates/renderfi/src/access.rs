//! The accessibility tree: what screen readers and automation see.
//!
//! Built from the node tree and its properties, the same on every OS. Each
//! platform bridge (AT-SPI on Linux, UIA on Windows, NSAccessibility on macOS
//! and iOS, Android accessibility) only translates this tree. Nodes that
//! mean nothing on their own (plain layout boxes) are left out and their
//! children move up.

use crate::{NodeId, Rect, Ui, Value, atoms};
use rf_core::Atom;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq)]
pub struct AccessNode {
    pub node: NodeId,
    /// "button", "textbox", "list", ... (the `role` keywords).
    pub role: String,
    /// Accessible name: `label`, else the text inside.
    pub name: String,
    /// For text fields: the current text.
    pub value: Option<String>,
    /// Window coordinates (logical px).
    pub bounds: Rect,
    pub focused: bool,
    pub disabled: bool,
    /// Checkboxes, switches, checkable menu items: on or off.
    pub checked: Option<bool>,
    /// Actions the node supports: "click", "drag", "dismiss", "edit".
    pub actions: Vec<&'static str>,
    pub children: Vec<AccessNode>,
}

impl Ui {
    /// The accessibility tree of the last update (call `update` first).
    pub fn accessibility_tree(&self) -> Option<AccessNode> {
        let root = self.ctx.root()?;
        let mut kids = self.access_children(root);
        match self.access_node(root) {
            Some(mut n) => {
                n.children = kids;
                Some(n)
            }
            // the root is a plain box: a group around everything
            None => Some(AccessNode {
                node: root,
                role: "group".into(),
                name: String::new(),
                value: None,
                bounds: self.layout(root).map_or_else(Rect::default, |l| l.rect),
                focused: false,
                disabled: false,
                checked: None,
                actions: Vec::new(),
                children: std::mem::take(&mut kids),
            }),
        }
    }

    /// One line per node, indented: `button "Save" [x y w h] (click)`.
    pub fn dump_accessibility(&self) -> String {
        fn walk(n: &AccessNode, depth: usize, out: &mut String) {
            let _ = write!(out, "{}{}", "  ".repeat(depth), n.role);
            if !n.name.is_empty() {
                let _ = write!(out, " {:?}", n.name);
            }
            if let Some(v) = &n.value {
                let _ = write!(out, " value={v:?}");
            }
            let b = n.bounds;
            let _ = write!(out, " [{} {} {}x{}]", b.x, b.y, b.width, b.height);
            if n.focused {
                out.push_str(" focused");
            }
            if n.disabled {
                out.push_str(" disabled");
            }
            if let Some(c) = n.checked {
                out.push_str(if c { " checked" } else { " unchecked" });
            }
            if !n.actions.is_empty() {
                let _ = write!(out, " ({})", n.actions.join(", "));
            }
            out.push('\n');
            for c in &n.children {
                walk(c, depth + 1, out);
            }
        }
        let mut out = String::new();
        if let Some(t) = self.accessibility_tree() {
            walk(&t, 0, &mut out);
        }
        out
    }

    fn access_children(&self, node: NodeId) -> Vec<AccessNode> {
        let mut out = Vec::new();
        let Some(n) = self.ctx.node(node) else { return out };
        for &c in &n.children {
            let visible = self.layout(c).is_some_and(|l| l.style.layout.display != rf_layout::Display::None && !l.is_span);
            if !visible {
                continue;
            }
            match self.access_node(c) {
                Some(mut a) => {
                    // a node with a name of its own reads as one thing (a button's label text is its name)
                    if !matches!(a.role.as_str(), "button" | "menuitem" | "tab" | "listitem" | "checkbox") || a.name.is_empty() {
                        a.children = self.access_children(c);
                    }
                    out.push(a);
                }
                None => out.extend(self.access_children(c)),
            }
        }
        out
    }

    fn has_handler(&self, node: NodeId, prop: Atom) -> bool {
        self.handler_of(node, prop).is_some()
    }

    /// The accessible node for `node`, or None if it means nothing on its own.
    fn access_node(&self, node: NodeId) -> Option<AccessNode> {
        let l = self.layout(node)?;
        let explicit = match self.ctx.get_set(node, atoms::ROLE).cloned().or_else(|| self.ctx.type_default(node, atoms::ROLE)).as_ref() {
            Some(Value::Atom(a)) if *a != atoms::AUTO => self.ctx.atom_name(*a).map(|s| s.to_string()),
            _ => None,
        };
        let mut actions = Vec::new();
        if self.has_handler(node, atoms::ON_CLICK) {
            actions.push("click");
        }
        if self.has_handler(node, atoms::ON_DRAG) {
            actions.push("drag");
        }
        if self.has_handler(node, atoms::ON_DISMISS) {
            actions.push("dismiss");
        }
        let is_input = self.is_type(node, atoms::INPUT);
        if is_input {
            actions.push("edit");
        }
        let role = match explicit {
            Some(r) if r == "none" => return None,
            Some(r) => r,
            None if is_input => "textbox".into(),
            None if self.is_type(node, atoms::SPLITTER) => "splitter".into(),
            None if self.is_type(node, atoms::REPEAT) => "list".into(),
            None if self.is_type(node, atoms::SVG) => return None, // decorative unless labelled
            None if self.has_handler(node, atoms::ON_CLICK) => "button".into(),
            None if self.is_type(node, atoms::TEXT) => "text".into(),
            None => return None,
        };
        let own = |p: Atom| match self.ctx.get_set(node, p).cloned().or_else(|| self.ctx.type_default(node, p)) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.to_string()),
            _ => None,
        };
        // label-key (translated), else label, else the text inside
        let translated = own(atoms::LABEL_KEY).and_then(|k| self.language.as_ref().and_then(|(_, t)| t.get(&k).cloned()));
        let label = translated.or_else(|| own(atoms::LABEL)).unwrap_or_else(|| self.text_inside(node));
        let value = if is_input { Some(self.ctx.get_set(node, atoms::TEXT).and_then(Value::as_str).unwrap_or("").to_string()) } else { own(atoms::VALUE_TEXT) };
        let checked = match self.ctx.get_set(node, atoms::CHECKED).cloned().or_else(|| self.ctx.type_default(node, atoms::CHECKED)) {
            Some(Value::Bool(b)) => Some(b),
            _ if matches!(role.as_str(), "checkbox" | "switch") => Some(false),
            _ => None,
        };
        Some(AccessNode {
            node,
            role,
            name: if is_input { self.ctx.get_set(node, atoms::PLACEHOLDER).and_then(Value::as_str).unwrap_or("").to_string() } else { label },
            value,
            bounds: l.rect,
            focused: self.focused() == Some(node) || self.editing() == Some(node),
            disabled: self.ctx.get_set(node, atoms::DISABLED) == Some(&Value::Bool(true)),
            checked,
            actions,
            children: Vec::new(),
        })
    }

    /// The text shown inside a node (its own and its descendants', in order).
    fn text_inside(&self, node: NodeId) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            if let Some(l) = self.layout(n)
                && l.style.layout.display == rf_layout::Display::None
            {
                continue;
            }
            if self.is_type(n, atoms::TEXT) && !self.is_type(n, atoms::INPUT) {
                let t = crate::frame::resolve_text(&self.ctx, n, self.language.as_ref().map(|(_, t)| t));
                let rich: String = self.ctx.node(n).map(|x| x.children.iter().filter_map(|&c| self.ctx.get_set(c, atoms::TEXT).and_then(Value::as_str)).collect()).unwrap_or_default();
                let t = if t.is_empty() { rich } else { t.into_owned() };
                if !t.trim().is_empty() {
                    parts.push(t.trim().to_string());
                }
                continue;
            }
            if let Some(x) = self.ctx.node(n) {
                stack.extend(x.children.iter().rev());
            }
        }
        parts.join(" ")
    }
}
