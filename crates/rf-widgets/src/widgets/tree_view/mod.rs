//! `tree-view`: a fast outliner / scene-graph editor, like Blender's.
//!
//! ```text
//! <tree-view id="outliner" row-height="20" indent="16" filter="" on-change="outliner.select"
//!            on-move="outliner.move" on-rename="outliner.rename" on-toggle="outliner.toggle"
//!            on-context-menu="outliner.menu"/>
//! ```
//!
//! The items live in a [`TreeModel`] that the app gives to the view with
//! [`Widgets::set_tree_model`]. Change it later with
//! [`Widgets::tree_model_mut`]; the view follows at the next
//! [`Widgets::frame`].
//!
//! # Fast with many items
//!
//! The view keeps the visible rows (items whose parents are all expanded)
//! as a flat list, and only the rows on screen exist as nodes. They are a
//! small pool of `tree-row` nodes that move and change their content while
//! scrolling, so a tree of 100,000 items has as many nodes as one of 100.
//! Expanding or collapsing splices the flat list; nothing else is rebuilt.
//!
//! # What the user can do
//!
//! - Click selects, Ctrl+click adds or removes, Shift+click selects a range.
//! - Click the twirl to expand or collapse; Shift+click does the whole subtree.
//! - Keys: Up/Down, Home/End, PageUp/PageDown move (Shift extends the
//!   selection, Ctrl moves without selecting, Space then selects);
//!   Left collapses or goes to the parent, Right expands or goes to the
//!   first child; Ctrl+A selects all; letters find the next item that
//!   starts with them (type-ahead).
//! - Double-click or F2 renames in place (Enter keeps, Escape throws away).
//! - Right-click sends `on-context-menu`; answer it with
//!   `Widgets::open_context_menu`.
//! - The icons at the right (see [`TreeModel::toggles`]) switch a flag.
//! - Drag items above, below or into another item. An insertion line or a
//!   highlight shows where they go; a closed item opens when the pointer
//!   rests on it, and the view scrolls near its edges. The drop sends
//!   `on-move`; apply it with [`TreeModel::apply_move`].
//! - The `filter` property shows only items whose label contains it (any
//!   case), with their parents.
//!
//! # Events
//!
//! The view changes the selection, the expanded state, the toggles and the
//! labels in its model itself and sends an action named by the property:
//!
//! | property | event | what changed |
//! |---|---|---|
//! | `on-change` | `change` | the selection or the active item |
//! | `on-toggle` | `toggle` | a toggle flag |
//! | `on-rename` | `rename` | a label |
//! | `on-move` | `move` | nothing yet: the app applies the move |
//! | `on-context-menu` | `context-menu` | nothing: open a menu at the action's x, y |
//!
//! [`Widgets::tree_event`] tells the details ([`TreeEvent`]) while the app
//! handles the action.
//!
//! # Looks
//!
//! Parts: `tree-body` (as tall as all rows), `tree-row` (classes
//! `selected`, `active`, `open`, `leaf`, `odd`, `drop-into`), and in each
//! row `tree-indent`, `tree-twirl`, `tree-icon`, `tree-label`,
//! `tree-toggle` (class `off`); `tree-drop-line` and `tree-rename` (the
//! input for renaming). Rows have the role `treeitem` with their level,
//! expanded and selected state.

mod input;
mod model;

pub use model::{DropPosition, Item, ItemId, Toggle, TreeModel, TreeMove};

use super::{Widgets, action, parts};
use crate::tree::{add_type, children, number, prop, string, type_id};
use renderfi::{Atom, Context, Error, Kind, NodeId, TypeId, Ui, Value, atoms};
use std::sync::Arc;

/// Rows built above and below the view, so small scrolls need no work.
const OVERSCAN: usize = 4;

/// What happened, for the action the view just sent.
#[derive(Clone, Debug, PartialEq)]
pub enum TreeEvent {
    /// The selection or the active item changed (read them from the model).
    Select,
    /// Toggle `toggle` of `item` was switched to `on`.
    Toggle { item: ItemId, toggle: usize, on: bool },
    /// `item` was renamed; its label is new, `old` was the label before.
    Rename { item: ItemId, old: String },
    /// Items were dropped. The model is not changed yet.
    Move(TreeMove),
    /// A right-click, on an item (now selected) or on empty space.
    ContextMenu { item: Option<ItemId> },
}

