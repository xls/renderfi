//! A flat copy of the accessibility tree that can move to the bridge
//! thread, and the differences between two copies.
//!
//! The UI thread only builds a [`Snapshot`] (one walk of the tree, no
//! copies of strings: they move out of the `AccessNode`s; text layouts are
//! shared). The bridge thread compares it with the one before ([`diff`])
//! and announces only what changed. Every OS bridge uses the same
//! snapshots and changes, and the same answers to the questions screen
//! readers ask everywhere: relations ([`Snapshot::relations`]), tables
//! ([`Snapshot::table`]) and text geometry ([`TextGeometry`]).

use crate::text::{TextGeometry, char_count};
use renderfi::{AccessNode, NodeId, Rect, Relation, TableInfo, TextBlock, Ui, Value};
use rf_util::FastMap;
use std::sync::Arc;

/// Names one accessible object: a node, or a part inside a native widget
/// (`part` is the id the widget gave it; 0 for the node itself).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccessId {
    pub node: NodeId,
    pub part: u64,
}

impl AccessId {
    /// The node itself.
    pub fn node(node: NodeId) -> AccessId {
        AccessId { node, part: 0 }
    }
}

/// One accessible node.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: AccessId,
    /// None for the root (its parent is the window).
    pub parent: Option<AccessId>,
    pub children: Vec<AccessId>,
    /// The renderfi role keyword ("button", "textbox", ...).
    pub role: String,
    pub name: String,
    /// Read after the name (`described-by`: a form field's error).
    pub description: String,
    /// Text fields: the text. Sliders and spin buttons: the value text. A
    /// terminal: the lines on the screen.
    pub value: Option<String>,
    /// Sliders, spin buttons and scroll bars: the value as a number and
    /// its range.
    pub range: Option<Range>,
    /// A scroll bar or slider that goes up and down.
    pub vertical: bool,
    /// Window coordinates (logical px), where the node shows (scrolling
    /// applied).
    pub bounds: Rect,
    pub focused: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: bool,
    pub multiline: bool,
    /// A password field: `value` is mask dots, never the real text (see
    /// `renderfi::AccessNode::protected`).
    pub protected: bool,
    /// A text field that can be read, not changed.
    pub readonly: bool,
    /// Tree items and headings: the level (0 when not set).
    pub level: u32,
    /// An item of a set (a row of a virtual list): how many items the set
    /// has and its place in it, from 1. 0 when not set: the siblings count.
    pub set_size: u32,
    pub pos_in_set: u32,
    /// The renderfi actions: "click", "drag", "dismiss", "edit"; a native
    /// widget's part has its own ("select", "increment"...).
    pub actions: Vec<&'static str>,
    /// What the node points to (its label, description, the nodes it
    /// controls). [`Snapshot::relations`] adds the other directions.
    pub relations: Vec<(Relation, AccessId)>,
    /// A node with text that is not a field (a terminal): its caret.
    pub caret: Option<usize>,
    /// Tables, rows and cells: what the UI said (see [`Snapshot::table`]).
    pub table: TableInfo,
    /// Where the text of [`Item::text`] is drawn, when the node lays it
    /// out itself (text nodes, fields). None: only the node's bounds.
    pub geometry: Option<TextGeometry>,
}

impl Item {
    pub fn is_text_field(&self) -> bool {
        matches!(self.role.as_str(), "textbox" | "searchbox")
    }

    /// A text field whose text can be changed: not disabled, not
    /// `readonly`. Screen readers and password managers may set its text
    /// ([`crate::Request::SetText`]).
    pub fn writable(&self) -> bool {
        self.is_text_field() && !self.disabled && !self.readonly
    }

    /// The text a screen reader reads as the content: a field's text (or a
    /// terminal's screen), a cell's value, else the name of text-like nodes.
    pub fn text(&self) -> Option<&str> {
        match self.role.as_str() {
            "textbox" | "searchbox" | "terminal" => Some(self.value.as_deref().unwrap_or("")),
            "cell" | "gridcell" => Some(self.value.as_deref().unwrap_or(&self.name)),
            "text" | "heading" | "link" | "tooltip" => Some(&self.name),
            _ => None,
        }
    }

