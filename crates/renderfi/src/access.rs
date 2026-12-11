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
    /// A password field (`password`, `<input type=password>`). Its
    /// `value` never has the real text: it is one mask dot per character,
    /// so a screen reader can say how long it is. Bridges tell it to the
    /// OS (UIA `IsPassword`, AT-SPI `PASSWORD_TEXT`, AX
    /// `AXSecureTextField`), so password managers find the field.
    pub protected: bool,
    /// A text field with `readonly`: it can be read and selected, not
    /// changed.
    pub readonly: bool,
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
    /// An item of a list or a group: how many items the set has, also
    /// those not made (`set-size`, `aria-setsize`; a virtual repeat sets
    /// it on its rows). 0 when not set.
    pub set_size: u32,
    /// Its place in the set, from 1 (`pos-in-set`, `aria-posinset`). 0 when not set.
    pub pos_in_set: u32,
    pub selected: bool,
    /// Actions the node supports: "click", "drag", "dismiss", "edit".
    pub actions: Vec<&'static str>,
    /// Other nodes this one points to: its label, its description, the
    /// nodes it controls. Screen readers also get the other direction
    /// (label for, description for, controlled by) from these.
    pub relations: Vec<(Relation, NodeId)>,
    /// A node that shows text but is not a text field (a terminal): the
    /// caret, in characters of `value` (`caret-offset`).
    pub caret: Option<usize>,
    /// Tables, rows and cells: counts and positions (see [`TableInfo`]).
    pub table: TableInfo,
    /// Scroll bars (and parts of native widgets that have a number): the
    /// value and its range. A screen reader sets it with
    /// [`Ui::access_set_value`].
    pub range: Option<AccessRange>,
    /// A scroll bar or slider that goes up and down (else across).
    pub vertical: bool,
    pub children: Vec<AccessNode>,
}

/// A number with its range (see [`AccessNode::range`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AccessRange {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// How far one step goes (a page for a scroll bar); 0 when not set.
    pub step: f64,
}

/// How a node points to another one (see [`AccessNode::relations`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Relation {
    /// The other node's text names this one: `labelled-by`, or the label
    /// text just before it in a row.
    LabelledBy,
    /// The other node's text describes this one: `described-by`.
    DescribedBy,
    /// This node changes the other one: `controls`.
    Controls,
}

/// The table part of an accessible node. All are None when not set: then
/// a screen reader bridge counts the rows and cells it sees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableInfo {
    /// A table or grid: all its rows and columns, also those not made
    /// (`row-count`, `col-count`).
    pub rows: Option<u32>,
    pub cols: Option<u32>,
    /// A row or cell: its row, from 0 (`row-index`).
    pub row: Option<u32>,
    /// A cell or column header: its column, from 0 (`col-index`).
    pub col: Option<u32>,
}

impl AccessNode {
    /// A node with only these set; the rest is empty.
    pub(crate) fn new(node: NodeId, role: String, bounds: Rect) -> AccessNode {
        AccessNode {
            node,
            virtual_id: 0,
            role,
            name: String::new(),
            description: String::new(),
            value: None,
            multiline: false,
            protected: false,
            readonly: false,
            bounds,
            focused: false,
            disabled: false,
            checked: None,
            expanded: None,
            level: 0,
            set_size: 0,
            pos_in_set: 0,
            selected: false,
            actions: Vec::new(),
            relations: Vec::new(),
            caret: None,
            table: TableInfo::default(),
            range: None,
            vertical: false,
            children: Vec::new(),
        }
    }
}

