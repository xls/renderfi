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
    /// A part inside a native widget: the id the widget gave it (see
    /// `Ui::access_action`). 0 for a real node.
    pub virtual_id: u64,
    /// "button", "textbox", "list", ... (the `role` keywords).
    pub role: String,
    /// Accessible name: `label`, a label next to it, or (leaf-like roles
    /// only) the text inside.
    pub name: String,
    /// Read after the name: the text of the node named by `described-by`
    /// (an error message, a hint). Empty when there is none.
    pub description: String,
    /// For text fields: the current text.
    pub value: Option<String>,
    /// A text field with more than one line (a textarea).
    pub multiline: bool,
    /// Where it is on screen: window coordinates (logical px), scrolled
    /// and transformed like the picture (for a node that is turned, the
    /// upright box around it).
    pub bounds: Rect,
    pub focused: bool,
    pub disabled: bool,
    /// Checkboxes, switches, checkable menu items: on or off.
    pub checked: Option<bool>,
    /// Tree items and other items that open: their children show or not.
    pub expanded: Option<bool>,
    /// Tree items: 1 for top-level items, 0 when not set.
    pub level: u32,
    pub selected: bool,
    /// Actions the node supports: "click", "drag", "dismiss", "edit".
    pub actions: Vec<&'static str>,
    pub children: Vec<AccessNode>,
}

impl Ui {
    /// The accessibility tree of the last update (call `update` first).
    pub fn accessibility_tree(&self) -> Option<AccessNode> {
        rf_trace::zone!("ui.accessibility");
        let root = self.ctx.root()?;
        let active = self.active_descendant();
        let node = self.access_role(root).and_then(|r| self.access_node(root, r, active));
        let mut kids = self.access_children(root, node.as_ref().is_some_and(|n| is_leaf(&n.role)), active);
        kids.extend(self.native_access(root)); // the parts inside a native widget (native.rs)
        match node {
            Some(mut n) => {
                n.children = kids;
                Some(n)
            }
            // the root is a plain box: a group around everything
            None => Some(AccessNode {
                node: root,
                virtual_id: 0,
                role: "group".into(),
                name: String::new(),
                description: String::new(),
                value: None,
                multiline: false,
                bounds: self.screen_rect(root).unwrap_or_default(),
                focused: false,
                disabled: false,
                checked: None,
                expanded: None,
                level: 0,
                selected: false,
                actions: Vec::new(),
                children: std::mem::take(&mut kids),
            }),
        }
    }

    /// One line per node, indented: `button "Save" [x y w h] (click)`.
    /// The accessible name of one node, as in [`Ui::accessibility_tree`]
    /// (call `update` first). Empty when it has none.
    pub fn accessible_name(&self, node: NodeId) -> String {
        let role = self.access_role(node).unwrap_or_else(|| "group".into());
        self.access_node(node, role, None).map(|n| n.name).unwrap_or_default()
    }