    /// Is its text in `value` (so a new value is a text change)?
    pub fn text_in_value(&self) -> bool {
        self.is_text_field() || self.role == "terminal"
    }

    /// Can it take the keyboard focus? (The tree does not say; this
    /// follows the roles and actions that do in renderfi.)
    pub fn focusable(&self) -> bool {
        self.actions.iter().any(|a| matches!(*a, "click" | "edit" | "select"))
            || matches!(self.role.as_str(), "slider" | "spinbutton" | "textbox" | "searchbox" | "tree" | "treeitem" | "listbox" | "option" | "tab" | "checkbox" | "switch" | "radio" | "combobox" | "button" | "menuitem" | "link" | "terminal")
    }

    /// Roles whose children can be selected.
    pub fn selects_children(&self) -> bool {
        matches!(self.role.as_str(), "list" | "listbox" | "tree" | "tablist" | "menu" | "menubar" | "radiogroup" | "grid" | "treegrid")
    }

    /// A table: rows of cells (a tree with columns is one too).
    pub fn is_table(&self) -> bool {
        matches!(self.role.as_str(), "table" | "grid" | "treegrid") || (self.role == "tree" && self.table.cols.is_some())
    }

    /// A row of a table.
    pub fn is_row(&self) -> bool {
        matches!(self.role.as_str(), "row" | "treeitem")
    }

    /// A cell of a table; column and row headers are cells too.
    pub fn is_cell(&self) -> bool {
        matches!(self.role.as_str(), "cell" | "gridcell" | "columnheader" | "rowheader")
    }

    /// A live region: what shows in it is read out when it changes, as in
    /// ARIA. `status` and `log` (a toast, a progress line) wait until the
    /// screen reader is quiet; `alert` speaks at once.
    pub fn live(&self) -> Option<Live> {
        match self.role.as_str() {
            "status" | "log" => Some(Live::Polite),
            "alert" => Some(Live::Assertive),
            _ => None,
        }
    }
}

/// How a live region is read out (see [`Item::live`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Live {
    /// After what the screen reader says now.
    Polite,
    /// At once, cutting in.
    Assertive,
}

/// A number value with its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// 0 when not set.
    pub step: f64,
}

/// The caret and selection of the field being edited (or the caret of the
/// focused terminal), in characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub node: AccessId,
    pub offset: usize,
    /// Start and end of the selection (equal when nothing is selected).
    pub selection: (usize, usize),
}

/// The kinds of relations a screen reader asks for, both directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelationKind {
    LabelledBy,
    LabelFor,
    DescribedBy,
    DescriptionFor,
    ControllerFor,
    ControlledBy,
    /// The members of the same group (the radio buttons of a radio group).
    MemberOf,
}

/// The cells of one table, with their rows and columns resolved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// All rows and columns, also those not in view.
    pub rows: u32,
    pub cols: u32,
    /// (row, column, cell) of the data cells in view, in tree order.
    pub cells: Vec<(u32, u32, AccessId)>,
    /// (column, header) of the column headers.
    pub headers: Vec<(u32, AccessId)>,
    /// (row, row object) of the rows in view.
    pub row_items: Vec<(u32, AccessId)>,
}

impl Table {
    pub fn cell_at(&self, row: u32, col: u32) -> Option<AccessId> {
        self.cells.iter().find(|c| c.0 == row && c.1 == col).map(|c| c.2)
    }

    /// The (row, column) of a cell, or (row, 0) of a row object; a column
    /// header is at row `u32::MAX`.
    pub fn position(&self, id: AccessId) -> Option<(u32, u32)> {
        self.cells
            .iter()
            .find(|c| c.2 == id)
            .map(|c| (c.0, c.1))
            .or_else(|| self.headers.iter().find(|h| h.1 == id).map(|h| (u32::MAX, h.0)))
            .or_else(|| self.row_items.iter().find(|r| r.1 == id).map(|r| (r.0, 0)))
    }

