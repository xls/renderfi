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
//! An expand or collapse slides (by click, keys or code): a gap opens or
//! shuts below the item, the rows after it move with the gap's edge, and
//! the item's rows fade in or out as the edge passes them. Only the rows
//! on screen move, by a transform and an opacity, so opening an item with
//! 10,000 children costs no more per frame than opening one with ten.
//! Opened or closed again while it slides, it turns where it is. The CSS
//! variables `--tree-expand-time` (default `150ms`; `0` turns the slide
//! off) and `--tree-expand-easing` (default `ease-out`) on the tree-view
//! set it; with reduced motion ([`Ui::set_reduced_motion`]) it does not
//! slide.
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
//! # Row templates and columns
//!
//! ```text
//! <tree-view on-edit="layer.edit" on-sort="layer.sort">
//!   <tree-columns>
//!     <tree-column sort="label">Layer</tree-column>
//!     <tree-column width="34">On</tree-column>
//!   </tree-columns>
//!   <tree-template>
//!     <tree-cell><tree-indent/><tree-twirl/><tree-label/></tree-cell>
//!     <tree-cell><checkbox checked={item.visible}/></tree-cell>
//!   </tree-template>
//! </tree-view>
//! ```
//!
//! With a `tree-template` child every row is built from that markup: any
//! nodes and widgets. `{item.x}` binds a property to field `x` of the
//! row's item ([`Item::fields`]; `label`, `icon` and `id` are the item's
//! own). The parts `tree-indent`, `tree-twirl`, `tree-icon`, `tree-label`
//! and `tree-toggle` are filled by the view as in the built-in row.
//!
//! - The template is built once per pooled row, with a data scope of its
//!   own (the engine's `repeat` bindings). Showing another item in a row
//!   sets only the fields that differ.
//! - When the user changes a bound property (a checkbox, a select, a
//!   number), the view writes it to the item's field and sends `on-edit`
//!   with the item id as payload ([`TreeEvent::Edit`]). The model is
//!   up to date before the app sees the actions of that input.
//!   [`Widgets::tree_item_at`] gives the item of any node in a row.
//! - A press on a widget in a row is the widget's: it does not select.
//!   Tab goes from the tree-view into the widgets of the active row and
//!   through them, then out of the tree; Escape goes back to the
//!   tree-view. Keys in a row widget are never type-ahead.
//! - A popup opened from a row closes when the view scrolls. A row that
//!   gets another item gives the focus to the tree-view.
//! - `tree-columns` is a header that stays at the top. The k-th
//!   `tree-cell` of every row is as wide as the k-th `tree-column` (no
//!   `width`: the room left). The user resizes a column by its right
//!   edge. A click on a column with a `sort` key turns its `order` and
//!   sends `on-sort` ([`TreeEvent::Sort`]); the app sorts the model
//!   ([`TreeModel::sort_by`]).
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
//! | `on-edit` | `edit` | a field of an item (a widget in a template row) |
//! | `on-sort` | `sort` | nothing: the app sorts the model |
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
use crate::tree::{add_type, children, inside, metric, prop, string, type_id, type_of, var_number};
use renderfi::{Atom, Context, Easing, Error, Kind, NodeId, TypeId, Ui, Value, atoms};
use std::sync::Arc;

/// Rows built above and below the view, so small scrolls need no work.
const OVERSCAN: usize = 4;
/// The narrowest a column gets when its edge is dragged.
const MIN_COLUMN: f32 = 24.0;
/// Seconds an expand or collapse slides when the skin does not set
/// `--tree-expand-time`.
const EXPAND_TIME: f64 = 0.15;
/// The most rows that slide in or out: more than a view holds.
const MAX_SLIDING: usize = 256;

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
    /// The user changed a widget in a template row: `field` of `item` has
    /// the new value.
    Edit { item: ItemId, field: Arc<str> },
    /// The user clicked column number `column` to sort by its `sort` key.
    /// The model is not sorted yet (see [`TreeModel::sort_by`]).
    Sort { column: usize, key: Arc<str>, descending: bool },
}