/// Type ids and property atoms of the tree-view, looked up once.
#[derive(Clone, Copy)]
pub(crate) struct TreeNames {
    pub view: TypeId,
    pub body: TypeId,
    pub line: TypeId,
    pub twirl: TypeId,
    pub row_height: Atom,
    pub indent: Atom,
    pub filter: Atom,
    pub on_move: Atom,
    pub on_rename: Atom,
    pub on_toggle: Atom,
    pub on_context_menu: Atom,
    pub level: Atom,
    pub expanded: Atom,
    pub selected: Atom,
    pub yes: Atom,
    pub no: Atom,
}

impl TreeNames {
    pub(crate) fn new(ui: &Ui) -> Result<TreeNames, Error> {
        let a = |name| ui.context().intern(name);
        Ok(TreeNames {
            view: type_id(ui, "tree-view")?,
            body: type_id(ui, "tree-body")?,
            line: type_id(ui, "tree-drop-line")?,
            twirl: type_id(ui, "tree-twirl")?,
            row_height: a("row-height"),
            indent: a("indent"),
            filter: a("filter"),
            on_move: a("on-move"),
            on_rename: a("on-rename"),
            on_toggle: a("on-toggle"),
            on_context_menu: a("on-context-menu"),
            level: a("level"),
            expanded: a("expanded"),
            selected: a("selected"),
            yes: a("true"),
            no: a("false"),
        })
    }
}