    pub fn header(&self, col: u32) -> Option<AccessId> {
        self.headers.iter().find(|h| h.0 == col).map(|h| h.1)
    }
}

/// The whole tree at one frame, in tree order (the root first).
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub items: Vec<Item>,
    index: FastMap<AccessId, usize>,
    pub focus: Option<AccessId>,
    pub caret: Option<Caret>,
}

impl Snapshot {
    /// The tree of the last update of `ui` (None before the first one).
    pub fn capture(ui: &Ui) -> Option<Snapshot> {
        let tree = ui.accessibility_tree()?;
        let mut s = Snapshot::default();
        s.add(ui, tree, None);
        s.focus = s.items.iter().find(|i| i.focused).map(|i| i.id);
        s.caret = ui
            .selection()
            .and_then(|(node, a, b)| {
                let node = AccessId::node(node);
                let text = s.get(node)?.value.as_deref()?;
                let (a, b) = (crate::text::char_of(text, a), crate::text::char_of(text, b));
                Some(Caret { node, offset: b, selection: (a, b) })
            })
            // a terminal's cursor
            .or_else(|| s.focus.and_then(|f| s.get(f)).and_then(|i| Some(Caret { node: i.id, offset: i.caret?, selection: (i.caret?, i.caret?) })));
        Some(s)
    }

    /// Adds `n` and its subtree. A node id seen before is left out (with
    /// its subtree), so ids stay unique.
    fn add(&mut self, ui: &Ui, n: AccessNode, parent: Option<AccessId>) {
        let id = AccessId { node: n.node, part: n.virtual_id };
        if self.index.contains_key(&id) {
            return;
        }
        // the number of a native widget's part is only in its value text
        // (a scroll bar gives its range itself)
        // (ordered, with no NaN: the backends clamp values to it, and a
        // clamp with crossed bounds panics)
        let range = n.range.filter(|r| !r.min.is_nan() && !r.max.is_nan()).map(|r| Range { value: r.value, min: r.min.min(r.max), max: r.max.max(r.min), step: r.step });
        let range = range.or_else(|| matches!(n.role.as_str(), "slider" | "spinbutton").then(|| range_of(ui, id, n.value.as_deref())).flatten());
        let at = self.items.len();
        self.index.insert(id, at);
        self.items.push(Item {
            id,
            parent,
            children: Vec::with_capacity(n.children.len()),
            role: n.role,
            name: n.name,
            description: n.description,
            value: n.value,
            range,
            vertical: n.vertical,
            bounds: n.bounds,
            focused: n.focused,
            disabled: n.disabled,
            checked: n.checked,
            expanded: n.expanded,
            selected: n.selected,
            multiline: n.multiline,
            protected: n.protected,
            readonly: n.readonly,
            level: n.level,
            set_size: n.set_size,
            pos_in_set: n.pos_in_set,
            actions: n.actions,
            relations: n.relations.into_iter().map(|(r, node)| (r, AccessId::node(node))).collect(),
            caret: n.caret,
            table: n.table,
            geometry: None,
        });
        if id.part == 0 {
            self.items[at].geometry = geometry_of(ui, &self.items[at]);
        }
        for c in n.children {
            let child = AccessId { node: c.node, part: c.virtual_id };
            if !self.index.contains_key(&child) {
                self.items[at].children.push(child);
                self.add(ui, c, Some(id));
            }
        }
    }

    pub fn root(&self) -> Option<&Item> {
        self.items.first()
    }

    pub fn get(&self, id: AccessId) -> Option<&Item> {
        self.index.get(&id).map(|&i| &self.items[i])
    }

    /// The position of `id` among its parent's children.
    pub fn index_in_parent(&self, id: AccessId) -> Option<usize> {
        let parent = self.get(id)?.parent;
        match parent {
            Some(p) => self.get(p)?.children.iter().position(|&c| c == id),
            None => Some(0),
        }
    }