    pub fn dump_accessibility(&self) -> String {
        fn walk(n: &AccessNode, depth: usize, out: &mut String) {
            let _ = write!(out, "{}{}", "  ".repeat(depth), n.role);
            if !n.name.is_empty() {
                let _ = write!(out, " {:?}", n.name);
            }
            if let Some(v) = &n.value {
                let _ = write!(out, " value={v:?}");
            }
            if !n.description.is_empty() {
                let _ = write!(out, " description={:?}", n.description);
            }
            if n.multiline {
                out.push_str(" multiline");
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
            if n.level > 0 {
                let _ = write!(out, " level={}", n.level);
            }
            if let Some(e) = n.expanded {
                out.push_str(if e { " expanded" } else { " collapsed" });
            }
            if n.selected {
                out.push_str(" selected");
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

    /// The item named by the focused node's `active-descendant`: screen
    /// readers read it as focused.
    fn active_descendant(&self) -> Option<NodeId> {
        let f = self.focused().or(self.editing())?;
        self.own_string(f, atoms::ACTIVE_DESCENDANT).and_then(|id| self.ctx.find_by_id(&id))
    }

    /// The accessible nodes below `node`. Inside a leaf (`in_leaf`), plain
    /// text is left out: it is already the leaf's name or value. Inert
    /// nodes, and nodes outside the active focus scope, are left out.
    fn access_children(&self, node: NodeId, in_leaf: bool, active: Option<NodeId>) -> Vec<AccessNode> {
        let mut out = Vec::new();
        let Some(n) = self.ctx.node(node) else { return out };
        let scope = self.modal_scope();
        for &c in &n.children {
            let visible = self.layout(c).is_some_and(|l| l.style.layout.display != rf_layout::Display::None && !l.is_span && !l.inert);
            let outside = scope.is_some_and(|s| !self.in_scope(c) && !self.ctx.tree().is_ancestor(c, s));
            if !visible || outside {
                continue;
            }
            match self.access_role(c) {
                Some(role) if in_leaf && role == "text" => {}
                Some(role) => {
                    let leaf = is_leaf(&role);
                    if let Some(mut a) = self.access_node(c, role, active) {
                        a.children = self.access_children(c, leaf, active);
                        a.children.extend(self.native_access(c)); // the parts inside a native widget (native.rs)
                        out.push(a);
                    }
                }
                None => out.extend(self.access_children(c, in_leaf, active)),
            }
        }
        out
    }

    fn has_handler(&self, node: NodeId, prop: Atom) -> bool {
        self.handler_of(node, prop).is_some()
    }

    /// The role of `node`, or None if it means nothing on its own.
    fn access_role(&self, node: NodeId) -> Option<String> {
        let explicit = match self.ctx.get_set(node, atoms::ROLE).cloned().or_else(|| self.ctx.type_default(node, atoms::ROLE)) {
            Some(Value::Atom(a)) if a != atoms::AUTO => self.ctx.atom_name(a).map(|s| s.to_string()),
            _ => None,
        };
        match explicit {
            Some(r) if r == "none" => None,
            Some(r) => Some(r),
            None if self.is_type(node, atoms::INPUT) => Some("textbox".into()),
            None if self.is_type(node, atoms::SPLITTER) => Some("splitter".into()),
            None if self.is_type(node, atoms::REPEAT) => Some("list".into()),
            None if self.is_type(node, atoms::SVG) => None, // decorative unless labelled
            None if self.has_handler(node, atoms::ON_CLICK) => Some("button".into()),
            None if self.is_type(node, atoms::TEXT) => Some("text".into()),
            None if self.is_native(node) => Some("group".into()), // native.rs: a group around its parts
            None => None,
        }
    }

    /// A string property, set on the node or a default of its type.
    fn own_string(&self, node: NodeId, p: Atom) -> Option<String> {
        match self.ctx.get_set(node, p).cloned().or_else(|| self.ctx.type_default(node, p)) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.to_string()),
            _ => None,
        }
    }

    /// The translation of the `key` property in the active language, else the `plain` property.
    fn translated(&self, node: NodeId, key: Atom, plain: Atom) -> Option<String> {
        self.own_string(node, key)
            .and_then(|k| self.language.as_ref().and_then(|(_, t)| t.get(&k).cloned()))
            .or_else(|| self.own_string(node, plain))
    }

    /// The accessible node for `node` with its `role` (from `access_role`).
    /// `active`: the focused node's active descendant.
    fn access_node(&self, node: NodeId, role: String, active: Option<NodeId>) -> Option<AccessNode> {
        let l = self.layout(node)?;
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
        let field_text = || {
            let t = self.ctx.get_set(node, atoms::TEXT).and_then(Value::as_str).unwrap_or("");
            if self.is_password(node) { crate::frame::mask_text(t) } else { t.to_string() }
        };
        let value = if is_input { Some(field_text()) } else { self.own_string(node, atoms::VALUE_TEXT) };
        // label-key (translated) or label first. A node with a value is not
        // named by the text inside (that is the value): a label next to it
        // names it, else an input's placeholder. Containers are not named
        // by their contents, only leaf-like roles are.
        let name = self
            .translated(node, atoms::LABEL_KEY, atoms::LABEL)
            .or_else(|| match value {
                Some(_) => self.labelling_sibling(node).or_else(|| if is_input { self.translated(node, atoms::PLACEHOLDER_KEY, atoms::PLACEHOLDER) } else { None }),
                None if named_by_content(&role) => Some(self.text_content(node)),
                None => None,
            })
            .unwrap_or_default();
        let checked = match self.ctx.get_set(node, atoms::CHECKED).cloned().or_else(|| self.ctx.type_default(node, atoms::CHECKED)) {
            Some(Value::Bool(b)) => Some(b),
            _ if matches!(role.as_str(), "checkbox" | "switch" | "radio") => Some(false),
            _ => None,
        };
        let expanded = match self.ctx.get_set(node, atoms::EXPANDED) {
            Some(Value::Atom(a)) if *a == atoms::TRUE => Some(true),
            Some(Value::Atom(a)) if *a == atoms::FALSE => Some(false),
            _ => None,
        };
        let level = match self.ctx.get_set(node, atoms::LEVEL) {
            Some(Value::Int(i)) => (*i).clamp(0, u32::MAX as i64) as u32,
            _ => 0,
        };
        // described-by names a node (an error message) by id; a hidden one says nothing
        let description = self
            .own_string(node, atoms::DESCRIBED_BY)
            .and_then(|id| self.find(&id))
            .filter(|&d| self.layout(d).is_some_and(|l| l.style.layout.display != rf_layout::Display::None))
            .map(|d| self.text_content(d))
            .unwrap_or_default();
        Some(AccessNode {
            node,
            virtual_id: 0,
            role,
            name,
            description,
            value,
            multiline: self.is_textarea(node),
            bounds: self.frame.rect_to_screen(&self.ctx, &self.input.scroll, node, l.rect),
            focused: self.focused() == Some(node) || self.editing() == Some(node) || active == Some(node),
            disabled: self.ctx.get_set(node, atoms::DISABLED) == Some(&Value::Bool(true)),
            checked,
            expanded,
            level,
            selected: self.ctx.get_set(node, atoms::SELECTED) == Some(&Value::Bool(true)),
            actions,
            children: Vec::new(),
        })
    }

    /// The text that labels `node`: the plain text node just before it in a
    /// row, like "Roughness" in `<text>Roughness</text><slider/>`.
    fn labelling_sibling(&self, node: NodeId) -> Option<String> {
        let parent = self.ctx.node(node)?.parent?;
        let row = self.layout(parent).is_some_and(|l| matches!(l.style.layout.flex_direction, rf_layout::FlexDirection::Row | rf_layout::FlexDirection::RowReverse));
        if !row {
            return None;
        }
        let kids = &self.ctx.node(parent)?.children;
        let at = kids.iter().position(|&c| c == node)?;
        let prev = kids[..at].iter().rev().copied().find(|&c| self.layout(c).is_some_and(|l| l.style.layout.display != rf_layout::Display::None))?;
        let is_text = self.is_type(prev, atoms::TEXT) && !self.is_type(prev, atoms::INPUT) && !self.has_handler(prev, atoms::ON_CLICK);
        let t = if is_text { self.text_content(prev) } else { String::new() };
        (!t.is_empty()).then_some(t)
    }

    /// The text shown inside a node: its own and its descendants', in tree
    /// order, translated, joined by spaces. Hidden (`display: none`) parts
    /// are left out. Tests and screen readers read text with this.
    pub fn text_content(&self, node: NodeId) -> String {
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

/// Roles named by the text inside them when they have no label.
/// Containers (lists, menus, toolbars, groups) are not.
fn named_by_content(role: &str) -> bool {
    matches!(role, "button" | "menuitem" | "tab" | "option" | "checkbox" | "switch" | "radio" | "combobox" | "listitem" | "treeitem" | "heading" | "text" | "tooltip" | "link" | "cell")
}

/// Roles read as one item: the text inside is their name or value, so it
/// is not listed again as children.
fn is_leaf(role: &str) -> bool {
    matches!(role, "button" | "menuitem" | "tab" | "listitem" | "treeitem" | "checkbox" | "option" | "switch" | "radio" | "link" | "combobox" | "spinbutton")
}