impl Ui {
    /// The accessibility tree of the last update (call `update` first).
    /// Always `None` without the `accessibility` feature.
    pub fn accessibility_tree(&self) -> Option<AccessNode> {
        if !cfg!(feature = "accessibility") {
            return None;
        }
        rf_trace::zone!("ui.accessibility");
        let root = self.ctx.root()?;
        let active = self.active_descendant();
        let node = self.access_role(root).and_then(|r| self.access_node(root, r, active));
        let kids = self.access_inside(root, node.as_ref().is_some_and(|n| is_leaf(&n.role)), active);
        // the root is a plain box: a group around everything
        let mut n = node.unwrap_or_else(|| AccessNode::new(root, "group".into(), self.screen_rect(root).unwrap_or_default()));
        n.children = kids;
        Some(n)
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
            if let Some(r) = &n.range {
                let _ = write!(out, " range={}..{} at {}", r.min, r.max, r.value);
            }
            if n.vertical {
                out.push_str(" vertical");
            }
            if !n.description.is_empty() {
                let _ = write!(out, " description={:?}", n.description);
            }
            if n.multiline {
                out.push_str(" multiline");
            }
            if n.protected {
                out.push_str(" protected");
            }
            if n.readonly {
                out.push_str(" readonly");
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
        self.access_children_but(node, in_leaf, active, &[])
    }

    /// What is inside `node`: its children, and the parts a native widget
    /// describes (native.rs). Children that a part embeds
    /// (`AccessBuilder::embed`) are inside that part, not after it.
    fn access_inside(&self, node: NodeId, in_leaf: bool, active: Option<NodeId>) -> Vec<AccessNode> {
        let mut parts = self.native_access(node);
        // a scroll container's bars (scrollbar.rs) come after what it shows
        parts.append(&mut self.bar_access(node));
        if parts.is_empty() {
            return self.access_children(node, in_leaf, active);
        }
        let mut embedded = Vec::new();
        self.fill_embeds(&mut parts, active, &mut embedded);
        let mut out = self.access_children_but(node, in_leaf, active, &embedded);
        out.append(&mut parts);
        out
    }

    /// Put the nodes of the embedded children in place of their stand-ins.
    fn fill_embeds(&self, parts: &mut Vec<AccessNode>, active: Option<NodeId>, embedded: &mut Vec<NodeId>) {
        let mut i = 0;
        while i < parts.len() {
            if parts[i].role == crate::native::EMBED {
                let child = parts[i].node;
                embedded.push(child);
                let mut nodes = Vec::new();
                self.access_child(child, false, active, &mut nodes);
                let n = nodes.len();
                parts.splice(i..i + 1, nodes);
                i += n;
            } else {
                self.fill_embeds(&mut parts[i].children, active, embedded);
                i += 1;
            }
        }
    }

    fn access_children_but(&self, node: NodeId, in_leaf: bool, active: Option<NodeId>, skip: &[NodeId]) -> Vec<AccessNode> {
        let mut out = Vec::new();
        let Some(n) = self.ctx.node(node) else { return out };
        for &c in &n.children {
            if !skip.contains(&c) {
                self.access_child(c, in_leaf, active, &mut out);
            }
        }
        out
    }

    /// The accessible nodes of one child `c` (none, one, or the nodes
    /// inside it when it means nothing on its own).
    fn access_child(&self, c: NodeId, in_leaf: bool, active: Option<NodeId>, out: &mut Vec<AccessNode>) {
        let scope = self.modal_scope();
        {
            // (a node a native widget placed may be cut away whole: out of view)
            let cut = |l: &crate::NodeLayout| l.clip().is_some_and(|k| !(k.x < l.rect.width && k.y < l.rect.height && k.x + k.width > 0.0 && k.y + k.height > 0.0));
            let visible = self.layout(c).is_some_and(|l| l.style.layout.display != rf_layout::Display::None && !l.inert && !cut(l));
            // a piece of text is part of its text node's text; one that
            // takes the pointer (a link) is a node of its own; boxes in
            // pieces (an icon in a link) are there either way
            if visible && self.layout(c).is_some_and(|l| l.is_span && l.ignores_pointer) {
                if self.ctx.node(c).is_some_and(|n| !n.children.is_empty()) {
                    out.extend(self.access_inside(c, in_leaf, active));
                }
                return;
            }
            let outside = scope.is_some_and(|s| !self.in_scope(c) && !self.ctx.tree().is_ancestor(c, s));
            if !visible || outside || self.html_aria(c, "aria-hidden") {
                return;
            }
            // (a node hidden with `visibility` is nothing on its own; what
            // is inside it may be visible again)
            let hidden = self.layout(c).is_some_and(|l| l.style.text.hidden);
            match self.access_role(c).filter(|_| !hidden) {
                Some(role) if in_leaf && role == "text" => {}
                Some(role) => {
                    let leaf = is_leaf(&role);
                    if let Some(mut a) = self.access_node(c, role, active) {
                        a.children = self.access_inside(c, leaf, active);
                        out.push(a);
                    }
                }
                None => out.extend(self.access_inside(c, in_leaf, active)),
            }
        }
    }

    fn has_handler(&self, node: NodeId, prop: Atom) -> bool {
        self.handler_of(node, prop).is_some()
    }

    /// The role of `node`, or None if it means nothing on its own.
    pub(crate) fn access_role(&self, node: NodeId) -> Option<String> {
        let explicit = match self.ctx.get_set(node, atoms::ROLE).cloned().or_else(|| self.ctx.type_default(node, atoms::ROLE)) {
            Some(Value::Atom(a)) if a != atoms::AUTO => self.ctx.atom_name(a).map(|s| s.to_string()),
            _ => None,
        };
        match explicit {
            Some(r) if r == "none" => None,
            Some(r) => Some(r),
            None if self.is_type(node, atoms::INPUT) || self.is_contenteditable(node) => Some("textbox".into()),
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
            .and_then(|k| self.languages.active_table().and_then(|t| t.table.get(&k).cloned()))
            .or_else(|| self.own_string(node, plain))
    }

    /// The accessible node for `node` with its `role` (from `access_role`).
    /// `active`: the focused node's active descendant. Its bounds are where
    /// the node is on screen: scrolled and transformed like the picture.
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
        let editable = self.is_contenteditable(node);
        let is_input = self.is_type(node, atoms::INPUT) || editable;
        if is_input {
            actions.push("edit");
        }
        let field_text = || {
            // (Ui::get: a long text may not be in the property yet)
            let t = self.get(node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            if self.is_password(node) { crate::frame::mask_text(&t) } else { t }
        };
        let value = if editable {
            self.rich_access_text(node)
        } else if is_input {
            Some(field_text())
        } else {
            self.own_string(node, atoms::VALUE_TEXT)
        };
        // label-key (translated) or label first. A node with a value is not
        // named by the text inside (that is the value): a label next to it
        // names it, else an input's placeholder. Containers are not named
        // by their contents, only leaf-like roles are.
        let mut relations = Vec::new();
        // labelled-by names a node by id; else the text just before a node with a value
        // (with the HTML preset: a <label> for it, html_forms.rs)
        let label_node = self
            .own_string(node, atoms::LABELLED_BY)
            .and_then(|id| self.find(&id))
            .or_else(|| self.html_preset().then(|| self.html_label_for(node)).flatten())
            .or_else(|| value.as_ref().and_then(|_| self.labelling_sibling(node)));
        if let Some(l) = label_node {
            relations.push((Relation::LabelledBy, l));
        }
        let name = self
            .translated(node, atoms::LABEL_KEY, atoms::LABEL)
            .or_else(|| label_node.map(|l| self.text_content(l)).filter(|t| !t.is_empty()))
            .or_else(|| match value {
                Some(_) if is_input => self.translated(node, atoms::PLACEHOLDER_KEY, atoms::PLACEHOLDER),
                Some(_) => None,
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
        let described = self
            .own_string(node, atoms::DESCRIBED_BY)
            .and_then(|id| self.find(&id))
            .filter(|&d| self.layout(d).is_some_and(|l| l.style.layout.display != rf_layout::Display::None));
        if let Some(d) = described {
            relations.push((Relation::DescribedBy, d));
        }
        for id in self.own_string(node, atoms::CONTROLS).iter().flat_map(|s| s.split_whitespace()) {
            if let Some(c) = self.find(id) {
                relations.push((Relation::Controls, c));
            }
        }
        // the ints of tables and the caret: -1 (the default) is not set
        let int = |p: Atom| match self.ctx.get_set(node, p) {
            Some(Value::Int(i)) if *i >= 0 => Some((*i).min(u32::MAX as i64) as u32),
            _ => None,
        };
        let mut n = AccessNode::new(node, role, self.frame.rect_to_screen(&self.ctx, &self.input.scroll, node, l.rect));
        n.name = name;
        n.description = described.map(|d| self.text_content(d)).unwrap_or_default();
        n.value = value;
        n.multiline = self.is_textarea(node) || editable;
        n.protected = is_input && self.is_password(node);
        n.readonly = is_input && self.ctx.get_set(node, atoms::READONLY) == Some(&Value::Bool(true));
        n.focused = self.focused() == Some(node) || self.editing() == Some(node) || active == Some(node);
        n.disabled = self.ctx.get_set(node, atoms::DISABLED) == Some(&Value::Bool(true)) || self.html_aria(node, "aria-disabled");
        n.checked = checked;
        n.expanded = expanded;
        n.level = level;
        n.selected = self.ctx.get_set(node, atoms::SELECTED) == Some(&Value::Bool(true));
        n.actions = actions;
        n.relations = relations;
        n.caret = int(atoms::CARET_OFFSET).map(|c| c as usize).or_else(|| if editable { self.rich_access_caret(node) } else { None });
        n.set_size = int(atoms::SET_SIZE).unwrap_or(0);
        n.pos_in_set = int(atoms::POS_IN_SET).unwrap_or(0);
        n.table = TableInfo { rows: int(atoms::ROW_COUNT), cols: int(atoms::COL_COUNT), row: int(atoms::ROW_INDEX), col: int(atoms::COL_INDEX) };
        Some(n)
    }

    /// The text node that labels `node`: the plain text node just before it
    /// in a row, like "Roughness" in `<text>Roughness</text><slider/>`.
    fn labelling_sibling(&self, node: NodeId) -> Option<NodeId> {
        let parent = self.ctx.node(node)?.parent?;
        let row = self.layout(parent).is_some_and(|l| matches!(l.style.layout.flex_direction, rf_layout::FlexDirection::Row | rf_layout::FlexDirection::RowReverse));
        if !row {
            return None;
        }
        let kids = &self.ctx.node(parent)?.children;
        let at = kids.iter().position(|&c| c == node)?;
        let prev = kids[..at].iter().rev().copied().find(|&c| self.layout(c).is_some_and(|l| l.style.layout.display != rf_layout::Display::None))?;
        let is_text = self.is_type(prev, atoms::TEXT) && !self.is_type(prev, atoms::INPUT) && !self.has_handler(prev, atoms::ON_CLICK);
        (is_text && !self.text_content(prev).is_empty()).then_some(prev)
    }

    /// The text shown inside a node: its own and its descendants', in tree
    /// order, translated, joined by spaces. Hidden (`display: none`) parts
    /// are left out. Tests and screen readers read text with this.
    pub fn text_content(&self, node: NodeId) -> String {
        self.text_content_with(node, false)
    }

    /// [`Ui::text_content`] as it is written, before `text-transform`
    /// (`Sign up` where `text-transform: uppercase` shows `SIGN UP`): what
    /// the DOM text of a web page is.
    pub fn written_text_content(&self, node: NodeId) -> String {
        self.text_content_with(node, true)
    }

    fn text_content_with(&self, node: NodeId, written: bool) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            // (a node that is not placed has its style still: a hidden
            // span in a line is no piece, and has no place)
            if self.frame.computed_style(n).is_some_and(|s| s.layout.display == rf_layout::Display::None) {
                continue;
            }
            // a generated node with an alternative text (`content: url(x) / "alt"`) says that
            if let Some(alt) = self.generated.alt.get(&n) {
                if !alt.trim().is_empty() {
                    parts.push(alt.trim().to_string());
                }
                continue;
            }
            // A text node: its text and its pieces, also the ones inside
            // pieces. An inline element (a span, `b`, `a` ...) asked for
            // itself: the same (its words are pieces of the anonymous text
            // it is in, or its own text). With no words (a `<text>` inside
            // a `b` is a box of its own, not a piece), what is inside it.
            // (a text node whose children are boxes, not pieces of its text,
            // is read as those boxes: the anonymous text of the HTML preset
            // in a flex or grid container has no box, its pieces are items)
            let boxes = self.ctx.node(n).is_some_and(|x| !x.children.is_empty()) && crate::frame::holds_boxes(&self.ctx, n, self.layout(n).map(|l| &*l.style));
            if !boxes && ((self.is_type(n, atoms::TEXT) && !self.is_type(n, atoms::INPUT)) || self.is_type(n, atoms::SPAN)) {
                // (the boxes in the text, an inline-block or a block on a
                // line of its own, have their text where they stand)
                let (t, inlines) = self.frame.text_and_boxes(&self.ctx, n, self.languages.active_table(), written);
                if !t.trim().is_empty() {
                    let mut from = 0;
                    // (only boxes inside it: a generated box can stand for the node itself)
                    for (at, c) in inlines.into_iter().filter(|&(_, c)| c != n && self.ctx.tree().is_ancestor(n, c)) {
                        if let Some(run) = t.get(from..at).map(str::trim).filter(|r| !r.is_empty()) {
                            parts.push(run.to_string());
                        }
                        from = from.max(at);
                        let inside = self.text_content_with(c, written);
                        if !inside.is_empty() {
                            parts.push(inside);
                        }
                    }
                    if let Some(run) = t.get(from..).map(str::trim).filter(|r| !r.is_empty()) {
                        parts.push(run.to_string());
                    }
                    continue;
                }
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
    matches!(role, "button" | "menuitem" | "tab" | "option" | "checkbox" | "switch" | "radio" | "combobox" | "listitem" | "treeitem" | "heading" | "text" | "tooltip" | "link" | "cell" | "gridcell" | "columnheader" | "rowheader")
}

/// Roles read as one item: the text inside is their name or value, so it
/// is not listed again as children.
fn is_leaf(role: &str) -> bool {
    matches!(role, "button" | "menuitem" | "tab" | "listitem" | "treeitem" | "checkbox" | "option" | "switch" | "radio" | "link" | "combobox" | "spinbutton" | "terminal" | "cell" | "gridcell" | "columnheader" | "rowheader")
}