    /// The deepest node at (x, y) in window coordinates.
    pub fn at_point(&self, x: f32, y: f32) -> Option<&Item> {
        // tree order: a later node that contains the point is deeper or on top
        self.items.iter().rev().find(|i| contains(i.bounds, x, y))
    }

    /// Is `id` inside the subtree of `top` (or `top` itself)?
    pub fn is_under(&self, id: AccessId, top: AccessId) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            if c == top {
                return true;
            }
            cur = self.get(c).and_then(|i| i.parent);
        }
        false
    }

    /// The nearest node above `id` (not `id` itself) for which `f` holds.
    pub fn ancestor(&self, id: AccessId, f: impl Fn(&Item) -> bool) -> Option<&Item> {
        let mut cur = self.get(id)?.parent;
        while let Some(c) = cur {
            let item = self.get(c)?;
            if f(item) {
                return Some(item);
            }
            cur = item.parent;
        }
        None
    }

    /// The nodes under `top` (not `top`) in tree order, not looking inside
    /// nodes for which `stop` holds (those are listed).
    fn walk(&self, top: AccessId, stop: impl Fn(&Item) -> bool) -> Vec<&Item> {
        let mut out = Vec::new();
        let mut stack: Vec<AccessId> = self.get(top).map(|i| i.children.iter().rev().copied().collect()).unwrap_or_default();
        while let Some(c) = stack.pop() {
            let Some(item) = self.get(c) else { continue };
            out.push(item);
            if !stop(item) {
                stack.extend(item.children.iter().rev());
            }
        }
        out
    }

    /// The selected items under a container: its descendants with
    /// `selected`, not looking inside nested containers.
    pub fn selected_under(&self, id: AccessId) -> Vec<AccessId> {
        self.walk(id, Item::selects_children).into_iter().filter(|i| i.selected).map(|i| i.id).collect()
    }

    /// All relations of `id`, both directions: what it points to, what
    /// points to it, and the other members of its radio group.
    pub fn relations(&self, id: AccessId) -> Vec<(RelationKind, Vec<AccessId>)> {
        let mut out: Vec<(RelationKind, Vec<AccessId>)> = Vec::new();
        let mut add = |k: RelationKind, target: AccessId| match out.iter_mut().find(|(kind, _)| *kind == k) {
            Some((_, v)) => v.push(target),
            None => out.push((k, vec![target])),
        };
        if let Some(item) = self.get(id) {
            for &(r, target) in &item.relations {
                if self.get(target).is_some() {
                    add(forward(r), target);
                }
            }
        }
        // the other direction: one pass over the tree
        for other in &self.items {
            for &(r, target) in &other.relations {
                if target == id {
                    add(backward(r), other.id);
                }
            }
        }
        if let Some(group) = self.get(id).filter(|i| i.role == "radio").and_then(|_| self.ancestor(id, |p| p.role == "radiogroup")) {
            for m in self.walk(group.id, |i| i.role == "radiogroup").into_iter().filter(|i| i.role == "radio") {
                add(RelationKind::MemberOf, m.id);
            }
        }
        out
    }

    /// The rows and cells of the table `id`: the positions the UI gave
    /// (`row-index`, `col-index`, `AccessBuilder::cell`), else counted in
    /// tree order. Nested tables are not looked into. None if `id` is not
    /// a table.
    pub fn table(&self, id: AccessId) -> Option<Table> {
        let top = self.get(id).filter(|i| i.is_table())?;
        let mut t = Table::default();
        let mut next_row = 0;
        let (mut max_row, mut max_col) = (None::<u32>, None::<u32>);
        for row in self.walk(id, |i| i.is_row() || i.is_table() || i.is_cell()) {
            if row.is_cell() {
                // a cell straight in the table (no row object)
                if row.role == "columnheader" {
                    let c = row.table.col.unwrap_or(t.headers.len() as u32);
                    t.headers.push((c, row.id));
                    max_col = max_col.max(Some(c));
                    continue;
                }
                let (r, c) = (row.table.row.unwrap_or(0), row.table.col.unwrap_or(t.cells.len() as u32));
                t.cells.push((r, c, row.id));
                (max_row, max_col) = (max_row.max(Some(r)), max_col.max(Some(c)));
                continue;
            }
            if !row.is_row() {
                continue;
            }
            let cells: Vec<&Item> = self.walk(row.id, |i| i.is_cell() || i.is_table()).into_iter().filter(|i| i.is_cell()).collect();
            let header_row = !cells.is_empty() && cells.iter().all(|c| c.role == "columnheader");
            if header_row {
                for (k, h) in cells.iter().enumerate() {
                    let c = h.table.col.unwrap_or(k as u32);
                    t.headers.push((c, h.id));
                    max_col = max_col.max(Some(c));
                }
                continue;
            }
            let r = row.table.row.unwrap_or(next_row);
            next_row = r + 1;
            t.row_items.push((r, row.id));
            max_row = max_row.max(Some(r));
            for (k, cell) in cells.iter().enumerate() {
                let c = cell.table.col.unwrap_or(k as u32);
                if cell.role == "columnheader" {
                    t.headers.push((c, cell.id));
                } else {
                    t.cells.push((cell.table.row.unwrap_or(r), c, cell.id));
                }
                max_col = max_col.max(Some(c));
            }
        }
        t.rows = top.table.rows.unwrap_or_else(|| max_row.map_or(0, |r| r + 1));
        t.cols = top.table.cols.unwrap_or_else(|| max_col.map_or(0, |c| c + 1));
        Some(t)
    }

    /// The table a cell or row is in.
    pub fn table_of(&self, id: AccessId) -> Option<&Item> {
        self.ancestor(id, Item::is_table)
    }

    /// A snapshot made of `items` (in tree order, the root first), for
    /// tests of the backends.
    #[cfg(test)]
    pub(crate) fn from_items(items: Vec<Item>, focus: Option<AccessId>, caret: Option<Caret>) -> Snapshot {
        let index = items.iter().enumerate().map(|(i, it)| (it.id, i)).collect();
        Snapshot { items, index, focus, caret }
    }

    /// What a live region says: its name, else the names and values of
    /// what is inside it, in tree order, joined by spaces. Buttons and
    /// other things to press (a toast's close button) are not read.
    pub fn live_text(&self, id: AccessId) -> String {
        let Some(item) = self.get(id) else { return String::new() };
        if !item.name.is_empty() {
            return item.name.clone();
        }
        let mut parts: Vec<&str> = Vec::new();
        for i in self.walk(id, |i| !i.actions.is_empty()).into_iter().filter(|i| i.actions.is_empty()) {
            for t in [Some(i.name.as_str()), i.value.as_deref()].into_iter().flatten() {
                if !t.trim().is_empty() {
                    parts.push(t.trim());
                }
            }
        }
        parts.join(" ")
    }
}