/// Type ids and property atoms of the tree-view, looked up once.
#[derive(Clone, Copy)]
pub(crate) struct TreeNames {
    pub view: TypeId,
    pub body: TypeId,
    pub line: TypeId,
    pub twirl: TypeId,
    pub template: TypeId,
    pub indent_part: TypeId,
    pub icon: TypeId,
    pub label: TypeId,
    pub toggle: TypeId,
    pub cell: TypeId,
    pub columns: TypeId,
    pub column: TypeId,
    pub on_edit: Atom,
    pub on_sort: Atom,
    pub sort: Atom,
    pub order: Atom,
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
    pub row_index: Atom,
    pub row_count: Atom,
    pub col_count: Atom,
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
            template: type_id(ui, "tree-template")?,
            indent_part: type_id(ui, "tree-indent")?,
            icon: type_id(ui, "tree-icon")?,
            label: type_id(ui, "tree-label")?,
            toggle: type_id(ui, "tree-toggle")?,
            cell: type_id(ui, "tree-cell")?,
            columns: type_id(ui, "tree-columns")?,
            column: type_id(ui, "tree-column")?,
            on_edit: a("on-edit"),
            on_sort: a("on-sort"),
            sort: a("sort"),
            order: a("order"),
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
            row_index: a("row-index"),
            row_count: a("row-count"),
            col_count: a("col-count"),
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
            s("on-edit", "Action name sent when the user changed a widget in a template row (event 'edit'; the payload is the item id)."),
            s("on-sort", "Action name sent when the user clicked a tree-column with a sort key (event 'sort'; the payload is the key); the app sorts the model."),
        ])?;
    add_type(ctx, "tree-columns", "box", "Inside a tree-view: the header of a tree table, a row of tree-column. It stays at the top while the rows scroll.",
        &[("role", "row"), ("position", "absolute"), ("left", "0"), ("right", "0"), ("top", "0"), ("height", "22"), ("flex-direction", "row"), ("align-items", "center")], vec![])?;
    add_type(ctx, "tree-column", "box", "A column of a tree table: the k-th tree-cell of every row is as wide as the k-th column (a column without a width takes the room left). Drag its right edge to resize it; a click sorts when `sort` is set.",
        &[("on-click", action::TREE_COLUMN), ("role", "columnheader"), ("focusable", "false"), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0"), ("overflow", "hidden")],
        vec![
            s("sort", "The key sent with on-sort when the user clicks the column. Empty: a click does nothing."),
            s("order", "'asc' or 'desc' while the rows are sorted by this column (shows an arrow). The view sets it on a click."),
        ])?;
    add_type(ctx, "tree-column-grip", "box", "The right edge of a tree-column: drag it to resize the column. Made by the widget.",
        &[("on-drag", action::TREE_GRIP), ("on-click", action::TREE_GRIP), ("focusable", "false"), ("position", "absolute"), ("right", "0"), ("top", "0"), ("bottom", "0"), ("width", "6"), ("cursor", "ew-resize")], vec![])?;
    add_type(ctx, "tree-template", "box", "Inside a tree-view: the markup of one row, with {item.field} bindings. Not shown itself.", &[("display", "none")], vec![])?;
    add_type(ctx, "tree-cell", "box", "A cell of a template row: the k-th cell is as wide as the k-th tree-column.",
        &[("role", "cell"), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0"), ("overflow", "hidden")], vec![])?;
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
    /// A row that is closing: its item is no longer a visible row, it only
    /// slides away (see `Expand`).
    ghost: bool,
}

/// Where a field of a template row comes from.
enum Source {
    /// `{item.label}`, `{item.icon}`, `{item.id}`: the item itself.
    Label,
    Icon,
    Id,
    /// `{item.<name>}`: one of [`Item::fields`].
    Named(Arc<str>),
}

impl Source {
    fn new(name: &str) -> Source {
        match name {
            "label" => Source::Label,
            "icon" => Source::Icon,
            "id" => Source::Id,
            _ => Source::Named(name.into()),
        }
    }

    fn name(&self) -> Arc<str> {
        match self {
            Source::Label => "label".into(),
            Source::Icon => "icon".into(),
            Source::Id => "id".into(),
            Source::Named(n) => n.clone(),
        }
    }

    /// Is `shown` the value the item has now? (Compares without making a value.)
    fn same(&self, shown: &Value, item: &Item, id: ItemId) -> bool {
        match (self, shown) {
            (Source::Label, Value::String(s)) => **s == *item.label,
            (Source::Icon, Value::String(s)) => *s == item.icon,
            (Source::Id, Value::Int(i)) => *i == id.0 as i64,
            (Source::Named(n), v) => item.field(n).unwrap_or(&Value::Null) == v,
            _ => false,
        }
    }

    fn value(&self, item: &Item, id: ItemId) -> Value {
        match self {
            Source::Label => Value::from(item.label.as_str()),
            Source::Icon => Value::String(item.icon.clone()),
            Source::Id => Value::Int(id.0 as i64),
            Source::Named(n) => item.field(n).cloned().unwrap_or(Value::Null),
        }
    }
}

/// A field a template row shows: the data path its bindings read, and
/// the value there now.
struct Field {
    source: Source,
    path: String,
    value: Value,
}

/// A binding of a template row: a property that shows a field.
struct Bind {
    field: usize,
    node: NodeId,
    prop: Atom,
    /// The property's value when the view last set it. Another value
    /// means the user changed the widget.
    seen: Value,
}

/// A pooled row and its parts. A template row has only the parts its
/// markup has.
struct Slot {
    row: NodeId,
    indent: Option<NodeId>,
    twirl: Option<NodeId>,
    icon: Option<NodeId>,
    label: Option<NodeId>,
    toggles: Vec<NodeId>,
    /// Template rows: what `{item.x}` bindings they have.
    fields: Vec<Field>,
    binds: Vec<Bind>,
    /// The `tree-cell`s, in order (columns size them).
    cells: Vec<NodeId>,
    shown: Option<Shown>,
    /// Not in the window now: `display: none`.
    hidden: bool,
    /// The slide of an expand or collapse: (offset down in pixels, opacity).
    moved: (f32, f32),
}

impl Slot {
    /// What the row shows, unless it is a closing row that only slides away.
    fn live(&self) -> Option<&Shown> {
        self.shown.as_ref().filter(|s| !s.ghost)
    }
}

/// An item that was just opened or closed, for the slide to start at the
/// next refresh (it knows the view's height and the clock).
struct Toggled {
    item: ItemId,
    opening: bool,
    /// How many rows are inside it.
    count: usize,
    /// Closing: the first rows that were inside it, to slide away.
    ghosts: Vec<Vis>,
}

/// An expand or collapse that slides. Only rows on screen move, by a
/// transform and an opacity: nothing is laid out again but the rows that
/// come into view. Below the item a gap opens from 0 to the height of its
/// rows (at most a view), or shuts: the rows after it move with the gap's
/// edge, and the item's own rows fade in (or out) as the edge passes them.
struct Expand {
    item: ItemId,
    opening: bool,
    count: usize,
    ghosts: Vec<Vis>,
    /// The most drawer rows that show (the view's height in rows, plus one).
    cap: usize,
    /// The open part of the drawer in pixels: from, to.
    from: f32,
    to: f32,
    start: f64,
    duration: f64,
    easing: Easing,
    /// The time of the last frame.
    last: f64,
}

impl Expand {
    /// The open part of the drawer now, and whether the slide is over.
    fn gap(&self, now: f64) -> (f32, bool) {
        let t = ((now - self.start) / self.duration).clamp(0.0, 1.0) as f32;
        (self.from + (self.to - self.from) * self.easing.apply(t), t >= 1.0)
    }
}

/// A column of the header.
struct Column {
    node: NodeId,
    /// The sort arrow (an svg part).
    arrow: NodeId,
    /// The width the cells have now: pixels, or None for "the room left".
    /// The outer None: not applied yet.
    width: Option<Option<f32>>,
    /// The `order` shown by the arrow: 0 none, 1 asc, 2 desc.
    order: u8,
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
    /// The `tree-template` child, if markup gave one: rows are built from it.
    template: Option<NodeId>,
    /// The `tree-columns` child, if markup gave one, and its columns.
    header: Option<NodeId>,
    columns: Vec<Column>,
    /// The rows and columns told to screen readers (a tree with columns
    /// is a table for them).
    table_size: (usize, usize),
    /// How far the rows start below the top of the content box: the part
    /// of the header that covers it.
    header_height: f32,
    /// The header's `left` and `right`, so it is as wide as the rows.
    header_inset: (f32, f32),
    /// The scroll position the header was moved to.
    header_at: std::cell::Cell<f32>,
    /// The width of the column whose edge is dragged, at the start.
    resize_from: f32,
    /// `paint_version` when the template rows were last checked for edits.
    scanned: u64,
    /// Rows whose bindings changed since `Widgets` last looked, and whether
    /// each shows another item now (or none).
    touched: Vec<(NodeId, bool)>,
    /// The scroll position at the last refresh, and if it changed since
    /// `Widgets` last looked.
    scroll_seen: f32,
    scrolled: bool,
    model: TreeModel,
    /// The app changed the model: build the visible rows again.
    dirty: bool,
    /// The rows must be filled again (selection, rows or drag changed).
    stale: bool,
    /// The row height and the indent the rows were placed with. A skin
    /// can change them.
    metrics: (f32, f32),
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
    /// An item opened or closed since the last refresh.
    toggled: Option<Toggled>,
    /// The slide of the last expand or collapse, while it runs.
    expand: Option<Expand>,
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
        let template = children(ui, node).iter().copied().find(|&c| crate::tree::is(ui, c, tn.template) && ui.has_template(c));
        Ok(TreeView {
            node,
            body,
            line,
            editor,
            template,
            header: children(ui, node).iter().copied().find(|&c| crate::tree::is(ui, c, tn.columns)),
            columns: Vec::new(),
            table_size: (0, 0),
            header_height: 0.0,
            header_inset: (0.0, 0.0),
            header_at: std::cell::Cell::new(0.0),
            resize_from: 0.0,
            scanned: u64::MAX,
            touched: Vec::new(),
            scroll_seen: 0.0,
            scrolled: false,
            model: TreeModel::new(),
            dirty: true,
            stale: true,
            metrics: (0.0, 0.0),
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
            toggled: None,
            expand: None,
        })
    }

    fn row_height(&self, ui: &Ui, tn: &TreeNames) -> f32 {
        (metric(ui, self.node, tn.row_height) as f32).max(1.0)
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
        // the rows are new: nothing slides
        self.toggled = None;
        self.expand = None;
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
        let count = if on { below.len() } else { b - a };
        let ghosts: Vec<Vis> = self.rows.splice(a..b, below).take(if on { 0 } else { MAX_SLIDING }).collect();
        self.stale = true;
        self.toggled = (count > 0).then_some(Toggled { item: id, opening: on, count, ghosts });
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
        // an even number: a slot then shows only odd or only even rows, so
        // its `odd` class (and the styles of all its parts) stays while scrolling
        let slots = ((view / rh).ceil() as usize + 2 + 2 * OVERSCAN) & !1;
        (first, last, slots)
    }

    /// Size the body, scroll to `reveal`, and fill the rows of the window.
    /// Returns true if any row changed.
    fn refresh(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<bool, Error> {
        let rh = self.row_height(ui, tn);
        let metrics = (rh, metric(ui, self.node, tn.indent) as f32);
        if metrics != self.metrics {
            // another skin: every row is placed again
            self.metrics = metrics;
            self.stale = true;
            for s in &mut self.slots {
                s.shown = None;
            }
        }
        let count = self.rows.len();
        ui.set(self.body, atoms::HEIGHT, count as f32 * rh)?;
        self.scroll_into_view(ui, rh);
        let sy = ui.scroll_offset(self.node).1;
        if sy != self.scroll_seen {
            self.scroll_seen = sy;
            self.scrolled = true;
        }
        let columns_changed = self.sync_columns(ui, tn)?;
        // with columns: all its rows and columns, for screen readers
        if !self.columns.is_empty() && self.table_size != (count, self.columns.len()) {
            self.table_size = (count, self.columns.len());
            ui.set(self.node, tn.row_count, count as i64)?;
            ui.set(self.node, tn.col_count, self.columns.len() as i64)?;
        }
        if let Some(t) = self.toggled.take() {
            self.start_expand(ui, t, rh);
        }
        if let Some(changed) = self.refresh_expanding(ui, tn, rh)? {
            self.place_editor(ui)?;
            self.draw_drop(ui, tn, rh)?;
            return Ok(changed || columns_changed);
        }
        if self.slots.iter().any(|s| s.moved != (0.0, 1.0) || s.shown.as_ref().is_some_and(|sh| sh.ghost)) {
            // a slide ended: every row back in place, filled the usual way
            for s in &mut self.slots {
                set_move(ui, s, 0.0, 1.0)?;
                s.shown = None;
            }
            self.stale = true;
        }
        let (first, last, want_slots) = self.wanted_window(ui, rh);
        if !self.stale && (first, last) == self.window && want_slots.min(count) <= self.slots.len() {
            return Ok(columns_changed);
        }
        self.stale = false;
        self.window = (first, last);
        let toggles = self.model.toggles.len();
        if self.template.is_none() && self.slots.first().is_some_and(|s| s.toggles.len() != toggles) {
            for s in self.slots.drain(..) {
                ui.destroy(s.row)?;
            }
        }
        // no more rows than items: a small tree has few nodes
        while self.slots.len() < want_slots.min(count).max(last - first) {
            self.add_slot(ui, tn)?;
            // a new slot count moves rows between slots
            for s in &mut self.slots {
                s.shown = None;
            }
        }
        let n = self.slots.len();
        let mut changed = false;
        for i in first..last {
            changed |= self.fill(ui, tn, i % n, i, self.rows[i], false, rh)?;
        }
        // slots not in the window are hidden
        for s in &mut self.slots {
            if s.shown.as_ref().is_some_and(|sh| sh.index < first || sh.index >= last) || (s.shown.is_none() && !s.hidden) {
                hide(ui, s, &mut self.touched)?;
                changed = true;
            }
        }
        self.place_editor(ui)?;
        self.draw_drop(ui, tn, rh)?;
        Ok(changed)
    }

    /// One more pooled row.
    fn add_slot(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<(), Error> {
        let slot = match self.template {
            Some(t) => template_slot(ui, tn, self.node, self.body, t, self.slots.len())?,
            None => new_slot(ui, self.body, self.model.toggles.len())?,
        };
        size_cells(ui, &slot, &self.columns)?;
        self.slots.push(slot);
        Ok(())
    }

    /// Start the slide of an item that was opened or closed. Its time and
    /// curve come from the CSS variables `--tree-expand-time` (0: no slide)
    /// and `--tree-expand-easing`; with reduced motion, or while rows are
    /// dragged, it does not slide. Opened or closed again while it slides,
    /// it turns where it is.
    fn start_expand(&mut self, ui: &Ui, t: Toggled, rh: f32) {
        let time = if ui.reduced_motion() || self.drag.is_some() { 0.0 } else { var_number(ui, self.node, "--tree-expand-time", EXPAND_TIME) };
        if time <= 0.0 {
            self.expand = None;
            return;
        }
        let easing = ui.css_var(self.node, "--tree-expand-easing").and_then(|e| Easing::parse(e.trim())).unwrap_or(Easing::CubicBezier(0.0, 0.0, 0.58, 1.0));
        let view = ui.layout(self.node).map_or(0.0, |l| l.rect.height);
        let cap = ((view / rh).ceil() as usize + 1).min(MAX_SLIDING);
        let full = t.count.min(cap) as f32 * rh;
        let now = ui.now();
        let from = match &self.expand {
            Some(e) if e.item == t.item => e.gap(now).0.min(full),
            _ if t.opening => 0.0,
            _ => full,
        };
        let to = if t.opening { full } else { 0.0 };
        // a turn half way takes the part of the time that is left
        let duration = time * f64::from(((to - from).abs() / full.max(1.0)).clamp(0.05, 1.0));
        self.expand = Some(Expand { item: t.item, opening: t.opening, count: t.count, ghosts: t.ghosts, cap, from, to, start: now, duration, easing, last: now });
    }

    /// While a slide runs: show the rows on screen where they are in it.
    /// None when no slide runs (it may have ended now).
    fn refresh_expanding(&mut self, ui: &mut Ui, tn: &TreeNames, rh: f32) -> Result<Option<bool>, Error> {
        let Some(e) = self.expand.as_mut() else { return Ok(None) };
        let now = ui.now();
        e.last = now;
        let (gap, done) = e.gap(now);
        let (item, opening, count, cap) = (e.item, e.opening, e.count, e.cap);
        let at = if done { None } else { self.index_of(item) };
        let Some(at) = at else {
            self.expand = None;
            return Ok(None);
        };
        // (row index, item, closing row, offset, opacity) of the rows on screen
        let mut show: Vec<(usize, Vis, bool, f32, f32)> = Vec::new();
        let view = ui.layout(self.node).map_or(0.0, |l| l.rect.height);
        let sy = ui.scroll_offset(self.node).1;
        let (top, bottom) = (sy - OVERSCAN as f32 * rh, sy + view + OVERSCAN as f32 * rh);
        let below = at + 1;
        // the rows above the drawer and the item itself stay
        let first = ((top / rh).floor().max(0.0) as usize).min(below);
        for i in first..((bottom / rh).ceil().max(0.0) as usize).min(below) {
            show.push((i, self.rows[i], false, 0.0, 1.0));
        }
        // the item's rows stay in place and show as the edge passes them
        for k in 0..count.min(cap) {
            let y = (below + k) as f32 * rh;
            let shown = (gap - k as f32 * rh) / rh;
            let vis = if opening { self.rows.get(below + k).copied() } else { self.ghosts_of(k) };
            if let Some(vis) = vis.filter(|_| shown > 0.0 && y + rh > top && y < bottom) {
                show.push((below + k, vis, !opening, 0.0, shown.min(1.0)));
            }
        }
        // the rows after the item's rows follow the drawer's edge
        let inside = if opening { count } else { 0 };
        let off = gap - inside as f32 * rh;
        let from = (((top - off) / rh).floor().max(0.0) as usize).max(below + inside);
        let to = (((bottom - off) / rh).ceil().max(0.0) as usize).min(self.rows.len());
        for i in from..to {
            show.push((i, self.rows[i], false, off, 1.0));
        }
        // a row keeps its slot while it stays on screen; new ones take free slots
        let mut taken = vec![false; self.slots.len()];
        let mut slot_of: Vec<Option<usize>> = vec![None; show.len()];
        for (j, &(index, vis, ghost, ..)) in show.iter().enumerate() {
            let same = |s: &Slot| s.shown.as_ref().is_some_and(|sh| sh.index == index && sh.id == vis.id && sh.ghost == ghost);
            if let Some(si) = (0..self.slots.len()).find(|&si| !taken[si] && same(&self.slots[si])) {
                taken[si] = true;
                slot_of[j] = Some(si);
            }
        }
        let mut changed = false;
        for (j, &(index, vis, ghost, offset, opacity)) in show.iter().enumerate() {
            let si = match slot_of[j].or_else(|| (0..self.slots.len()).find(|&si| !taken[si])) {
                Some(si) => si,
                None => {
                    self.add_slot(ui, tn)?;
                    taken.push(false);
                    self.slots.len() - 1
                }
            };
            taken[si] = true;
            changed |= self.fill(ui, tn, si, index, vis, ghost, rh)?;
            changed |= set_move(ui, &mut self.slots[si], offset, opacity)?;
        }
        for (si, s) in self.slots.iter_mut().enumerate() {
            if !taken[si] && !s.hidden {
                hide(ui, s, &mut self.touched)?;
                changed = true;
            }
        }
        // the window is not the usual one: fill it again once the slide ends
        self.stale = true;
        Ok(Some(changed))
    }

    /// Closing row `k` of the slide (the k-th row that was inside the item).
    fn ghosts_of(&self, k: usize) -> Option<Vis> {
        self.expand.as_ref().and_then(|e| e.ghosts.get(k).copied())
    }

    /// Show `vis`, row `index`, in slot `si`; `ghost`: a closing row that
    /// only slides away. Returns true if it changed.
    #[allow(clippy::too_many_arguments)]
    fn fill(&mut self, ui: &mut Ui, tn: &TreeNames, si: usize, index: usize, vis: Vis, ghost: bool, rh: f32) -> Result<bool, Error> {
        let Vis { id, depth } = vis;
        let item = self.model.item(id);
        let open = self.is_open(id);
        let leaf = !self.has_children(id);
        let drop_into = !ghost && self.drag.as_ref().and_then(|d| d.target.as_ref()).is_some_and(|t| t.0 == index && t.1 == DropPosition::Into);
        let state = bit(item.selected(), SELECTED)
            | bit(self.model.active() == Some(id), ACTIVE)
            | bit(open && !leaf, IS_OPEN)
            | bit(leaf, LEAF)
            | bit(index % 2 == 1, ODD)
            | bit(drop_into, DROP_INTO);
        let renaming = self.renaming == Some(id);
        let slot = &mut self.slots[si];
        // template rows: the fields the bindings show
        let bound = !slot.fields.is_empty() && bind_fields(ui, slot, item, id);
        if bound {
            self.touched.push((slot.row, slot.shown.as_ref().is_some_and(|s| s.id != id)));
        }
        if let Some(s) = &slot.shown
            && s.index == index
            && s.id == id
            && s.depth == depth
            && s.state == state
            && s.flags == item.flags
            && s.icon == item.icon
            && s.label == item.label
            && s.renaming == renaming
            && s.ghost == ghost
        {
            return Ok(bound);
        }
        let old = slot.shown.take();
        let row = slot.row;
        if old.as_ref().is_some_and(|o| o.ghost) != ghost {
            // a closing row cannot be pointed at
            ui.set(row, atoms::POINTER_EVENTS, if ghost { Value::Atom(atoms::NONE) } else { Value::Null })?;
        }
        if slot.hidden {
            ui.set(row, atoms::DISPLAY, Value::Null)?;
            slot.hidden = false;
        }
        ui.set(row, atoms::TOP, index as f32 * rh)?;
        ui.set(row, atoms::HEIGHT, rh)?;
        ui.set(row, atoms::CLASS, class_text(state))?;
        let indent = metric(ui, self.node, tn.indent) as f32;
        if let Some(n) = slot.indent {
            ui.set(n, atoms::WIDTH, depth as f32 * indent)?;
        }
        if let Some(n) = slot.twirl {
            ui.set(n, atoms::SRC, if open && !leaf { "rf-down" } else { "rf-right" })?;
        }
        if let Some(n) = slot.icon
            && old.as_ref().is_none_or(|o| o.icon != item.icon)
        {
            if item.icon.is_empty() {
                ui.set(n, atoms::DISPLAY, atoms::NONE)?;
            } else {
                ui.set(n, atoms::DISPLAY, Value::Null)?;
                ui.set(n, atoms::SRC, Value::String(item.icon.clone()))?;
            }
        }
        if let Some(n) = slot.label
            && old.as_ref().is_none_or(|o| o.label != item.label)
        {
            ui.set(n, atoms::TEXT, item.label.as_str())?;
        }
        // a template may have more toggle parts than the model has toggles
        for (k, (&t, spec)) in slot.toggles.iter().zip(&self.model.toggles).enumerate() {
            let on = item.flags & (1 << k) != 0;
            ui.set(t, atoms::SRC, Value::String(if on { spec.on.clone() } else { spec.off.clone() }))?;
            ui.set(t, atoms::CLASS, if on { "" } else { "off" })?;
            ui.set(t, atoms::LABEL, Value::String(spec.name.clone()))?;
        }
        // what screen readers hear
        ui.set(row, tn.level, depth as i64 + 1)?;
        if !self.columns.is_empty() {
            // a tree table: the row's place among all rows
            ui.set(row, tn.row_index, index as i64)?;
        }
        ui.set(row, tn.expanded, if leaf { atoms::NONE } else if open { tn.yes } else { tn.no })?;
        ui.set(row, tn.selected, item.selected())?;
        slot.shown = Some(Shown { index, id, depth, state, flags: item.flags, icon: item.icon.clone(), label: item.label.clone(), renaming, ghost });
        Ok(true)
    }

    /// Scroll so the `reveal` item is inside the view.
    fn scroll_into_view(&mut self, ui: &mut Ui, rh: f32) {
        let Some(id) = self.reveal else { return };
        let Some(i) = self.index_of(id) else {
            self.reveal = None;
            return;
        };
        // the header covers the top of the view
        let view = ui.layout(self.node).map_or(0.0, |l| l.rect.height) - self.header_height;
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
        self.slots.iter().find(|s| s.row == row).and_then(|s| Some((s, s.live()?.index)))
    }

    /// The rename field goes into the row of the item being renamed, in
    /// place of its label; else it waits hidden at the end of the view.
    fn place_editor(&mut self, ui: &mut Ui) -> Result<(), Error> {
        // a template row without a label part cannot be renamed in place
        let at = self.renaming.and_then(|id| self.slots.iter().find(|s| s.live().is_some_and(|sh| sh.id == id))).and_then(|s| Some((s.row, s.label?)));
        let parent = crate::tree::parent(ui, self.editor);
        match at {
            Some((row, label)) => {
                let holder = crate::tree::parent(ui, label).unwrap_or(row);
                if parent != Some(holder) {
                    self.unplace_editor(ui)?;
                    // next to the label, wherever the template put it
                    let at = children(ui, holder).iter().position(|&c| c == label).unwrap_or(0);
                    ui.insert_child(holder, at + 1, self.editor)?;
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
        if let Some(holder) = crate::tree::parent(ui, self.editor).filter(|&p| p != self.node)
            && let Some(label) = self.slots.iter().filter_map(|s| s.label).find(|&l| crate::tree::parent(ui, l) == Some(holder))
        {
            parts::show(ui, label, true)?;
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
        let indent = metric(ui, self.node, tn.indent) as f32;
        let y = if pos == DropPosition::Before { i } else { i + 1 } as f32 * rh;
        parts::show(ui, self.line, true)?;
        ui.set(self.line, atoms::TOP, y - 1.0)?;
        // the line starts where the row's text does
        let (near, far) = if crate::tree::is_rtl(ui, self.node) { (atoms::RIGHT, atoms::LEFT) } else { (atoms::LEFT, atoms::RIGHT) };
        ui.set(self.line, near, self.rows[i].depth as f32 * indent)?;
        ui.set(self.line, far, 0.0)?;
        // the line paints over the rows
        if children(ui, self.body).last() != Some(&self.line) {
            ui.append_child(self.body, self.line)?;
        }
        Ok(())
    }

    /// Keep the header at the top of the view, find its columns, show
    /// their sort arrows and give their widths to the cells of the rows.
    /// Returns true if a width changed.
    fn sync_columns(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<bool, Error> {
        let Some(header) = self.header else { return Ok(false) };
        self.stick_header(ui)?;
        // the header lies over the top of the view (also over its padding),
        // as wide as the rows; the rows start below it
        if let (Some(view), Some(h)) = (ui.layout(self.node).map(|l| l.content), ui.layout(header).map(|l| l.rect)) {
            let inset = (self.header_inset.0 + view.x - h.x, self.header_inset.1 + (h.x + h.width) - (view.x + view.width));
            if (inset.0 - self.header_inset.0).abs() > 0.01 || (inset.1 - self.header_inset.1).abs() > 0.01 {
                self.header_inset = inset;
                ui.set(header, atoms::LEFT, inset.0)?;
                ui.set(header, atoms::RIGHT, inset.1)?;
            }
            let height = (h.y + h.height - view.y).max(0.0);
            if height != self.header_height {
                self.header_height = height;
                ui.set(self.body, atoms::MARGIN, Value::Edges([height, 0.0, 0.0, 0.0]))?;
            }
        }
        // new columns get their parts: the sort arrow and the edge to drag
        let is_column = |c: &&NodeId| crate::tree::is(ui, **c, tn.column);
        if !children(ui, header).iter().filter(is_column).eq(self.columns.iter().map(|c| &c.node)) {
            let nodes: Vec<NodeId> = children(ui, header).iter().filter(is_column).copied().collect();
            self.columns.clear();
            for node in nodes {
                let arrow = match children(ui, node).iter().rev().nth(1).copied().filter(|&a| ui.has_class(a, "tree-column-arrow")) {
                    Some(a) => a,
                    None => {
                        let arrow = parts::icon(ui, node, usize::MAX, "rf-up", "tree-column-arrow")?;
                        parts::add(ui, node, usize::MAX, "tree-column-grip", "")?;
                        arrow
                    }
                };
                self.columns.push(Column { node, arrow, width: None, order: u8::MAX });
            }
        }
        let mut changed = false;
        for c in &mut self.columns {
            let order = match string(ui, c.node, tn.order).as_str() {
                "asc" => 1,
                "desc" => 2,
                _ => 0,
            };
            if order != c.order {
                c.order = order;
                parts::show(ui, c.arrow, order != 0)?;
                ui.set(c.arrow, atoms::SRC, if order == 2 { "rf-down" } else { "rf-up" })?;
            }
            let width = match ui.get(c.node, atoms::WIDTH) {
                Ok(Value::Length(l)) if l.unit == renderfi::LengthUnit::Px => Some(l.value),
                _ => None,
            };
            if c.width != Some(width) {
                c.width = Some(width);
                // a column without a width takes the room that is left
                ui.set(c.node, atoms::FLEX_GROW, if width.is_some() { 0.0 } else { 1.0 })?;
                ui.set(c.node, atoms::FLEX_BASIS, if width.is_some() { Value::Null } else { Value::from(0.0) })?;
                changed = true;
            }
        }
        if changed {
            for slot in &self.slots {
                size_cells(ui, slot, &self.columns)?;
            }
        }
        Ok(changed)
    }

    /// Keep the header at the top of the view while the rows scroll. A
    /// transform moves it: scrolling needs no new layout.
    fn stick_header(&self, ui: &mut Ui) -> Result<(), Error> {
        let Some(header) = self.header else { return Ok(()) };
        let sy = ui.scroll_offset(self.node).1;
        if sy == self.header_at.get() {
            return Ok(());
        }
        self.header_at.set(sy);
        ui.set(header, atoms::TRANSFORM, if sy == 0.0 { Value::Null } else { Value::from(format!("translate(0, {sy}px)")) })
    }

    /// Template rows: find properties the user changed (a checkbox, a
    /// select, a typed number), write them to the fields of their items
    /// and to the row's other bindings of the field. Returns the last
    /// edit: the item and the field's name.
    fn take_edits(&mut self, ui: &mut Ui) -> Option<(ItemId, Arc<str>)> {
        let mut edit = None;
        for slot in &mut self.slots {
            let Some(id) = slot.live().map(|s| s.id).filter(|&id| self.model.contains(id)) else { continue };
            for b in 0..slot.binds.len() {
                let Bind { field, node, prop, .. } = slot.binds[b];
                let Ok(now) = ui.get(node, prop) else { continue };
                if now == slot.binds[b].seen {
                    continue;
                }
                let f = &mut slot.fields[field];
                let item = self.model.item_mut(id);
                match (&f.source, &now) {
                    (Source::Label, Value::String(s)) => item.label = s.to_string(),
                    (Source::Named(n), _) => item.set_field(n, now.clone()),
                    // the id and the icon are not for editing
                    _ => {
                        slot.binds[b].seen = now;
                        continue;
                    }
                }
                f.value = now.clone();
                let _ = ui.set_data(&f.path, now);
                edit = Some((id, f.source.name()));
                see(ui, &mut slot.binds, field);
                self.stale = true;
            }
        }
        edit
    }

    /// The slot whose row holds `node`.
    fn slot_at(&self, ui: &Ui, node: NodeId) -> Option<&Slot> {
        self.slots.iter().find(|s| inside(ui, node, s.row))
    }

    /// Number of row nodes (for tests: it stays small with any model).
    pub(crate) fn node_count(&self) -> usize {
        self.slots.len()
    }
}

/// Hide a pooled row that shows nothing now.
fn hide(ui: &mut Ui, s: &mut Slot, touched: &mut Vec<(NodeId, bool)>) -> Result<(), Error> {
    if s.shown.take().is_some() && !s.binds.is_empty() {
        touched.push((s.row, true));
    }
    // the class stays: the row comes back without new styles
    ui.set(s.row, atoms::DISPLAY, atoms::NONE)?;
    s.hidden = true;
    Ok(())
}

/// Move a row by `offset` pixels down and fade it to `opacity`: only
/// painting changes. True if it changed.
fn set_move(ui: &mut Ui, s: &mut Slot, offset: f32, opacity: f32) -> Result<bool, Error> {
    if s.moved == (offset, opacity) {
        return Ok(false);
    }
    if s.moved.0 != offset {
        ui.set(s.row, atoms::TRANSFORM, if offset == 0.0 { Value::Null } else { Value::from(format!("translate(0, {offset}px)")) })?;
    }
    if s.moved.1 != opacity {
        ui.set(s.row, atoms::OPACITY, if opacity >= 1.0 { Value::Null } else { Value::from(f64::from(opacity)) })?;
    }
    s.moved = (offset, opacity);
    Ok(true)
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
    let row = parts::add(ui, body, usize::MAX, "tree-row", "")?;
    ui.set(row, atoms::DISPLAY, atoms::NONE)?;
    let indent = parts::add(ui, row, 0, "tree-indent", "")?;
    let twirl = parts::add(ui, row, 1, "tree-twirl", "")?;
    let icon = parts::add(ui, row, 2, "tree-icon", "")?;
    let label = parts::add(ui, row, 3, "tree-label", "")?;
    let toggles = (0..toggles).map(|k| parts::add(ui, row, 4 + k, "tree-toggle", "")).collect::<Result<Vec<_>, _>>()?;
    Ok(Slot { row, indent: Some(indent), twirl: Some(twirl), icon: Some(icon), label: Some(label), toggles, fields: Vec::new(), binds: Vec::new(), cells: Vec::new(), shown: None, hidden: true, moved: (0.0, 1.0) })
}

/// A new pooled row built from the template node `template`. Slot `k` of
/// the view has its own data scope: `{item.x}` in the row reads the path
/// `<scope>.x`, and showing an item is setting those few values.
fn template_slot(ui: &mut Ui, tn: &TreeNames, tree: NodeId, body: NodeId, template: NodeId, k: usize) -> Result<Slot, Error> {
    let row = parts::add(ui, body, usize::MAX, "tree-row", "")?;
    ui.set(row, atoms::DISPLAY, atoms::NONE)?;
    let scope = format!("rf-tree.t{}-{}.s{k}", tree.index().unwrap_or(0), tree.generation());
    for n in ui.instantiate_template(template, &scope) {
        ui.append_child(row, n)?;
    }
    let mut slot = Slot { row, indent: None, twirl: None, icon: None, label: None, toggles: Vec::new(), fields: Vec::new(), binds: Vec::new(), cells: Vec::new(), shown: None, hidden: true, moved: (0.0, 1.0) };
    // the parts the view fills itself, by type, in tree order
    let mut stack: Vec<NodeId> = children(ui, row).iter().rev().copied().collect();
    while let Some(n) = stack.pop() {
        let first = |part: &mut Option<NodeId>| *part = part.or(Some(n));
        match type_of(ui, n) {
            Some(t) if t == tn.indent_part => first(&mut slot.indent),
            Some(t) if t == tn.twirl => first(&mut slot.twirl),
            Some(t) if t == tn.icon => first(&mut slot.icon),
            Some(t) if t == tn.label => first(&mut slot.label),
            Some(t) if t == tn.toggle => slot.toggles.push(n),
            Some(t) if t == tn.cell => slot.cells.push(n),
            _ => {}
        }
        stack.extend(children(ui, n).iter().rev());
    }
    for (name, node, prop) in ui.bindings_under(&scope) {
        let field = match slot.fields.iter().position(|f| f.path.len() == scope.len() + 1 + name.len() && f.path.ends_with(&name)) {
            Some(i) => i,
            None => {
                slot.fields.push(Field { source: Source::new(&name), path: format!("{scope}.{name}"), value: Value::Null });
                slot.fields.len() - 1
            }
        };
        let seen = ui.get(node, prop).unwrap_or(Value::Null);
        slot.binds.push(Bind { field, node, prop, seen });
    }
    Ok(slot)
}

/// Make the cells of a row as wide as the columns.
fn size_cells(ui: &mut Ui, slot: &Slot, columns: &[Column]) -> Result<(), Error> {
    for (&cell, c) in slot.cells.iter().zip(columns) {
        match c.width.flatten() {
            Some(w) => {
                ui.set(cell, atoms::WIDTH, w)?;
                ui.set(cell, atoms::FLEX_GROW, 0.0)?;
                ui.set(cell, atoms::FLEX_BASIS, Value::Null)?;
            }
            None => {
                ui.set(cell, atoms::WIDTH, Value::Null)?;
                ui.set(cell, atoms::FLEX_GROW, 1.0)?;
                ui.set(cell, atoms::FLEX_BASIS, 0.0)?;
            }
        }
    }
    Ok(())
}

/// What the bindings of a field show now: the properties as they are
/// after the engine took the value (a number may have become a length).
fn see(ui: &Ui, binds: &mut [Bind], field: usize) {
    for b in binds.iter_mut().filter(|b| b.field == field) {
        b.seen = ui.get(b.node, b.prop).unwrap_or(Value::Null);
    }
}

/// Show `item` in a template row: set the fields that differ from what
/// the row shows. Returns true if any did.
fn bind_fields(ui: &mut Ui, slot: &mut Slot, item: &Item, id: ItemId) -> bool {
    let mut changed = false;
    for i in 0..slot.fields.len() {
        let f = &mut slot.fields[i];
        if f.source.same(&f.value, item, id) {
            continue;
        }
        f.value = f.source.value(item, id);
        // a value a property cannot take leaves that property as it was
        let _ = ui.set_data(&f.path, f.value.clone());
        see(ui, &mut slot.binds, i);
        changed = true;
    }
    changed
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
        self.tree_frame(ui, i)?;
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
        t.slots.iter().find(|s| s.live().is_some_and(|sh| sh.id == item)).map(|s| s.row)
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
        self.tree_frame(ui, i).map(|_| ())
    }

    /// Start renaming `item` in place, as F2 does.
    pub fn tree_rename(&mut self, ui: &mut Ui, tree: NodeId, item: ItemId) -> Result<(), Error> {
        let i = self.tree_index(tree).ok_or(Error::InvalidHandle)?;
        self.start_rename(ui, i, item)
    }

    /// The tree-view and the item of the row that `node` is in: for the
    /// actions of widgets in template rows (`action.node`).
    pub fn tree_item_at(&self, ui: &Ui, node: NodeId) -> Option<(NodeId, ItemId)> {
        let t = self.trees.iter().find(|t| inside(ui, node, t.body))?;
        Some((t.node, t.slot_at(ui, node)?.live()?.id))
    }

    /// Bring tree `ti` in line with its model, filter and scroll position.
    /// Edits in template rows are kept first; the widgets in rows that
    /// show something new are synced after. True if any row changed.
    pub(crate) fn tree_frame(&mut self, ui: &mut Ui, ti: usize) -> Result<bool, Error> {
        let tn = self.n.tree;
        self.tree_edit(ui, ti);
        let changed = self.trees[ti].frame(ui, &tn)?;
        self.tree_after(ui, ti);
        Ok(changed)
    }

    /// After an input event: write what the user changed in template rows
    /// back to the items and tell the app (`on-edit`); keep the column
    /// headers at the top when the event scrolled a view.
    pub(crate) fn trees_after_input(&mut self, ui: &mut Ui) {
        for ti in 0..self.trees.len() {
            self.tree_edit(ui, ti);
            let r = self.trees[ti].stick_header(ui);
            debug_assert!(r.is_ok(), "tree header: {r:?}");
        }
    }

    /// A click on a column with a `sort` key: the order turns (ascending
    /// first), the other columns lose theirs, and the app hears `on-sort`.
    pub(crate) fn tree_column_sort(&mut self, ui: &mut Ui, a: &renderfi::Action) -> Result<(), Error> {
        let tn = self.n.tree;
        let key = string(ui, a.node, tn.sort);
        let Some(ti) = crate::tree::closest(ui, a.node, tn.view).and_then(|v| self.tree_index(v)) else { return Ok(()) };
        let Some(column) = self.trees[ti].columns.iter().position(|c| c.node == a.node).filter(|_| !key.is_empty()) else { return Ok(()) };
        let descending = string(ui, a.node, tn.order) == "asc";
        for (k, c) in self.trees[ti].columns.iter().enumerate() {
            let order = if k != column { "" } else if descending { "desc" } else { "asc" };
            ui.set(c.node, tn.order, order)?;
        }
        let at = self.out.len();
        self.tree_emit(ui, ti, tn.on_sort, "sort", TreeEvent::Sort { column, key: key.as_str().into(), descending }, None);
        if let Some(a) = self.out.get_mut(at) {
            a.payload = Value::from(key.as_str());
        }
        self.tree_frame(ui, ti).map(|_| ())
    }

    /// A drag of the right edge of a column: its width follows.
    pub(crate) fn tree_column_resize(&mut self, ui: &mut Ui, a: &renderfi::Action) -> Result<(), Error> {
        let tn = self.n.tree;
        let Some(column) = crate::tree::parent(ui, a.node) else { return Ok(()) };
        let Some(ti) = crate::tree::closest(ui, column, tn.view).and_then(|v| self.tree_index(v)) else { return Ok(()) };
        if a.event == "drag-start" {
            self.trees[ti].resize_from = ui.layout(column).map_or(0.0, |l| l.rect.width);
        }
        let width = (self.trees[ti].resize_from + a.dx).round().max(MIN_COLUMN);
        ui.set(column, atoms::WIDTH, width)?;
        self.tree_frame(ui, ti).map(|_| ())
    }

    fn tree_edit(&mut self, ui: &mut Ui, ti: usize) {
        let t = &mut self.trees[ti];
        // nothing changed anywhere since the last look: nothing to find
        if t.template.is_none() || t.scanned == ui.context().paint_version() {
            return;
        }
        let edit = t.take_edits(ui);
        t.scanned = ui.context().paint_version();
        if let Some((item, field)) = edit {
            let at = self.out.len();
            self.tree_emit(ui, ti, self.n.tree.on_edit, "edit", TreeEvent::Edit { item, field }, None);
            if let Some(a) = self.out.get_mut(at) {
                a.payload = Value::Int(item.0 as i64);
            }
        }
    }

    /// After the rows of a template tree were filled: sync the widgets in
    /// rows that show new values. A row that shows another item gives up
    /// the focus (to the tree-view) and its popup closes; a popup opened
    /// from a row also closes when the view scrolls.
    pub(crate) fn tree_after(&mut self, ui: &mut Ui, ti: usize) {
        let t = &mut self.trees[ti];
        if t.template.is_none() {
            return;
        }
        let scrolled = std::mem::take(&mut t.scrolled);
        if t.touched.is_empty() && !scrolled {
            return;
        }
        let mut touched = std::mem::take(&mut t.touched);
        let (node, body, editor) = (t.node, t.body, t.editor);
        let moved = |ui: &Ui, n: NodeId| touched.iter().any(|&(row, moved)| moved && inside(ui, n, row));
        if let Some(owner) = self.popup.as_ref().map(|p| p.owner)
            && inside(ui, owner, body)
            && (scrolled || moved(ui, owner))
        {
            self.close_popup(ui);
        }
        if self.edit.is_some_and(|e| moved(ui, e)) {
            self.cancel_edit(ui);
        }
        if ui.focused().is_some_and(|f| f != editor && moved(ui, f)) {
            ui.focus(Some(node));
        }
        // the widgets in the rows: their parts follow the new values now
        let mut widgets = Vec::new();
        let mut stack: Vec<NodeId> = touched.iter().map(|t| t.0).collect();
        while let Some(n) = stack.pop() {
            if let Some(kind) = type_of(ui, n).and_then(|ty| self.kind(ty)) {
                widgets.push((n, kind));
            }
            stack.extend(children(ui, n));
        }
        for (n, kind) in widgets {
            let r = self.sync_kind(ui, n, kind);
            debug_assert!(r.is_ok(), "sync in a tree row: {r:?}");
        }
        touched.clear();
        self.trees[ti].touched = touched;
    }

    /// The template tree that has the focus `f`, and the row `f` is in
    /// (None: the tree-view itself has it).
    fn tree_focus(&self, ui: &Ui, f: NodeId) -> Option<(usize, Option<NodeId>)> {
        let ti = self.trees.iter().position(|t| t.template.is_some() && (t.node == f || inside(ui, f, t.body)))?;
        Some((ti, self.trees[ti].slot_at(ui, f).map(|s| s.row)))
    }

    /// Tab in a tree-view with a row template. From the tree-view it goes
    /// into the widgets of the active item's row; in a row it steps
    /// through the row's widgets; past the last one it leaves the tree
    /// (Shift+Tab before the first one goes back to the tree-view).
    /// Returns false when the core's Tab should run.
    pub(crate) fn tree_tab(&mut self, ui: &mut Ui, forward: bool) -> bool {
        let Some(f) = ui.focused() else { return false };
        let Some((ti, row)) = self.tree_focus(ui, f) else { return false };
        let t = &self.trees[ti];
        let node = t.node;
        // the next node after the tree-view that is not inside it
        let leave = |ui: &mut Ui| {
            let order: Vec<NodeId> = ui.focus_order(None).into_iter().filter(|&n| n == node || !inside(ui, n, node)).collect();
            if let Some(i) = order.iter().position(|&n| n == node) {
                ui.focus(Some(order[(i + 1) % order.len()]));
            }
        };
        match row {
            None if !forward => return false,
            None => {
                let row = t.model.active().and_then(|a| t.slots.iter().find(|s| s.live().is_some_and(|sh| sh.id == a))).map(|s| s.row);
                match row.and_then(|r| ui.focus_order(Some(r)).first().copied()) {
                    Some(first) => ui.focus(Some(first)),
                    None => leave(ui),
                }
            }
            Some(row) => {
                let list = ui.focus_order(Some(row));
                match (list.iter().position(|&n| n == f), forward) {
                    (Some(i), true) if i + 1 < list.len() => ui.focus(Some(list[i + 1])),
                    (Some(i), false) if i > 0 => ui.focus(Some(list[i - 1])),
                    (_, false) => ui.focus(Some(node)),
                    (_, true) => leave(ui),
                }
            }
        }
        true
    }

    /// The core's Tab moved the focus from `before` into a row of a
    /// template tree (rows are reused, so their order means nothing):
    /// the tree-view itself takes it.
    pub(crate) fn tree_tab_landed(&mut self, ui: &mut Ui, before: Option<NodeId>) {
        let Some((ti, Some(_))) = ui.focused().and_then(|f| self.tree_focus(ui, f)) else { return };
        let node = self.trees[ti].node;
        if !before.is_some_and(|b| inside(ui, b, node)) {
            ui.focus(Some(node));
        }
    }

    /// Escape in a widget of a template row: back to the tree-view, where
    /// the arrow keys move between rows. True if it did that.
    pub(crate) fn tree_escape(&mut self, ui: &mut Ui) -> bool {
        match ui.focused().and_then(|f| self.tree_focus(ui, f)) {
            Some((ti, Some(_))) => {
                let node = self.trees[ti].node;
                ui.focus(Some(node));
                true
            }
            _ => false,
        }
    }

    /// Is the press or click on `target` for a widget inside the row (a
    /// checkbox, a field, a button), not for the row?
    pub(crate) fn tree_row_widget(&self, ui: &Ui, ti: usize, target: NodeId, row: NodeId) -> bool {
        self.trees[ti].template.is_some() && crate::tree::ancestors(ui, target).take_while(|&n| n != row).any(|n| ui.can_focus(n))
    }

    /// Follow the trees' models, filters and scroll positions; auto-scroll
    /// and auto-expand while dragging. True if any row changed.
    pub(crate) fn trees_frame(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        let now = ui.now();
        self.trees.retain(|t| ui.context().node(t.node).is_some());
        for i in 0..self.trees.len() {
            changed |= self.drag_frame(ui, i, now);
            let r = self.tree_frame(ui, i);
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