/// Register the tree-view node types.
pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    let f = |name: &str, v: f64, doc: &str| prop(name, Kind::Float, v, doc);
    add_type(ctx, "tree-view", "box", "An outliner: a tree of items from a TreeModel, scrolled, with only the rows on screen as nodes.",
        &[("on-key", action::KEY), ("on-press", action::TREE), ("role", "tree"), ("overflow", "scroll"), ("flex-direction", "column"), ("focusable", "true")],
        vec![
            f("row-height", 20.0, "Height of every row in pixels."),
            f("indent", 16.0, "Indent per level in pixels."),
            s("filter", "Show only items whose label contains this text (any case), with their parents."),
            s("on-change", "Action name sent when the selection or the active item changes."),
            s("on-move", "Action name sent when items are dropped (event 'move'); the app applies the move."),
            s("on-rename", "Action name sent when an item was renamed (event 'rename')."),
            s("on-toggle", "Action name sent when a toggle icon of a row was switched (event 'toggle')."),
            s("on-context-menu", "Action name sent on a right-click (event 'context-menu')."),
        ])?;
    add_type(ctx, "tree-body", "box", "Holds the rows of a tree-view; as tall as all visible rows. Made by the widget.", &[("flex-shrink", "0")], vec![])?;
    add_type(ctx, "tree-row", "box", "A row of a tree-view. Rows are reused while scrolling. Made by the widget.",
        &[("on-press", action::TREE), ("on-click", action::TREE), ("on-double-click", action::TREE), ("on-drag", action::TREE), ("focusable", "false"),
          ("role", "treeitem"), ("position", "absolute"), ("left", "0"), ("right", "0"), ("flex-direction", "row"), ("align-items", "center"), ("overflow", "hidden")], vec![])?;
    add_type(ctx, "tree-indent", "box", "The space before a row's twirl, as wide as its level. Made by the widget.", &[("flex-shrink", "0"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "tree-twirl", "svg", "The arrow that expands and collapses a row. Made by the widget.", &[("flex-shrink", "0"), ("width", "16"), ("height", "16")], vec![])?;
    add_type(ctx, "tree-icon", "svg", "The icon of a row. Made by the widget.", &[("flex-shrink", "0"), ("width", "16"), ("height", "16"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "tree-label", "text", "The label of a row. Made by the widget.",
        &[("flex-grow", "1"), ("flex-shrink", "1"), ("min-width", "0"), ("white-space", "nowrap"), ("overflow", "hidden"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "tree-toggle", "svg", "A toggle icon at the right of a row (class off when off). Made by the widget.",
        &[("flex-shrink", "0"), ("width", "16"), ("height", "16"), ("cursor", "pointer")], vec![])?;
    add_type(ctx, "tree-drop-line", "box", "Shows where dragged rows would go. Made by the widget.",
        &[("position", "absolute"), ("pointer-events", "none"), ("height", "2"), ("right", "0"), ("display", "none")], vec![])?;
    add_type(ctx, "tree-rename", "input", "The text field for renaming a row. Made by the widget.",
        &[("on-submit", action::TREE_RENAME), ("flex-grow", "1"), ("min-width", "0"), ("cursor", "text"), ("display", "none")], vec![])?;
    Ok(())
}

/// A visible row: an item and its level.
#[derive(Clone, Copy, Debug)]
struct Vis {
    id: ItemId,
    depth: u32,
}

/// Bits of `Filter::marks`.
const KEEP: u8 = 1;
const HAS_KEPT_CHILD: u8 = 2;
const OPEN: u8 = 4;

/// The search filter.
#[derive(Default)]
struct Filter {
    /// The `filter` property as set.
    text: String,
    /// Lower case; empty: no filter.
    lower: String,
    /// Per item id: KEEP, HAS_KEPT_CHILD, OPEN (expanded while filtering).
    marks: Vec<u8>,
}

/// State bits of a shown row.
const SELECTED: u8 = 1;
const ACTIVE: u8 = 2;
const IS_OPEN: u8 = 4;
const LEAF: u8 = 8;
const ODD: u8 = 16;
const DROP_INTO: u8 = 32;

/// What a pooled row shows now, to skip rows that did not change.
#[derive(Clone, PartialEq)]
struct Shown {
    index: usize,
    id: ItemId,
    depth: u32,
    state: u8,
    flags: u32,
    icon: Arc<str>,
    label: String,
    renaming: bool,
}

/// A pooled row and its parts.
struct Slot {
    row: NodeId,
    indent: NodeId,
    twirl: NodeId,
    icon: NodeId,
    label: NodeId,
    toggles: Vec<NodeId>,
    shown: Option<Shown>,
}

/// A running drag of rows.
pub(crate) struct Drag {
    /// The dragged items, in tree order, none inside another.
    items: Vec<ItemId>,
    /// Where they would go: (visible row, position) and the model move.
    target: Option<(usize, DropPosition, TreeMove)>,
    /// A closed item the pointer rests on, and since when.
    hover: Option<(ItemId, f64)>,
    /// Time of the last auto-scroll step.
    last: f64,
    /// When the next frame must run (scrolling, opening an item).
    wake: Option<f64>,
}

/// One tree-view: its model, the visible rows and the pooled row nodes.
pub(crate) struct TreeView {
    pub node: NodeId,
    body: NodeId,
    line: NodeId,
    editor: NodeId,
    model: TreeModel,
    /// The app changed the model: build the visible rows again.
    dirty: bool,
    /// The rows must be filled again (selection, rows or drag changed).
    stale: bool,
    rows: Vec<Vis>,
    filter: Filter,
    slots: Vec<Slot>,
    /// Rows [first, last) shown by the slots.
    window: (usize, usize),
    /// Where Shift+click and Shift+arrows start.
    anchor: Option<ItemId>,
    /// A press on a selected item: a click without a drag selects only it.
    pending_click: Option<ItemId>,
    /// The item pressed on (not on a twirl or toggle): drags start from it.
    pressed: Option<ItemId>,
    /// Type-ahead text and the time of the last letter.
    find: (String, f64),
    drag: Option<Drag>,
    /// Scroll this item into view after the next layout.
    reveal: Option<ItemId>,
    renaming: Option<ItemId>,
    event: Option<TreeEvent>,
    /// The last row `index_of` found.
    hint: std::cell::Cell<usize>,
}

impl TreeView {
    /// Build the parts of a tree-view node.
    pub(crate) fn new(ui: &mut Ui, tn: &TreeNames, node: NodeId) -> Result<TreeView, Error> {
        let (body, line, editor) = if parts::built(ui, node, tn.body) {
            // made by another Widgets: keep the parts, drop its rows
            let body = parts::part(ui, node, 0)?;
            let line = children(ui, body).iter().copied().find(|&c| crate::tree::is(ui, c, tn.line)).ok_or(Error::InvalidHandle)?;
            for row in children(ui, body).to_vec() {
                if row != line {
                    ui.destroy(row)?;
                }
            }
            (body, line, parts::part(ui, node, 1)?)
        } else {
            let body = parts::add(ui, node, 0, "tree-body", "")?;
            let line = parts::add(ui, body, 0, "tree-drop-line", "")?;
            (body, line, parts::add(ui, node, 1, "tree-rename", "")?)
        };
        Ok(TreeView {
            node,
            body,
            line,
            editor,
            model: TreeModel::new(),
            dirty: true,
            stale: true,
            rows: Vec::new(),
            filter: Filter::default(),
            slots: Vec::new(),
            window: (0, 0),
            anchor: None,
            pending_click: None,
            pressed: None,
            find: (String::new(), f64::MIN),
            drag: None,
            reveal: None,
            renaming: None,
            event: None,
            hint: std::cell::Cell::new(0),
        })
    }

    fn row_height(&self, ui: &Ui, tn: &TreeNames) -> f32 {
        (number(ui, self.node, tn.row_height) as f32).max(1.0)
    }

    // ---- visible rows ---------------------------------------------------------

    fn filtering(&self) -> bool {
        !self.filter.lower.is_empty()
    }

    /// Is the item shown at all (the filter keeps it)?
    fn kept(&self, id: ItemId) -> bool {
        !self.filtering() || self.filter.marks[id.index()] & KEEP != 0
    }

    /// Are the item's children shown?
    fn is_open(&self, id: ItemId) -> bool {
        if self.filtering() { self.filter.marks[id.index()] & OPEN != 0 } else { self.model.item(id).expanded }
    }

    /// Does the item have children that can be shown?
    fn has_children(&self, id: ItemId) -> bool {
        if self.filtering() { self.filter.marks[id.index()] & HAS_KEPT_CHILD != 0 } else { !self.model.item(id).children().is_empty() }
    }

    fn set_open(&mut self, id: ItemId, on: bool) {
        if self.filtering() {
            let m = &mut self.filter.marks[id.index()];
            *m = if on { *m | OPEN } else { *m & !OPEN };
        } else {
            self.model.item_mut(id).expanded = on;
        }
    }

    /// Append the visible items of `start` (and below the open ones) at `depth`.
    fn walk(&self, start: &[ItemId], depth: u32, out: &mut Vec<Vis>) {
        let mut stack: Vec<Vis> = start.iter().rev().filter(|&&i| self.kept(i)).map(|&id| Vis { id, depth }).collect();
        while let Some(v) = stack.pop() {
            out.push(v);
            if self.is_open(v.id) {
                let kids = self.model.item(v.id).children();
                stack.extend(kids.iter().rev().filter(|&&i| self.kept(i)).map(|&id| Vis { id, depth: v.depth + 1 }));
            }
        }
    }

    /// Build the visible rows from the model.
    fn flatten(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        self.walk(self.model.roots(), 0, &mut rows);
        self.rows = rows;
        self.dirty = false;
        self.stale = true;
    }

    /// The rows below row `i` that are inside its item: (start, end).
    fn subtree(&self, i: usize) -> (usize, usize) {
        let d = self.rows[i].depth;
        let end = self.rows[i + 1..].iter().position(|v| v.depth <= d).map_or(self.rows.len(), |p| i + 1 + p);
        (i + 1, end)
    }

    /// Open or close the item of row `i` (and everything inside it when
    /// `all`): the rows inside it are spliced in or out.
    fn set_row_open(&mut self, i: usize, on: bool, all: bool) {
        let Vis { id, depth } = self.rows[i];
        if all {
            let mut stack = vec![id];
            while let Some(x) = stack.pop() {
                self.set_open(x, on);
                stack.extend(self.model.item(x).children().iter().copied());
            }
        } else {
            self.set_open(id, on);
        }
        let (a, b) = self.subtree(i);
        let mut below = Vec::new();
        if on {
            self.walk(self.model.item(id).children(), depth + 1, &mut below);
        }
        self.rows.splice(a..b, below);
        self.stale = true;
    }

    /// The visible row of an item.
    /// Looks near the last answer first: keys and clicks ask about the
    /// same few rows again and again.
    fn index_of(&self, id: ItemId) -> Option<usize> {
        let h = self.hint.get();
        let near = h.saturating_sub(2)..(h + 3).min(self.rows.len());
        let i = near.clone().find(|&i| self.rows[i].id == id).or_else(|| self.rows.iter().position(|v| v.id == id))?;
        self.hint.set(i);
        Some(i)
    }

    /// Apply the `filter` text: mark matching items and their parents.
    fn set_filter(&mut self, text: &str) {
        self.filter.text = text.to_string();
        self.filter.lower = text.trim().to_lowercase();
        self.filter.marks.clear();
        if self.filter.lower.is_empty() {
            return;
        }
        let n = self.model.capacity();
        self.filter.marks.resize(n, 0);
        for i in 0..n {
            let id = ItemId(i as u32);
            if !self.model.contains(id) || !contains_any_case(&self.model.item(id).label, &self.filter.lower) {
                continue;
            }
            self.filter.marks[i] |= KEEP;
            // parents show (open) with it; stop where that was done before
            let mut cur = self.model.parent(id);
            while let Some(p) = cur {
                let m = &mut self.filter.marks[p.index()];
                if *m & HAS_KEPT_CHILD != 0 {
                    break;
                }
                *m |= KEEP | HAS_KEPT_CHILD | OPEN;
                cur = self.model.parent(p);
            }
        }
    }

    // ---- syncing ------------------------------------------------------------------

    /// Follow the model, the filter property and the scroll position.
    /// Returns true if the rows changed.
    pub(crate) fn frame(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<bool, Error> {
        let filter = string(ui, self.node, tn.filter);
        if filter != self.filter.text || (self.dirty && self.filtering()) {
            self.set_filter(&filter);
            self.dirty = true;
        }
        if self.dirty {
            self.flatten();
        }
        self.refresh(ui, tn)
    }

    /// The first and last row to show for the scroll position.
    fn wanted_window(&self, ui: &Ui, rh: f32) -> (usize, usize, usize) {
        let view = ui.layout(self.node).map_or(0.0, |l| l.rect.height);
        let sy = ui.scroll_offset(self.node).1;
        let count = self.rows.len();
        let first = ((sy / rh) as usize).saturating_sub(OVERSCAN).min(count);
        let last = (((sy + view) / rh).ceil() as usize + OVERSCAN).min(count);
        // enough slots for any scroll position at this height
        let slots = (view / rh).ceil() as usize + 1 + 2 * OVERSCAN;
        (first, last, slots)
    }

    /// Size the body, scroll to `reveal`, and fill the rows of the window.
    /// Returns true if any row changed.
    fn refresh(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<bool, Error> {
        let rh = self.row_height(ui, tn);
        let count = self.rows.len();
        ui.set(self.body, atoms::HEIGHT, count as f32 * rh)?;
        self.scroll_into_view(ui, rh);
        let (first, last, want_slots) = self.wanted_window(ui, rh);
        if !self.stale && (first, last) == self.window && want_slots.min(count) <= self.slots.len() {
            return Ok(false);
        }
        self.stale = false;
        self.window = (first, last);
        let toggles = self.model.toggles.len();
        if self.slots.first().is_some_and(|s| s.toggles.len() != toggles) {
            for s in self.slots.drain(..) {
                ui.destroy(s.row)?;
            }
        }
        // no more rows than items: a small tree has few nodes
        while self.slots.len() < want_slots.min(count).max(last - first) {
            let slot = new_slot(ui, self.body, toggles)?;
            self.slots.push(slot);
            // a new slot count moves rows between slots
            for s in &mut self.slots {
                s.shown = None;
            }
        }
        let n = self.slots.len();
        let mut changed = false;
        for i in first..last {
            changed |= self.fill(ui, tn, i % n, i, rh)?;
        }
        // slots not in the window are hidden
        for s in &mut self.slots {
            if s.shown.as_ref().is_some_and(|sh| sh.index < first || sh.index >= last) || (s.shown.is_none() && !ui.has_class(s.row, "unused")) {
                s.shown = None;
                ui.set(s.row, atoms::DISPLAY, atoms::NONE)?;
                ui.set(s.row, atoms::CLASS, "unused")?;
                changed = true;
            }
        }
        self.place_editor(ui)?;
        self.draw_drop(ui, tn, rh)?;
        Ok(changed)
    }

    /// Show row `index` in slot `si`. Returns true if it changed.
    fn fill(&mut self, ui: &mut Ui, tn: &TreeNames, si: usize, index: usize, rh: f32) -> Result<bool, Error> {
        let Vis { id, depth } = self.rows[index];
        let item = self.model.item(id);
        let open = self.is_open(id);
        let leaf = !self.has_children(id);
        let drop_into = self.drag.as_ref().and_then(|d| d.target.as_ref()).is_some_and(|t| t.0 == index && t.1 == DropPosition::Into);
        let state = bit(item.selected(), SELECTED)
            | bit(self.model.active() == Some(id), ACTIVE)
            | bit(open && !leaf, IS_OPEN)
            | bit(leaf, LEAF)
            | bit(index % 2 == 1, ODD)
            | bit(drop_into, DROP_INTO);
        let renaming = self.renaming == Some(id);
        let slot = &mut self.slots[si];
        if let Some(s) = &slot.shown
            && s.index == index
            && s.id == id
            && s.depth == depth
            && s.state == state
            && s.flags == item.flags
            && s.icon == item.icon
            && s.label == item.label
            && s.renaming == renaming
        {
            return Ok(false);
        }
        let old = slot.shown.take();
        let row = slot.row;
        if old.is_none() {
            ui.set(row, atoms::DISPLAY, Value::Null)?;
        }
        ui.set(row, atoms::TOP, index as f32 * rh)?;
        ui.set(row, atoms::HEIGHT, rh)?;
        ui.set(row, atoms::CLASS, class_text(state))?;
        let indent = number(ui, self.node, tn.indent) as f32;
        ui.set(slot.indent, atoms::WIDTH, depth as f32 * indent)?;
        ui.set(slot.twirl, atoms::SRC, if open && !leaf { "rf-down" } else { "rf-right" })?;
        if old.as_ref().is_none_or(|o| o.icon != item.icon) {
            if item.icon.is_empty() {
                ui.set(slot.icon, atoms::DISPLAY, atoms::NONE)?;
            } else {
                ui.set(slot.icon, atoms::DISPLAY, Value::Null)?;
                ui.set(slot.icon, atoms::SRC, Value::String(item.icon.clone()))?;
            }
        }
        if old.as_ref().is_none_or(|o| o.label != item.label) {
            ui.set(slot.label, atoms::TEXT, item.label.as_str())?;
        }
        for (k, &t) in slot.toggles.iter().enumerate() {
            let on = item.flags & (1 << k) != 0;
            let spec = &self.model.toggles[k];
            ui.set(t, atoms::SRC, Value::String(if on { spec.on.clone() } else { spec.off.clone() }))?;
            ui.set(t, atoms::CLASS, if on { "" } else { "off" })?;
            ui.set(t, atoms::LABEL, Value::String(spec.name.clone()))?;
        }
        // what screen readers hear
        ui.set(row, tn.level, depth as i64 + 1)?;
        ui.set(row, tn.expanded, if leaf { atoms::NONE } else if open { tn.yes } else { tn.no })?;
        ui.set(row, tn.selected, item.selected())?;
        slot.shown = Some(Shown { index, id, depth, state, flags: item.flags, icon: item.icon.clone(), label: item.label.clone(), renaming });
        Ok(true)
    }

    /// Scroll so the `reveal` item is inside the view.
    fn scroll_into_view(&mut self, ui: &mut Ui, rh: f32) {
        let Some(id) = self.reveal else { return };
        let Some(i) = self.index_of(id) else {
            self.reveal = None;
            return;
        };
        let view = ui.layout(self.node).map_or(0.0, |l| l.rect.height);
        let (sx, sy) = ui.scroll_offset(self.node);
        let (top, bottom) = (i as f32 * rh, (i + 1) as f32 * rh);
        let to = if top < sy { top } else if bottom > sy + view { bottom - view } else { sy };
        let to = to.min((self.rows.len() as f32 * rh - view).max(0.0)).max(0.0);
        if to != sy {
            ui.set_scroll_offset(self.node, sx, to);
        }
        // the layout may not know the new height yet: try again next frame
        if ui.scroll_offset(self.node).1 == to {
            self.reveal = None;
        }
    }

    /// The slot whose row is `row`, and the row index it shows.
    fn slot_by_node(&self, row: NodeId) -> Option<(&Slot, usize)> {
        self.slots.iter().find(|s| s.row == row).and_then(|s| Some((s, s.shown.as_ref()?.index)))
    }

    /// The rename field goes into the row of the item being renamed, in
    /// place of its label; else it waits hidden at the end of the view.
    fn place_editor(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let at = self.renaming.and_then(|id| self.slots.iter().find(|s| s.shown.as_ref().is_some_and(|sh| sh.id == id))).map(|s| (s.row, s.label));
        let parent = crate::tree::parent(ui, self.editor);
        match at {
            Some((row, label)) => {
                if parent != Some(row) {
                    self.unplace_editor(ui)?;
                    let at = children(ui, row).iter().position(|&c| c == label).unwrap_or(0);
                    ui.insert_child(row, at + 1, self.editor)?;
                    parts::show(ui, label, false)?;
                    parts::show(ui, self.editor, true)?;
                }
            }
            None if parent != Some(self.node) => self.unplace_editor(ui)?,
            None => {}
        }
        Ok(())
    }

    /// Put the rename field back, hidden, and show the label it covered.
    fn unplace_editor(&self, ui: &mut Ui) -> Result<(), Error> {
        if let Some(row) = crate::tree::parent(ui, self.editor).filter(|&p| p != self.node)
            && let Some(s) = self.slots.iter().find(|s| s.row == row)
        {
            parts::show(ui, s.label, true)?;
        }
        ui.set(self.editor, atoms::DISPLAY, atoms::NONE)?;
        if crate::tree::parent(ui, self.editor) != Some(self.node) {
            ui.append_child(self.node, self.editor)?;
        }
        Ok(())
    }

    /// Show the insertion line for a Before / After drop.
    fn draw_drop(&mut self, ui: &mut Ui, tn: &TreeNames, rh: f32) -> Result<(), Error> {
        let line = match self.drag.as_ref().and_then(|d| d.target.as_ref()) {
            Some(&(i, pos @ (DropPosition::Before | DropPosition::After), _)) => Some((i, pos)),
            _ => None,
        };
        let Some((i, pos)) = line else {
            return ui.set(self.line, atoms::DISPLAY, atoms::NONE);
        };
        let indent = number(ui, self.node, tn.indent) as f32;
        let y = if pos == DropPosition::Before { i } else { i + 1 } as f32 * rh;
        parts::show(ui, self.line, true)?;
        ui.set(self.line, atoms::TOP, y - 1.0)?;
        ui.set(self.line, atoms::LEFT, self.rows[i].depth as f32 * indent)?;
        // the line paints over the rows
        if children(ui, self.body).last() != Some(&self.line) {
            ui.append_child(self.body, self.line)?;
        }
        Ok(())
    }

    /// Number of row nodes (for tests: it stays small with any model).
    pub(crate) fn node_count(&self) -> usize {
        self.slots.len()
    }
}

fn bit(on: bool, b: u8) -> u8 {
    if on { b } else { 0 }
}

/// The class attribute for row state bits.
fn class_text(state: u8) -> String {
    let names = [(SELECTED, "selected"), (ACTIVE, "active"), (IS_OPEN, "open"), (LEAF, "leaf"), (ODD, "odd"), (DROP_INTO, "drop-into")];
    let mut s = String::new();
    for (b, name) in names {
        if state & b != 0 {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(name);
        }
    }
    s
}

/// A new pooled row with its parts.
fn new_slot(ui: &mut Ui, body: NodeId, toggles: usize) -> Result<Slot, Error> {
    let row = parts::add(ui, body, usize::MAX, "tree-row", "unused")?;
    ui.set(row, atoms::DISPLAY, atoms::NONE)?;
    let indent = parts::add(ui, row, 0, "tree-indent", "")?;
    let twirl = parts::add(ui, row, 1, "tree-twirl", "")?;
    let icon = parts::add(ui, row, 2, "tree-icon", "")?;
    let label = parts::add(ui, row, 3, "tree-label", "")?;
    let toggles = (0..toggles).map(|k| parts::add(ui, row, 4 + k, "tree-toggle", "")).collect::<Result<Vec<_>, _>>()?;
    Ok(Slot { row, indent, twirl, icon, label, toggles, shown: None })
}

/// True if `hay` contains `needle` (already lower case), in any case.
fn contains_any_case(hay: &str, needle: &str) -> bool {
    if hay.is_ascii() && needle.is_ascii() {
        let (h, n) = (hay.as_bytes(), needle.as_bytes());
        return n.len() <= h.len() && h.windows(n.len()).any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b));
    }
    hay.to_lowercase().contains(needle)
}

/// True if `hay` starts with `prefix` (already lower case), in any case.
fn starts_any_case(hay: &str, prefix: &str) -> bool {
    let mut h = hay.chars().flat_map(char::to_lowercase);
    prefix.chars().all(|c| h.next() == Some(c))
}

// ---- the app's side ------------------------------------------------------------

impl Widgets {
    fn tree_index(&self, tree: NodeId) -> Option<usize> {
        self.trees.iter().position(|t| t.node == tree)
    }

    /// Show `model` in the tree-view `tree`.
    pub fn set_tree_model(&mut self, ui: &mut Ui, tree: NodeId, model: TreeModel) -> Result<(), Error> {
        if self.tree_index(tree).is_none() {
            self.sync_all(ui);
        }
        let i = self.tree_index(tree).ok_or(Error::InvalidArgument("set_tree_model takes a tree-view node"))?;
        let t = &mut self.trees[i];
        t.model = model;
        t.dirty = true;
        t.anchor = None;
        t.drag = None;
        t.filter.text = String::from("\u{0}");
        t.frame(ui, &self.n.tree)?;
        Ok(())
    }

    /// The model of a tree-view.
    pub fn tree_model(&self, tree: NodeId) -> Option<&TreeModel> {
        self.tree_index(tree).map(|i| &self.trees[i].model)
    }

    /// Change the model of a tree-view. The view follows at the next
    /// [`Widgets::frame`].
    pub fn tree_model_mut(&mut self, tree: NodeId) -> Option<&mut TreeModel> {
        let i = self.tree_index(tree)?;
        let t = &mut self.trees[i];
        t.dirty = true;
        Some(&mut t.model)
    }

    /// What happened, for the action the tree-view just sent.
    pub fn tree_event(&self, tree: NodeId) -> Option<&TreeEvent> {
        self.tree_index(tree).and_then(|i| self.trees[i].event.as_ref())
    }

    /// The visible items in order (expanded and kept by the filter).
    pub fn tree_visible(&self, tree: NodeId) -> Vec<ItemId> {
        self.tree_index(tree).map(|i| self.trees[i].rows.iter().map(|v| v.id).collect()).unwrap_or_default()
    }

    /// The row node that shows `item` now, if it is on screen.
    pub fn tree_row(&self, tree: NodeId, item: ItemId) -> Option<NodeId> {
        let t = &self.trees[self.tree_index(tree)?];
        t.slots.iter().find(|s| s.shown.as_ref().is_some_and(|sh| sh.id == item)).map(|s| s.row)
    }

    /// Number of row nodes the tree-view made (they are reused while scrolling).
    pub fn tree_row_nodes(&self, tree: NodeId) -> usize {
        self.tree_index(tree).map_or(0, |i| self.trees[i].node_count())
    }

    /// Scroll so `item` is on screen (its parents must be expanded).
    pub fn tree_reveal(&mut self, ui: &mut Ui, tree: NodeId, item: ItemId) -> Result<(), Error> {
        let i = self.tree_index(tree).ok_or(Error::InvalidHandle)?;
        let t = &mut self.trees[i];
        t.reveal = Some(item);
        t.frame(ui, &self.n.tree).map(|_| ())
    }

    /// Start renaming `item` in place, as F2 does.
    pub fn tree_rename(&mut self, ui: &mut Ui, tree: NodeId, item: ItemId) -> Result<(), Error> {
        let i = self.tree_index(tree).ok_or(Error::InvalidHandle)?;
        self.start_rename(ui, i, item)
    }

    /// Follow the trees' models, filters and scroll positions; auto-scroll
    /// and auto-expand while dragging. True if any row changed.
    pub(crate) fn trees_frame(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        let now = ui.now();
        self.trees.retain(|t| ui.context().node(t.node).is_some());
        for i in 0..self.trees.len() {
            changed |= self.drag_frame(ui, i, now);
            let r = self.trees[i].frame(ui, &self.n.tree);
            debug_assert!(r.is_ok(), "tree-view: {r:?}");
            changed |= r.unwrap_or(false);
        }
        changed
    }

    /// Make a TreeView for every new tree-view node.
    pub(crate) fn find_trees(&mut self, ui: &mut Ui, nodes: &[NodeId]) {
        for &node in nodes {
            if self.tree_index(node).is_none() {
                match TreeView::new(ui, &self.n.tree, node) {
                    Ok(t) => self.trees.push(t),
                    Err(e) => debug_assert!(false, "tree-view: {e}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_matching() {
        assert!(contains_any_case("Big Cube.003", "cube"));
        assert!(!contains_any_case("Light", "cube"));
        assert!(contains_any_case("Würfel", "würf"));
        assert!(starts_any_case("Camera", "cam"));
        assert!(!starts_any_case("Ca", "cam"));
        assert_eq!(class_text(SELECTED | LEAF), "selected leaf");
    }
}