/// The relation `r` as seen from the node that has it.
fn forward(r: Relation) -> RelationKind {
    match r {
        Relation::LabelledBy => RelationKind::LabelledBy,
        Relation::DescribedBy => RelationKind::DescribedBy,
        Relation::Controls => RelationKind::ControllerFor,
    }
}

/// The relation `r` as seen from the node it points to.
fn backward(r: Relation) -> RelationKind {
    match r {
        Relation::LabelledBy => RelationKind::LabelFor,
        Relation::DescribedBy => RelationKind::DescriptionFor,
        Relation::Controls => RelationKind::ControlledBy,
    }
}

fn contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height
}

/// Where the text of `item` is drawn: a field's paragraphs, or a text
/// node's layout, when they show exactly the item's text.
fn geometry_of(ui: &Ui, item: &Item) -> Option<TextGeometry> {
    let text = item.text()?;
    let l = ui.layout(item.id.node)?;
    let block = if let Some(f) = &l.field {
        if l.placeholder {
            return None;
        }
        f.clone()
    } else {
        Arc::new(TextBlock::single(l.text.clone()?))
    };
    // a label, or text trimmed by the tree, is not what the layout shows
    if block.text_len != text.len() || char_count(text) == 0 {
        return None;
    }
    // the layout is at the content box, moved by the field's own scroll
    let (sx, sy) = if l.field.is_some() { ui.scroll_offset(item.id.node) } else { (0.0, 0.0) };
    Some(TextGeometry { x: item.bounds.x + (l.content.x - l.rect.x) - sx, y: item.bounds.y + (l.content.y - l.rect.y) - sy, block })
}

/// The number of a slider or spin button: its `value`, `min`, `max` and
/// `step` properties when set (rf-widgets sets them), else the number at
/// the start of the value text ("0.35", "1.00 m").
fn range_of(ui: &Ui, id: AccessId, text: Option<&str>) -> Option<Range> {
    let num = |p: &str| match ui.get(id.node, p) {
        Ok(Value::Float(f)) if id.part == 0 => Some(f),
        Ok(Value::Int(i)) if id.part == 0 => Some(i as f64),
        _ => None,
    };
    let from_text = || {
        let t = text?.trim_start();
        let end = t.find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))).unwrap_or(t.len());
        t[..end].parse::<f64>().ok()
    };
    let value = num("value").or_else(from_text)?;
    let (min, max) = match (num("min"), num("max")) {
        (Some(a), Some(b)) if b > a => (a, b),
        _ => (f64::MIN, f64::MAX),
    };
    Some(Range { value, min, max, step: num("step").unwrap_or(0.0) })
}

/// One difference between two snapshots. Ids refer to the new snapshot,
/// except removed children, which are only in the old one.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The children of `parent` (None: the window) changed. Apply
    /// `removed` (old positions, highest first) to the old list, then
    /// `added` (new positions, lowest first) to get the new list.
    Children { parent: Option<AccessId>, removed: Vec<(usize, AccessId)>, added: Vec<(usize, AccessId)> },
    Name(AccessId),
    Description(AccessId),
    Role(AccessId),
    /// The value text or number changed.
    Value(AccessId),
    /// Checked, expanded, selected, disabled, or the bounds became empty
    /// or not empty (focus has its own change).
    States(AccessId),
    Bounds(AccessId),
    /// The selected children of this container changed.
    Selection(AccessId),
    Focus { old: Option<AccessId>, new: Option<AccessId> },
    /// The caret of a field moved.
    Caret(AccessId),
    /// The selected text of a field changed.
    TextSelection(AccessId),
    /// A live region ([`Item::live`]) shows new text, or appeared with
    /// text: say `text`.
    Announce { id: AccessId, text: String, live: Live },
}

/// What changed from `old` to `new`, in an order that can be announced:
/// structure first, then properties, then focus and caret.
pub fn diff(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    let mut out = Vec::new();
    // the window's child
    let (a, b) = (old.root().map(|r| r.id), new.root().map(|r| r.id));
    if a != b {
        out.push(Change::Children { parent: None, removed: a.map(|a| (0, a)).into_iter().collect(), added: b.map(|b| (0, b)).into_iter().collect() });
    }
    let mut selection_parents = Vec::new();
    let mut announce = Vec::new();
    for n in &new.items {
        // a live region (not one inside another: that one says it all)
        if let Some(live) = n.live()
            && new.ancestor(n.id, |a| a.live().is_some()).is_none()
        {
            let text = new.live_text(n.id);
            if !text.is_empty() && old.get(n.id).is_none_or(|_| old.live_text(n.id) != text) {
                announce.push(Change::Announce { id: n.id, text, live });
            }
        }
        let Some(o) = old.get(n.id) else { continue };
        if o.children != n.children {
            out.push(children_change(n.id, &o.children, &n.children));
        }
        if o.name != n.name {
            out.push(Change::Name(n.id));
        }
        if o.description != n.description {
            out.push(Change::Description(n.id));
        }
        // (a password field has its own role on some systems)
        if o.role != n.role || o.protected != n.protected {
            out.push(Change::Role(n.id));
        }
        if o.value != n.value || o.range != n.range {
            out.push(Change::Value(n.id));
        }
        let empty = |r: Rect| r.width <= 0.0 || r.height <= 0.0;
        if o.checked != n.checked || o.expanded != n.expanded || o.selected != n.selected || o.disabled != n.disabled || o.readonly != n.readonly || o.multiline != n.multiline || empty(o.bounds) != empty(n.bounds) {
            out.push(Change::States(n.id));
        }
        if o.bounds != n.bounds {
            out.push(Change::Bounds(n.id));
        }
        if o.selected != n.selected
            && let Some(p) = n.parent
            && !selection_parents.contains(&p)
        {
            selection_parents.push(p);
        }
    }
    out.extend(selection_parents.into_iter().map(Change::Selection));
    if old.focus != new.focus {
        out.push(Change::Focus { old: old.focus, new: new.focus });
    }
    if let Some(c) = new.caret {
        let before = old.caret.filter(|o| o.node == c.node);
        if before.map(|o| o.offset) != Some(c.offset) {
            out.push(Change::Caret(c.node));
        }
        if before.map(|o| o.selection) != Some(c.selection) && (c.selection.0 != c.selection.1 || before.is_some_and(|o| o.selection.0 != o.selection.1)) {
            out.push(Change::TextSelection(c.node));
        }
    }
    out.extend(announce);
    out
}

/// The removals and additions that turn `old` into `new`. When the kept
/// children changed order, all old ones are removed and all new ones added.
fn children_change(parent: AccessId, old: &[AccessId], new: &[AccessId]) -> Change {
    let removed: Vec<(usize, AccessId)> = old.iter().enumerate().rev().filter(|(_, c)| !new.contains(c)).map(|(i, &c)| (i, c)).collect();
    let added: Vec<(usize, AccessId)> = new.iter().enumerate().filter(|(_, c)| !old.contains(c)).map(|(i, &c)| (i, c)).collect();
    let kept_old = old.iter().filter(|c| new.contains(c));
    let kept_new = new.iter().filter(|c| old.contains(c));
    if kept_old.eq(kept_new) {
        Change::Children { parent: Some(parent), removed, added }
    } else {
        Change::Children { parent: Some(parent), removed: old.iter().copied().enumerate().rev().collect(), added: new.iter().copied().enumerate().collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[u64]) -> Vec<AccessId> {
        v.iter().map(|&i| AccessId { node: NodeId(1), part: i }).collect()
    }

    fn apply(old: &[AccessId], c: &Change) -> Vec<AccessId> {
        let Change::Children { removed, added, .. } = c else { panic!() };
        let mut l = old.to_vec();
        for &(i, id) in removed {
            assert_eq!(l.remove(i), id);
        }
        for &(i, id) in added {
            l.insert(i, id);
        }
        l
    }

    #[test]
    fn children_changes_apply_in_order() {
        for (a, b) in [(vec![1, 2, 3], vec![1, 3]), (vec![1, 3], vec![0, 1, 2, 3, 4]), (vec![1, 2, 3], vec![3, 2, 1]), (vec![], vec![5]), (vec![1, 2], vec![2, 9])] {
            let (a, b) = (ids(&a), ids(&b));
            assert_eq!(apply(&a, &children_change(AccessId::node(NodeId(100)), &a, &b)), b);
        }
        // no reorder: only the real changes
        let p = AccessId::node(NodeId(100));
        let c = children_change(p, &ids(&[1, 2, 3]), &ids(&[1, 3, 4]));
        assert_eq!(c, Change::Children { parent: Some(p), removed: ids(&[2]).into_iter().map(|i| (1, i)).collect(), added: ids(&[4]).into_iter().map(|i| (2, i)).collect() });
    }
}
