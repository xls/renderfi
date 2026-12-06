//! `tree-view`: a fast outliner / scene-graph editor, like Blender's.
//!
//! ```text
//! <tree-view id="outliner" row-height="20" indent="16" filter="" guides="true"
//!            on-change="outliner.select" on-move="outliner.move" on-rename="outliner.rename"
//!            on-toggle="outliner.toggle" on-expand="outliner.expand" on-activate="outliner.open"
//!            on-load="outliner.load" on-context-menu="outliner.menu"/>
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
//! An expand or collapse slides, however it happens: a click, keys, a
//! drag that rests on an item, or the app (a change of `expanded` in the
//! model). A gap opens or shuts below the item, the rows after it move
//! with the gap's edge, and the item's rows fade in or out as the edge
//! passes them (see `slide.rs`). Only the rows on screen move, by a
//! transform and an opacity. Slides that overlap add up, and an item
//! opened or closed again while it slides turns where it is. The CSS
//! variables `--rf-tree-expand-time` (default `150ms`; `0` turns the slide
//! off) and `--rf-tree-expand-easing` (default `ease-out`) set it; with
//! reduced motion ([`Ui::set_reduced_motion`]) it does not slide.
//!
//! # What the user can do
//!
//! - Click selects, Ctrl+click adds or removes, Shift+click selects a range.
//! - Click the twirl to expand or collapse; Shift+click does the whole subtree.
//! - Keys (the WAI-ARIA tree pattern): Up/Down, Home/End, PageUp/PageDown
//!   move (Shift extends the selection, Ctrl moves without selecting,
//!   Space then selects); Left collapses or goes to the parent, Right
//!   expands or goes to the first child; `*` expands the siblings of the
//!   active item; Enter activates it (`on-activate`); Ctrl+A selects all;
//!   letters find the next item that starts with them (type-ahead).
//! - F2 renames in place (Enter keeps, Escape throws away); a double-click
//!   does too, unless `on-activate` is set (then it activates).
//! - Right-click sends `on-context-menu`; answer it with
//!   `Widgets::open_context_menu`.
//! - The icons at the right (see [`TreeModel::toggles`]) switch a flag.
//! - Drag items above, below or into another item. An insertion line or a
//!   highlight shows where they go; a closed item opens when the pointer
//!   rests on it, and the view scrolls near its edges. The drop sends
//!   `on-move`; apply it with [`TreeModel::apply_move`].
//! - The `filter` property shows only items whose label contains it (any
//!   case), with their parents; the matching part of each label is a
//!   `tree-match` span.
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
//!   <tree-template kind="folder">...</tree-template>
//! </tree-view>
//! ```
//!
//! With a `tree-template` child every row is built from that markup: any
//! nodes, widgets and components. `{item.x}` binds a property to field `x`
//! of the row's item ([`Item::fields`]; `label`, `icon` and `id` are the
//! item's own). The parts `tree-indent`, `tree-twirl`,
//! `tree-icon`, `tree-label` and `tree-toggle` are filled by the view as
//! in the built-in row. A template with `kind="folder"` builds the rows of
//! items of that [`Item::kind`]; the one without a kind builds the others
//! (none: they get the built-in row). `kind="loading"` builds the loading
//! row of a lazy item.
//!
//! - Each template is built once per pooled row, with a data scope of its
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
//!   edge.
//! - A click on a column with a `sort` key (`label` or a field name)
//!   sorts the model by it ([`TreeModel::set_sort`]): ascending first,
//!   then the other way at each click. The column's `order` shows an
//!   arrow, and the view sends `on-sort` ([`TreeEvent::Sort`]). Fields
//!   compare by type (numbers by value, text with [`natural_cmp`]); the
//!   children of each item are sorted among themselves; open items, the
//!   selection and the scroll position stay. `folders-first` on the
//!   tree-view puts folders first. The model keeps the order when items
//!   are added or moved.
//!
//! # Lazy children
//!
//! An item with [`Item::lazy`] set has a twirl before it has children.
//! Opened, it shows a loading row (class `loading`, the text of the
//! `loading-text` property) and the view asks for the children once: by
//! the loader of [`Widgets::set_tree_loader`], or else with `on-load`
//! ([`TreeEvent::Load`], payload the item id). Add the children and call
//! [`TreeModel::set_loaded`], now or later (an async load). A tree with
//! neither a loader nor `on-load` cannot get the children: it logs a
//! warning that names the tree and the item ([`Ui::take_warnings`]) and
//! shows the item as empty.
//!
//! # Events
//!
//! The view changes the selection, the expanded state, the toggles and the
//! labels in its model itself and sends an action named by the property:
//!
//! | property | event | what changed |
//! |---|---|---|
//! | `on-change` | `change` | the selection or the active item |
//! | `on-expand` | `expand`, `collapse` | an item was opened or closed by the user |
//! | `on-activate` | `activate` | nothing: Enter or a double-click on an item |
//! | `on-toggle` | `toggle` | a toggle flag |
//! | `on-rename` | `rename` | a label |
//! | `on-move` | `move` | nothing yet: the app applies the move |
//! | `on-load` | `load` | nothing: the app adds the children of a lazy item |
//! | `on-context-menu` | `context-menu` | nothing: open a menu at the action's x, y |
//! | `on-edit` | `edit` | a field of an item (a widget in a template row) |
//! | `on-sort` | `sort` | the order of the items (the view sorted them) |
//!
//! [`Widgets::tree_event`] tells the details ([`TreeEvent`]) while the app
//! handles the action.
//!
//! # Looks
//!
//! Parts: `tree-body` (as tall as all rows), `tree-row` (classes
//! `selected`, `active`, `open`, `leaf`, `odd`, `drop-into`, `loading`,
//! and the item's kind), and in each row `tree-indent` (with a
//! `tree-guide` per level when `guides` is on), `tree-twirl`, `tree-icon`,
//! `tree-label` (with a `tree-match` span while filtering),
//! `tree-toggle` (class `off`); `tree-drop-line` (class `before` or
//! `after`) and `tree-rename` (the input for renaming). Rows have the
//! role `treeitem` with their level, expanded and selected state.

mod input;
mod model;
mod slide;

pub use model::{DropPosition, Item, ItemId, Toggle, TreeModel, TreeMove, TreeSort, natural_cmp};

use super::{Widgets, action, parts};
use crate::reuse::{Bound, Window};
use crate::tree::{add_type, children, flag, inside, metric, prop, string, type_id, type_of, var_number};
use renderfi::{Atom, Context, Easing, Error, Kind, NodeId, TypeId, Ui, Value, atoms};
use std::collections::{HashMap as FastMap, HashSet as FastSet};
use slide::{Geo, Show, Slide};
use std::sync::Arc;

/// The narrowest a column gets when its edge is dragged.
const MIN_COLUMN: f32 = 24.0;
/// Seconds an expand or collapse slides when the skin does not set
/// `--rf-tree-expand-time`.
const EXPAND_TIME: f64 = 0.15;
/// Where the line of a `tree-guide` is, from the start of its level,
/// when the skin does not set `--rf-tree-guide-offset`: under the middle of
/// the parent's twirl.
const GUIDE_OFFSET: f64 = 7.0;

/// The app's answer to "the children of this lazy item, please": it adds
/// them to the model and calls [`TreeModel::set_loaded`] (see
/// [`Widgets::set_tree_loader`]).
pub type TreeLoader = Box<dyn FnMut(&mut TreeModel, ItemId) + Send>;

/// What happened, for the action the view just sent.
#[derive(Clone, Debug, PartialEq)]
pub enum TreeEvent {
    /// The selection or the active item changed (read them from the model).
    Select,
    /// The user opened (`open`) or closed `item`.
    Expand { item: ItemId, open: bool },
    /// Enter or a double-click on `item` (with `on-activate` set).
    Activate { item: ItemId },
    /// Toggle `toggle` of `item` was switched to `on`.
    Toggle { item: ItemId, toggle: usize, on: bool },
    /// `item` was renamed; its label is new, `old` was the label before.
    Rename { item: ItemId, old: String },
    /// Items were dropped. The model is not changed yet.
    Move(TreeMove),
    /// The lazy `item` was opened: add its children (see [`Item::lazy`]).
    Load { item: ItemId },
    /// A right-click, on an item (now selected) or on empty space.
    ContextMenu { item: Option<ItemId> },
    /// The user changed a widget in a template row: `field` of `item` has
    /// the new value.
    Edit { item: ItemId, field: Arc<str> },
    /// The user clicked column number `column`, which sorts by its `sort`
    /// key. The view has sorted the model already ([`TreeModel::set_sort`]);
    /// an app that wants another order sorts it again here.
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
    pub on_expand: Atom,
    pub on_activate: Atom,
    pub on_load: Atom,
    pub sort: Atom,
    pub order: Atom,
    pub folders_first: Atom,
    pub kind: Atom,
    pub guides: Atom,
    pub loading_text: Atom,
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
            on_expand: a("on-expand"),
            on_activate: a("on-activate"),
            on_load: a("on-load"),
            sort: a("sort"),
            order: a("order"),
            folders_first: a("folders-first"),
            kind: a("kind"),
            guides: a("guides"),
            loading_text: a("loading-text"),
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
        &[("on-key", action::KEY), ("on-press", action::TREE), ("role", "tree"), ("overflow", "scroll"), ("scrollbar-gutter", "stable"), ("flex-direction", "column"), ("focusable", "true")],
        vec![
            f("row-height", 20.0, "Height of every row in pixels."),
            f("indent", 16.0, "Indent per level in pixels."),
            s("filter", "Show only items whose label contains this text (any case), with their parents. The matching part of a label is a tree-match span."),
            prop("guides", Kind::Bool, false, "Draw indentation guides: a tree-guide line per level in every row's tree-indent."),
            prop("folders-first", Kind::Bool, false, "A click on a tree-column sorts folders (items with children, lazy items and items of kind 'folder') before the other items, in both directions."),
            prop("loading-text", Kind::String, "Loading…", "The text of the loading row of a lazy item whose children have not come yet."),
            s("on-change", "Action name sent when the selection or the active item changes."),
            s("on-expand", "Action name sent when the user opened (event 'expand') or closed (event 'collapse') an item; the payload is the item id."),
            s("on-activate", "Action name sent on Enter or a double-click on an item (event 'activate'; the payload is the item id). Set: a double-click no longer renames."),
            s("on-load", "Action name sent when a lazy item was opened and needs its children (event 'load'; the payload is the item id)."),
            s("on-move", "Action name sent when items are dropped (event 'move'); the app applies the move."),
            s("on-rename", "Action name sent when an item was renamed (event 'rename')."),
            s("on-toggle", "Action name sent when a toggle icon of a row was switched (event 'toggle')."),
            s("on-context-menu", "Action name sent on a right-click (event 'context-menu')."),
            s("on-edit", "Action name sent when the user changed a widget in a template row (event 'edit'; the payload is the item id)."),
            s("on-sort", "Action name sent when the user clicked a tree-column with a sort key (event 'sort'; the payload is the key). The view has sorted the model already."),
        ])?;
    add_type(ctx, "tree-columns", "box", "Inside a tree-view: the header of a tree table, a row of tree-column. It stays at the top while the rows scroll.",
        &[("role", "row"), ("position", "absolute"), ("left", "0"), ("right", "0"), ("top", "0"), ("height", "22"), ("flex-direction", "row"), ("align-items", "center")], vec![])?;
    add_type(ctx, "tree-column", "box", "A column of a tree table: the k-th tree-cell of every row is as wide as the k-th column (a column without a width takes the room left). Drag its right edge to resize it; a click sorts when `sort` is set.",
        &[("on-click", action::TREE_COLUMN), ("role", "columnheader"), ("focusable", "false"), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0"), ("overflow", "hidden")],
        vec![
            s("sort", "What a click on the column sorts by: 'label' or the name of an item field (numbers by value, text in natural order). Empty: a click does nothing."),
            s("order", "'asc' or 'desc' while the rows are sorted by this column (shows an arrow). The view sets it from the model's sort. Set in markup, it sorts a new model."),
        ])?;
    add_type(ctx, "tree-column-grip", "box", "The right edge of a tree-column: drag it to resize the column. Made by the widget.",
        &[("on-drag", action::TREE_GRIP), ("on-click", action::TREE_GRIP), ("focusable", "false"), ("position", "absolute"), ("right", "0"), ("top", "0"), ("bottom", "0"), ("width", "6"), ("cursor", "ew-resize")], vec![])?;
    add_type(ctx, "tree-template", "box", "Inside a tree-view: the markup of one row, with {item.field} bindings. Not shown itself. With `kind`, it builds the rows of items of that kind ('loading': the loading row of a lazy item).",
        &[("display", "none")], vec![s("kind", "The kind of item whose rows this template builds (Item::kind). Empty: every other item.")])?;
    add_type(ctx, "tree-cell", "box", "A cell of a template row: the k-th cell is as wide as the k-th tree-column.",
        &[("role", "cell"), ("flex-direction", "row"), ("align-items", "center"), ("align-self", "stretch"), ("flex-shrink", "0"), ("overflow", "hidden")], vec![])?;
    add_type(ctx, "tree-body", "box", "Holds the rows of a tree-view; as tall as all visible rows. Made by the widget.", &[("flex-shrink", "0")], vec![])?;
    add_type(ctx, "tree-row", "box", "A row of a tree-view. Rows are reused while scrolling. Made by the widget.",
        &[("on-press", action::TREE), ("on-click", action::TREE), ("on-double-click", action::TREE), ("on-drag", action::TREE), ("focusable", "false"),
          ("role", "treeitem"), ("position", "absolute"), ("left", "0"), ("right", "0"), ("flex-direction", "row"), ("align-items", "center"), ("overflow", "hidden")], vec![])?;
    add_type(ctx, "tree-indent", "box", "The space before a row's twirl, as wide as its level. Holds the tree-guide lines. Made by the widget.",
        &[("flex-shrink", "0"), ("align-self", "stretch"), ("flex-direction", "row"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "tree-guide", "box", "An indentation guide: the line of one level in a row's tree-indent (tree-view guides='true'). Its background-color is the line's color; --rf-tree-guide-width and --rf-tree-guide-offset on the tree-view set its width and place. Made by the widget.",
        &[("flex-shrink", "0"), ("align-self", "stretch"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "tree-twirl", "svg", "The arrow that expands and collapses a row. Replace it with the CSS icon property. Made by the widget.", &[("flex-shrink", "0"), ("width", "16"), ("height", "16")], vec![])?;
    add_type(ctx, "tree-icon", "svg", "The icon of a row. Made by the widget.", &[("flex-shrink", "0"), ("width", "16"), ("height", "16"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "tree-label", "text", "The label of a row. Made by the widget.",
        &[("flex-grow", "1"), ("flex-shrink", "1"), ("min-width", "0"), ("white-space", "nowrap"), ("overflow", "hidden"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "tree-match", "span", "The part of a row's label that matches the filter. Made by the widget.", &[], vec![])?;
    add_type(ctx, "tree-toggle", "svg", "A toggle icon at the right of a row (class off when off). Made by the widget.",
        &[("flex-shrink", "0"), ("width", "16"), ("height", "16"), ("cursor", "pointer")], vec![])?;
    add_type(ctx, "tree-drop-line", "box", "Shows where dragged rows would go (class before or after). Made by the widget.",
        &[("position", "absolute"), ("pointer-events", "none"), ("height", "2"), ("right", "0"), ("display", "none")], vec![])?;
    add_type(ctx, "tree-rename", "input", "The text field for renaming a row. Made by the widget.",
        &[("on-submit", action::TREE_RENAME), ("flex-grow", "1"), ("min-width", "0"), ("cursor", "text"), ("display", "none")], vec![])?;
    Ok(())
}

/// A visible row: an item and its level. A loading row stands for the
/// children of a lazy item that have not come yet (`id` is that item).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Vis {
    id: ItemId,
    depth: u32,
    loading: bool,
}

impl Vis {
    fn item(id: ItemId, depth: u32) -> Vis {
        Vis { id, depth, loading: false }
    }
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
    /// Items the user closed while this filter is on: they stay closed
    /// when the model changes (a filter opens all parents of matches).
    closed: FastSet<ItemId>,
}

/// State bits of a shown row.
const SELECTED: u8 = 1;
const ACTIVE: u8 = 2;
const IS_OPEN: u8 = 4;
const LEAF: u8 = 8;
const ODD: u8 = 16;
const DROP_INTO: u8 = 32;
const LOADING: u8 = 64;

/// What a pooled row shows now, to skip rows that did not change.
#[derive(Clone, PartialEq)]
struct Shown {
    index: usize,
    id: ItemId,
    depth: u32,
    state: u8,
    flags: u32,
    icon: Arc<str>,
    kind: Arc<str>,
    label: String,
    /// The part of the label that matches the filter (byte range).
    mark: Option<(usize, usize)>,
    guides: u32,
    renaming: bool,
    /// A row that is closing: its item is no longer a visible row, it only
    /// slides away (see `slide.rs`).
    ghost: bool,
    loading: bool,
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

/// A pooled row and its parts. A template row has only the parts its
/// markup has.
struct Slot {
    row: NodeId,
    /// The template it was built from (an index into `TreeView::templates`;
    /// their count: the built-in row).
    kind: usize,
    indent: Option<NodeId>,
    twirl: Option<NodeId>,
    icon: Option<NodeId>,
    label: Option<NodeId>,
    toggles: Vec<NodeId>,
    /// Template rows: where each `{item.x}` field comes from, and the
    /// fields with the properties bound to them.
    sources: Vec<Source>,
    bound: Bound,
    /// The `tree-cell`s, in order (columns size them).
    cells: Vec<NodeId>,
    /// The `tree-guide`s in the indent (made as deep rows need them), how
    /// many show, and the indent, offset and line width they were sized for.
    guides: Vec<NodeId>,
    guides_shown: usize,
    guide_size: (f32, f32, f32),
    /// The spans of a label with a filter match: before, match, after.
    marks: Option<[NodeId; 3]>,
    shown: Option<Shown>,
    /// Whether the last row it showed was odd: a new row goes to a slot of
    /// the same parity, so its `odd` class (and its styles) stay.
    odd: bool,
    /// Not in the window now: `display: none`.
    hidden: bool,
    /// The row has `pointer-events: none` (it showed a closing row). Kept
    /// here, not in `shown`: `shown` is cleared when the row is hidden,
    /// but the property stays on the node.
    deaf: bool,
    /// The slide of an expand or collapse: (offset down in pixels, opacity).
    moved: (f32, f32),
}

impl Slot {
    /// What the row shows, unless it is a closing row that only slides
    /// away or a loading row.
    fn live(&self) -> Option<&Shown> {
        self.shown.as_ref().filter(|s| !s.ghost && !s.loading)
    }

    fn new(row: NodeId, kind: usize) -> Slot {
        Slot {
            row,
            kind,
            indent: None,
            twirl: None,
            icon: None,
            label: None,
            toggles: Vec::new(),
            sources: Vec::new(),
            bound: Bound::default(),
            cells: Vec::new(),
            guides: Vec::new(),
            guides_shown: 0,
            guide_size: (0.0, 0.0, 0.0),
            marks: None,
            shown: None,
            odd: false,
            hidden: true,
            deaf: false,
            moved: (0.0, 1.0),
        }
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
    /// The `tree-template` children markup gave, with their kinds (empty:
    /// the default one), and which one is the default.
    templates: Vec<(Arc<str>, NodeId)>,
    default_template: Option<usize>,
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
    /// The model's sort version the column arrows show.
    sort_seen: u32,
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
    /// The next build of the rows is for a new model or filter: nothing
    /// slides. Else items opened or closed by the app slide.
    fresh: bool,
    /// The rows must be filled again (selection, rows or drag changed).
    stale: bool,
    /// The row height and the indent the rows were placed with. A skin
    /// can change them.
    metrics: (f32, f32),
    rows: Vec<Vis>,
    /// The last rows, kept for their memory.
    spare: Vec<Vis>,
    filter: Filter,
    slots: Vec<Slot>,
    /// Rows [first, last) shown by the slots when nothing slides.
    window: (usize, usize),
    /// The rows shown in the last refresh (kept for its memory).
    show: Vec<Show>,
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
    /// The running slides of expands and collapses.
    slides: Vec<Slide>,
    /// Slides ran in the last refresh: the next one puts every row back.
    was_sliding: bool,
    /// Expands and collapses slide (the CSS time is not 0, no reduced
    /// motion, no drag), as the last refresh found.
    animate: bool,
    /// The time, the view's height and the body's height of the last refresh.
    clock: f64,
    view_h: f32,
    body_h: f32,
    /// Guides are on (the `guides` property), and the text of loading rows.
    guides: bool,
    loading_text: Arc<str>,
    /// Lazy items asked for their children (once per opening), and the
    /// ones to ask now.
    asked: FastSet<ItemId>,
    loads: Vec<ItemId>,
    /// The app's loader of lazy children, if it gave one.
    loader: Option<TreeLoader>,
    /// `Ui::paint_state` after the last frame of the view (see `idle`).
    framed_at: Option<renderfi::PaintState>,
}

impl TreeView {
    /// Nothing waits to be done: no change of the model, no slide, drag,
    /// load, reveal or touched row. With the same `Ui::paint_state` as
    /// after the last frame, a frame would change nothing.
    fn idle(&self) -> bool {
        !self.dirty
            && !self.stale
            && !self.fresh
            && !self.scrolled
            && !self.was_sliding
            && self.slides.is_empty()
            && self.loads.is_empty()
            && self.touched.is_empty()
            && self.drag.is_none()
            && self.reveal.is_none()
            && self.pending_click.is_none()
    }

    /// Build the parts of a tree-view node.
    pub(crate) fn new(ui: &mut Ui, tn: &TreeNames, node: NodeId) -> Result<TreeView, Error> {
        let (body, line, editor) = if parts::built(ui, node, tn.body) {
            // made by another Widgets: keep the parts, drop its rows
            let body = parts::part(ui, node, 0)?;
            let line = children(ui, body).iter().copied().find(|&c| crate::tree::is(ui, c, tn.line)).ok_or(Error::NO_NODE)?;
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
        let templates: Vec<(Arc<str>, NodeId)> =
            children(ui, node).iter().copied().filter(|&c| crate::tree::is(ui, c, tn.template) && ui.has_template(c)).map(|c| (Arc::from(string(ui, c, tn.kind).trim()), c)).collect();
        let default_template = templates.iter().position(|t| t.0.is_empty());
        Ok(TreeView {
            node,
            body,
            line,
            editor,
            templates,
            default_template,
            header: children(ui, node).iter().copied().find(|&c| crate::tree::is(ui, c, tn.columns)),
            columns: Vec::new(),
            table_size: (0, 0),
            header_height: 0.0,
            header_inset: (0.0, 0.0),
            header_at: std::cell::Cell::new(0.0),
            resize_from: 0.0,
            sort_seen: u32::MAX,
            scanned: u64::MAX,
            touched: Vec::new(),
            scroll_seen: 0.0,
            scrolled: false,
            model: TreeModel::new(),
            dirty: true,
            fresh: true,
            stale: true,
            metrics: (0.0, 0.0),
            rows: Vec::new(),
            spare: Vec::new(),
            filter: Filter::default(),
            slots: Vec::new(),
            window: (0, 0),
            show: Vec::new(),
            anchor: None,
            pending_click: None,
            pressed: None,
            find: (String::new(), f64::MIN),
            drag: None,
            reveal: None,
            renaming: None,
            event: None,
            hint: std::cell::Cell::new(0),
            framed_at: None,
            slides: Vec::new(),
            was_sliding: false,
            animate: false,
            clock: 0.0,
            view_h: 0.0,
            body_h: -1.0,
            guides: false,
            loading_text: Arc::from(""),
            asked: FastSet::default(),
            loads: Vec::new(),
            loader: None,
        })
    }

    fn row_height(&self, ui: &Ui, tn: &TreeNames) -> f32 {
        (metric(ui, self.node, tn.row_height) as f32).max(1.0)
    }

    /// Does any template have a kind (so rows depend on their item's kind)?
    fn has_templates(&self) -> bool {
        !self.templates.is_empty()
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

    /// Does the item have children that can be shown (or a loading row)?
    fn has_children(&self, id: ItemId) -> bool {
        let item = self.model.item(id);
        if self.filtering() { self.filter.marks[id.index()] & HAS_KEPT_CHILD != 0 } else { !item.children().is_empty() || item.lazy }
    }

    fn set_open(&mut self, id: ItemId, on: bool) {
        if self.filtering() {
            let m = &mut self.filter.marks[id.index()];
            *m = if on { *m | OPEN } else { *m & !OPEN };
            if on {
                self.filter.closed.remove(&id);
            } else {
                self.filter.closed.insert(id);
            }
        } else {
            self.model.item_mut(id).expanded = on;
        }
        if !on {
            // opened again later, a lazy item asks again
            self.asked.remove(&id);
        }
    }

    /// Append the visible items of `start` (and below the open ones) at `depth`.
    fn walk(&self, start: &[ItemId], depth: u32, out: &mut Vec<Vis>) {
        let mut stack: Vec<Vis> = start.iter().rev().filter(|&&i| self.kept(i)).map(|&id| Vis::item(id, depth)).collect();
        while let Some(v) = stack.pop() {
            out.push(v);
            if !v.loading && self.is_open(v.id) {
                let item = self.model.item(v.id);
                let kids = item.children();
                if kids.is_empty() && item.lazy {
                    stack.push(Vis { id: v.id, depth: v.depth + 1, loading: true });
                }
                stack.extend(kids.iter().rev().filter(|&&i| self.kept(i)).map(|&id| Vis::item(id, v.depth + 1)));
            }
        }
    }

    /// Build the visible rows from the model. Items that the app opened or
    /// closed (the rows on screen show it) slide, unless the model or the
    /// filter is new.
    fn flatten(&mut self) {
        let mut rows = std::mem::take(&mut self.spare);
        rows.clear();
        self.walk(self.model.roots(), 0, &mut rows);
        self.dirty = false;
        self.stale = true;
        // a drop target is a row number of the old rows: it is found again
        // with the next pointer event or frame
        if let Some(d) = &mut self.drag {
            d.target = None;
        }
        let fresh = std::mem::take(&mut self.fresh);
        if fresh {
            self.slides.clear();
        }
        if fresh || !self.animate || !self.follow(&rows) {
            self.spare = std::mem::replace(&mut self.rows, rows);
        } else {
            self.spare = rows;
        }
    }

    /// Build the rows again now if the app changed the model since they
    /// were built. Everything the user or the app does to the rows (a key,
    /// the pointer, reveal, expand, rename) starts with this, so that no
    /// code walks rows of items that are gone, or misses new items.
    pub(crate) fn sync_rows(&mut self) {
        if !self.dirty {
            return;
        }
        if self.filtering() {
            // the marks of the filter are per item: for the new items too
            let text = self.filter.text.clone();
            self.set_filter(&text);
        }
        self.flatten();
    }

    /// Reach the new rows `new` from the old ones by opening and closing
    /// the items on screen that the app opened or closed, so they slide.
    /// False if the rows still differ (the app changed more): the caller
    /// then takes the new rows as they are.
    fn follow(&mut self, new: &[Vis]) -> bool {
        let rh = self.metrics.0;
        if self.rows.is_empty() || rh <= 0.0 {
            return false;
        }
        // the items on screen, and whether their rows showed open
        let open_at = |rows: &[Vis], i: usize| rows.get(i + 1).is_some_and(|n| n.depth > rows[i].depth);
        let mut seen: Vec<(ItemId, bool)> = Vec::new();
        self.geometry(self.clock, rh).each(0, self.rows.len(), self.scroll_seen, self.scroll_seen + self.view_h, |i, _, _| {
            if !self.rows[i].loading {
                seen.push((self.rows[i].id, open_at(&self.rows, i)));
            }
        });
        let at: FastMap<ItemId, usize> = seen.iter().enumerate().map(|(k, s)| (s.0, k)).collect();
        // where they are in the new rows
        let mut now: Vec<Option<usize>> = vec![None; seen.len()];
        for (j, v) in new.iter().enumerate() {
            if !v.loading
                && let Some(&k) = at.get(&v.id)
            {
                now[k] = Some(j);
            }
        }
        for (k, &(id, was)) in seen.iter().enumerate() {
            let Some(j) = now[k] else { continue };
            let open = open_at(new, j);
            if open == was {
                continue;
            }
            // inside an item opened or closed just before: done with it
            let Some(i) = self.index_of(id) else { continue };
            if open_at(&self.rows, i) == open {
                continue;
            }
            let below = if open {
                let d = new[j].depth;
                let end = new[j + 1..].iter().position(|v| v.depth <= d).map_or(new.len(), |p| j + 1 + p);
                new[j + 1..end].to_vec()
            } else {
                Vec::new()
            };
            self.splice_toggle(i, open, below);
        }
        self.rows == new
    }

    /// The rows below row `i` that are inside its item: (start, end).
    fn subtree(&self, i: usize) -> (usize, usize) {
        let d = self.rows[i].depth;
        let end = self.rows[i + 1..].iter().position(|v| v.depth <= d).map_or(self.rows.len(), |p| i + 1 + p);
        (i + 1, end)
    }

    /// Open or close the item of row `i` (and everything inside it when
    /// `all`): the rows inside it are spliced in or out, and it slides.
    fn set_row_open(&mut self, i: usize, on: bool, all: bool) {
        let Vis { id, depth, .. } = self.rows[i];
        if all {
            let mut stack = vec![id];
            while let Some(x) = stack.pop() {
                self.set_open(x, on);
                stack.extend(self.model.item(x).children().iter().copied());
            }
        } else {
            self.set_open(id, on);
        }
        let mut below = Vec::new();
        if on {
            let item = self.model.item(id);
            if item.children().is_empty() && item.lazy {
                below.push(Vis { id, depth: depth + 1, loading: true });
            }
            self.walk(item.children(), depth + 1, &mut below);
        }
        self.splice_toggle(i, on, below);
    }

    /// The visible row of an item (not its loading row).
    /// Looks near the last answer first: keys and clicks ask about the
    /// same few rows again and again.
    fn index_of(&self, id: ItemId) -> Option<usize> {
        let h = self.hint.get();
        let is = |i: usize| self.rows[i].id == id && !self.rows[i].loading;
        let near = h.saturating_sub(2)..(h + 3).min(self.rows.len());
        let i = near.clone().find(|&i| is(i)).or_else(|| (0..self.rows.len()).find(|&i| is(i)))?;
        self.hint.set(i);
        Some(i)
    }

    /// Apply the `filter` text: mark matching items and their parents.
    /// Items the user closed under the same filter stay closed.
    fn set_filter(&mut self, text: &str) {
        if text != self.filter.text {
            self.filter.closed.clear();
        }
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
                *m |= KEEP | HAS_KEPT_CHILD | if self.filter.closed.contains(&p) { 0 } else { OPEN };
                cur = self.model.parent(p);
            }
        }
    }

    // ---- syncing ------------------------------------------------------------------

    /// Follow the model, the filter property and the scroll position.
    /// Returns true if the rows changed.
    pub(crate) fn frame(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<bool, Error> {
        self.sync_sort(ui, tn)?;
        let filter = string(ui, self.node, tn.filter);
        if filter != self.filter.text || (self.dirty && self.filtering()) {
            // another filter text: other rows, nothing slides
            self.fresh |= filter != self.filter.text;
            self.set_filter(&filter);
            self.dirty = true;
        }
        if self.dirty {
            self.flatten();
            if self.drag.is_some() {
                let rh = self.row_height(ui, tn);
                self.retarget(ui, rh, ui.now());
            }
        }
        self.refresh(ui, tn)
    }

    /// Size the body, scroll to `reveal`, and fill the rows of the window.
    /// Returns true if any row changed.
    fn refresh(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<bool, Error> {
        let rh = self.row_height(ui, tn);
        let metrics = (rh, metric(ui, self.node, tn.indent) as f32);
        if metrics != self.metrics {
            // another skin: every row is placed again, nothing slides
            self.metrics = metrics;
            self.stale = true;
            self.slides.clear();
            for s in &mut self.slots {
                s.shown = None;
            }
        }
        let guides = flag(ui, self.node, tn.guides);
        let loading = string(ui, self.node, tn.loading_text);
        if guides != self.guides || *loading != *self.loading_text {
            self.guides = guides;
            self.loading_text = loading.into();
            self.stale = true;
        }
        let now = ui.now();
        let time = if ui.reduced_motion() || self.drag.is_some() { 0.0 } else { var_number(ui, self.node, "--rf-tree-expand-time", EXPAND_TIME) };
        self.animate = time > 0.0;
        let sliding = !self.slides.is_empty() && {
            let easing = ui.css_var(self.node, "--rf-tree-expand-easing").and_then(|e| Easing::parse(e.trim())).unwrap_or(Easing::CubicBezier(0.0, 0.0, 0.58, 1.0));
            self.tend_slides(now, time, easing)
        };
        self.clock = now;
        let geo = if sliding { self.geometry(now, rh) } else { Geo::default() };
        let count = self.rows.len();
        // while a closing gap shuts, the body is as tall as the rows are
        // drawn: at the end of the view it scrolls back with the gap
        let height = count as f32 * rh + geo.extra();
        let shrank = height < self.body_h;
        if height != self.body_h {
            self.body_h = height;
            ui.set(self.body, atoms::HEIGHT, height)?;
        }
        self.scroll_into_view(ui, rh);
        self.view_h = ui.layout(self.node).map_or(0.0, |l| l.rect.height);
        // fewer rows (a filter, a collapse, a closing gap that shuts): the
        // view may not be scrolled past them (the layout learns the new
        // height only at the next update)
        let (sx, sy) = ui.scroll_offset(self.node);
        if shrank && let (Some(view), Some(body)) = (ui.layout(self.node), ui.layout(self.body)) {
            let most = (view.content_size.1 + (height - body.rect.height) - view.rect.height).max(0.0);
            if sy > most {
                ui.set_scroll_offset(self.node, sx, most);
            }
        }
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
        let Window { first, last, slots: want } = Window::even(sy as f64, self.view_h as f64, rh as f64, count);
        if !sliding && !self.was_sliding && !self.stale && (first, last) == self.window {
            return Ok(columns_changed);
        }
        self.stale = false;
        self.window = (first, last);
        // lazy items whose loading rows are in view ask for their children
        // (once per opening; while a slide runs too, under its gap)
        for v in &self.rows[first..last] {
            if v.loading && self.asked.insert(v.id) {
                self.loads.push(v.id);
            }
        }
        self.was_sliding = sliding;
        let toggles = self.model.toggles.len();
        let builtin = self.templates.len();
        for s in std::mem::take(&mut self.slots) {
            if s.kind == builtin && s.toggles.len() != toggles {
                ui.destroy(s.row)?;
            } else {
                self.slots.push(s);
            }
        }
        // as many pooled rows as any scroll position needs, made now: a
        // scroll then makes no nodes (rows of other kinds are made as needed)
        let common = self.default_template.unwrap_or(builtin);
        let mut have = self.slots.iter().filter(|s| s.kind == common).count();
        while have < want {
            self.add_slot(ui, tn, common)?;
            have += 1;
        }
        let mut show = std::mem::take(&mut self.show);
        show.clear();
        if sliding {
            // (the rows are drawn below their places while a gap shuts)
            let over = crate::reuse::OVERSCAN as f32 * rh;
            self.shown_sliding(&geo, sy - over, sy + self.view_h + over, &mut show);
        } else {
            show.extend((first..last).map(|i| Show { index: i, vis: self.rows[i], ghost: false, offset: 0.0, alpha: 1.0 }));
        }
        let changed = self.show_rows(ui, tn, &show, rh);
        self.show = show;
        let changed = changed?;
        self.place_editor(ui)?;
        self.draw_drop(ui, tn, rh)?;
        Ok(changed || columns_changed)
    }

    /// Show the rows `show` in the pooled rows. A pooled row keeps the row
    /// it shows while that stays in view; new rows take free pooled rows
    /// (of their template, and of their parity if there is one), and more
    /// are made when there are too few. The rest hide.
    fn show_rows(&mut self, ui: &mut Ui, tn: &TreeNames, show: &[Show], rh: f32) -> Result<bool, Error> {
        let mut want: FastMap<(usize, bool), usize> = FastMap::default();
        want.reserve(show.len());
        for (j, s) in show.iter().enumerate() {
            want.insert((s.index, s.ghost), j);
        }
        let mut slot_of = vec![usize::MAX; show.len()];
        let mut taken = vec![false; self.slots.len()];
        for (si, slot) in self.slots.iter().enumerate() {
            let Some(sh) = &slot.shown else { continue };
            if let Some(&j) = want.get(&(sh.index, sh.ghost))
                && slot_of[j] == usize::MAX
                && sh.id == show[j].vis.id
                && sh.loading == show[j].vis.loading
                && slot.kind == self.kind_of(show[j].vis)
            {
                slot_of[j] = si;
                taken[si] = true;
            }
        }
        let mut changed = false;
        for (j, s) in show.iter().enumerate() {
            let si = match slot_of[j] {
                usize::MAX => {
                    let kind = self.kind_of(s.vis);
                    let odd = s.index % 2 == 1;
                    let free = |si: usize| !taken[si] && self.slots[si].kind == kind;
                    match (0..self.slots.len()).find(|&si| free(si) && self.slots[si].odd == odd).or_else(|| (0..self.slots.len()).find(|&si| free(si))) {
                        Some(si) => si,
                        None => {
                            self.add_slot(ui, tn, kind)?;
                            taken.push(false);
                            self.slots.len() - 1
                        }
                    }
                }
                si => si,
            };
            taken[si] = true;
            changed |= self.fill(ui, tn, si, s.index, s.vis, s.ghost, rh)?;
            changed |= set_move(ui, &mut self.slots[si], s.offset, s.alpha)?;
        }
        for (si, s) in self.slots.iter_mut().enumerate() {
            if !taken[si] && !s.hidden {
                hide(ui, s, &mut self.touched)?;
                changed = true;
            }
        }
        Ok(changed)
    }

    /// The template a row is built from: the one of its item's kind (a
    /// loading row: kind "loading"), else the default one; their count:
    /// the built-in row.
    fn kind_of(&self, v: Vis) -> usize {
        if !self.has_templates() {
            return 0;
        }
        let kind: &str = if v.loading { "loading" } else { &self.model.item(v.id).kind };
        self.templates.iter().position(|t| !kind.is_empty() && *t.0 == *kind).or(self.default_template).unwrap_or(self.templates.len())
    }

    /// One more pooled row, built from template `kind` (their count: the
    /// built-in row).
    fn add_slot(&mut self, ui: &mut Ui, tn: &TreeNames, kind: usize) -> Result<(), Error> {
        let slot = match self.templates.get(kind) {
            Some(&(_, t)) => {
                let slot = template_slot(ui, tn, self.node, self.body, t, kind, self.slots.len())?;
                // its widgets get their parts now, also those with no binding
                self.touched.push((slot.row, false));
                slot
            }
            None => new_slot(ui, self.body, kind, self.model.toggles.len())?,
        };
        size_cells(ui, &slot, &self.columns)?;
        self.slots.push(slot);
        Ok(())
    }

    /// Show `vis`, row `index`, in slot `si`; `ghost`: a closing row that
    /// only slides away. Returns true if it changed.
    #[allow(clippy::too_many_arguments)]
    fn fill(&mut self, ui: &mut Ui, tn: &TreeNames, si: usize, index: usize, vis: Vis, ghost: bool, rh: f32) -> Result<bool, Error> {
        let Vis { id, depth, loading } = vis;
        let item = self.model.item(id);
        let open = !loading && self.is_open(id);
        let leaf = loading || !self.has_children(id);
        let drop_into = !ghost && self.drag.as_ref().and_then(|d| d.target.as_ref()).is_some_and(|t| t.0 == index && t.1 == DropPosition::Into);
        let state = bit(!loading && item.selected(), SELECTED)
            | bit(!loading && self.model.active() == Some(id), ACTIVE)
            | bit(open && !leaf, IS_OPEN)
            | bit(leaf, LEAF)
            | bit(index % 2 == 1, ODD)
            | bit(drop_into, DROP_INTO)
            | bit(loading, LOADING);
        let renaming = !loading && self.renaming == Some(id);
        let label: &str = if loading { &self.loading_text } else { &item.label };
        let mark = if loading || !self.filtering() { None } else { find_any_case(label, &self.filter.lower) };
        let (icon, kind, flags) = if loading { (Arc::from(""), Arc::from(""), 0) } else { (item.icon.clone(), item.kind.clone(), item.flags) };
        let guides = if self.guides { depth } else { 0 };
        let slot = &mut self.slots[si];
        slot.odd = index % 2 == 1;
        // template rows: the fields the bindings show
        let bound = !slot.bound.is_empty() && bind_fields(ui, slot, item, id, loading.then_some(label));
        if bound {
            self.touched.push((slot.row, slot.shown.as_ref().is_some_and(|s| s.id != id || s.loading != loading)));
        }
        if let Some(s) = &slot.shown
            && s.index == index
            && s.id == id
            && s.depth == depth
            && s.state == state
            && s.flags == flags
            && s.icon == icon
            && s.kind == kind
            && s.label == label
            && s.mark == mark
            && s.guides == guides
            && s.renaming == renaming
            && s.ghost == ghost
            && s.loading == loading
        {
            return Ok(bound);
        }
        let old = slot.shown.take();
        let row = slot.row;
        if slot.deaf != ghost {
            // a closing row cannot be pointed at
            ui.set(row, atoms::POINTER_EVENTS, if ghost { Value::Atom(atoms::NONE) } else { Value::Null })?;
            slot.deaf = ghost;
        }
        if slot.hidden {
            ui.set(row, atoms::DISPLAY, Value::Null)?;
            slot.hidden = false;
        }
        ui.set(row, atoms::TOP, index as f32 * rh)?;
        ui.set(row, atoms::HEIGHT, rh)?;
        if old.as_ref().is_none_or(|o| o.state != state || o.kind != kind) {
            ui.set(row, atoms::CLASS, class_text(state, &kind))?;
        }
        let indent = self.metrics.1;
        if let Some(n) = slot.indent {
            ui.set(n, atoms::WIDTH, depth as f32 * indent)?;
            if guides as usize != slot.guides_shown || (guides > 0 && slot.guide_size.0 != indent) {
                let line = (var_number(ui, self.node, "--rf-tree-guide-offset", GUIDE_OFFSET) as f32, var_number(ui, self.node, "--rf-tree-guide-width", 1.0) as f32);
                show_guides(ui, slot, n, guides as usize, indent, line, crate::tree::is_rtl(ui, self.node))?;
            }
        }
        if let Some(n) = slot.twirl {
            ui.set(n, atoms::SRC, if open && !leaf { "rf-down" } else { "rf-right" })?;
        }
        if let Some(n) = slot.icon
            && old.as_ref().is_none_or(|o| o.icon != icon)
        {
            if icon.is_empty() {
                ui.set(n, atoms::DISPLAY, atoms::NONE)?;
            } else {
                ui.set(n, atoms::DISPLAY, Value::Null)?;
                ui.set(n, atoms::SRC, Value::String(icon.clone()))?;
            }
        }
        if let Some(n) = slot.label
            && old.as_ref().is_none_or(|o| o.label != label || o.mark != mark)
        {
            ui.set(n, atoms::TEXT, label)?;
            show_mark(ui, slot, n, label, mark)?;
        }
        // a template may have more toggle parts than the model has toggles
        for (k, (&t, spec)) in slot.toggles.iter().zip(&self.model.toggles).enumerate() {
            let on = flags & (1 << k) != 0;
            if loading {
                ui.set(t, atoms::DISPLAY, atoms::NONE)?;
                continue;
            }
            if old.as_ref().is_some_and(|o| o.loading) {
                ui.set(t, atoms::DISPLAY, Value::Null)?;
            }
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
        ui.set(row, tn.selected, state & SELECTED != 0)?;
        slot.shown = Some(Shown { index, id, depth, state, flags, icon, kind, label: label.to_string(), mark, guides, renaming, ghost, loading });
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
        let s = self.slots.iter().find(|s| s.row == row)?;
        let shown = s.live()?;
        // (the rows can be newer than the slots: the app changed the model
        // after the last frame. Then the item has another row, or none)
        let same = self.rows.get(shown.index).is_some_and(|v| v.id == shown.id && !v.loading);
        Some((s, if same { shown.index } else { self.index_of(shown.id)? }))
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
        ui.set(self.line, atoms::CLASS, if pos == DropPosition::Before { "before" } else { "after" })?;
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
                // classes for skins: `tree-column.asc .tree-column-arrow { icon: ... }`
                ui.set_class(c.node, "asc", order == 1)?;
                ui.set_class(c.node, "desc", order == 2)?;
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

    /// Keep the model sorted (items came or moved) and the column arrows
    /// in step with its order. A new model without an order takes the
    /// order a column shows (from markup or the model before).
    fn sync_sort(&mut self, ui: &mut Ui, tn: &TreeNames) -> Result<(), Error> {
        if self.dirty {
            self.model.keep_sorted();
        }
        let version = self.model.sort_version();
        if version == self.sort_seen {
            return Ok(());
        }
        let columns: Vec<NodeId> = match self.header {
            Some(h) => children(ui, h).iter().copied().filter(|&c| crate::tree::is(ui, c, tn.column)).collect(),
            None => Vec::new(),
        };
        if version == 0 && self.model.sorting().is_none() {
            let shown = columns.iter().find_map(|&c| {
                let key = string(ui, c, tn.sort);
                let order = string(ui, c, tn.order);
                (!key.trim().is_empty() && (order == "asc" || order == "desc")).then(|| (key.trim().to_string(), order == "desc"))
            });
            if let Some((key, descending)) = shown {
                let folders_first = flag(ui, self.node, tn.folders_first);
                self.model.set_sort(Some(TreeSort { key: key.into(), descending, folders_first }));
            }
        }
        self.sort_seen = self.model.sort_version();
        self.dirty = true;
        let sort = self.model.sorting();
        for c in columns {
            let order = match sort {
                Some(s) if *string(ui, c, tn.sort).trim() == *s.key => if s.descending { "desc" } else { "asc" },
                _ => "",
            };
            if string(ui, c, tn.order) != order {
                ui.set(c, tn.order, order)?;
            }
        }
        Ok(())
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
            for (field, now) in slot.bound.take_edits(ui) {
                let source = &slot.sources[field];
                let item = self.model.item_mut(id);
                match (source, &now) {
                    (Source::Label, Value::String(s)) => item.label = s.to_string(),
                    (Source::Named(n), _) => item.set_field(n, now),
                    // the id and the icon are not for editing: the row shows the item's again
                    _ => continue,
                }
                edit = Some((id, source.name()));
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
    if s.shown.take().is_some() && !s.bound.is_empty() {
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

/// The class attribute for row state bits and the item's kind.
fn class_text(state: u8, kind: &str) -> String {
    let names = [(SELECTED, "selected"), (ACTIVE, "active"), (IS_OPEN, "open"), (LEAF, "leaf"), (ODD, "odd"), (DROP_INTO, "drop-into"), (LOADING, "loading")];
    let mut s = String::new();
    for name in names.iter().filter(|(b, _)| state & b != 0).map(|(_, n)| *n).chain(Some(kind).filter(|k| !k.is_empty())) {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(name);
    }
    s
}

/// Show `n` guides in the indent part `indent` of a row: lines `line.1`
/// wide, one per level (`step` apart), the first `line.0` in, so each is
/// under the middle of the twirl of its level. Guides are made when first
/// needed.
fn show_guides(ui: &mut Ui, slot: &mut Slot, indent: NodeId, n: usize, step: f32, line: (f32, f32), rtl: bool) -> Result<(), Error> {
    while slot.guides.len() < n {
        let g = parts::add(ui, indent, usize::MAX, "tree-guide", "")?;
        slot.guides.push(g);
        slot.guide_size = (-1.0, -1.0, -1.0);
    }
    if slot.guide_size != (step, line.0, line.1) {
        slot.guide_size = (step, line.0, line.1);
        let (offset, width) = line;
        for (k, &g) in slot.guides.iter().enumerate() {
            ui.set(g, atoms::WIDTH, width)?;
            // (edges: top, right, bottom, left)
            let (start, end) = (if k == 0 { offset } else { 0.0 }, step - width);
            ui.set(g, atoms::MARGIN, Value::Edges(if rtl { [0.0, start, 0.0, end] } else { [0.0, end, 0.0, start] }))?;
        }
    }
    for (k, &g) in slot.guides.iter().enumerate() {
        let on = k < n;
        if on != (k < slot.guides_shown) {
            ui.set(g, atoms::DISPLAY, if on { Value::Null } else { Value::Atom(atoms::NONE) })?;
        }
    }
    slot.guides_shown = n;
    Ok(())
}

/// Show the part `mark` (a byte range) of a label as a `tree-match` span
/// between two plain spans; None: the label's own text, no spans.
fn show_mark(ui: &mut Ui, slot: &mut Slot, label: NodeId, text: &str, mark: Option<(usize, usize)>) -> Result<(), Error> {
    match (mark, slot.marks) {
        (Some((a, b)), spans) => {
            let spans = match spans {
                Some(s) => s,
                None => {
                    let s = [parts::add(ui, label, 0, "span", "")?, parts::add(ui, label, 1, "tree-match", "")?, parts::add(ui, label, 2, "span", "")?];
                    slot.marks = Some(s);
                    s
                }
            };
            for (span, part) in spans.into_iter().zip([&text[..a], &text[a..b], &text[b..]]) {
                ui.set(span, atoms::TEXT, part)?;
            }
        }
        (None, Some(spans)) => {
            // a text with spans shows them, not its own text: remove them
            for span in spans {
                ui.destroy(span)?;
            }
            slot.marks = None;
        }
        (None, None) => {}
    }
    Ok(())
}

/// A new pooled row with the built-in parts.
fn new_slot(ui: &mut Ui, body: NodeId, kind: usize, toggles: usize) -> Result<Slot, Error> {
    let row = parts::add(ui, body, usize::MAX, "tree-row", "")?;
    ui.set(row, atoms::DISPLAY, atoms::NONE)?;
    let mut slot = Slot::new(row, kind);
    slot.indent = Some(parts::add(ui, row, 0, "tree-indent", "")?);
    slot.twirl = Some(parts::add(ui, row, 1, "tree-twirl", "")?);
    slot.icon = Some(parts::add(ui, row, 2, "tree-icon", "")?);
    slot.label = Some(parts::add(ui, row, 3, "tree-label", "")?);
    slot.toggles = (0..toggles).map(|k| parts::add(ui, row, 4 + k, "tree-toggle", "")).collect::<Result<Vec<_>, _>>()?;
    Ok(slot)
}

/// The data scope of the template rows of `tree`: each slot has a scope
/// below it.
fn scope_of(tree: NodeId) -> String {
    format!("rf-tree.t{}-{}", tree.index().unwrap_or(0), tree.generation())
}

/// A new pooled row built from the template node `template`. Slot `k` of
/// the view has its own data scope: `{item.x}` in the row reads the path
/// `<scope>.x`, and showing an item is setting those few values.
fn template_slot(ui: &mut Ui, tn: &TreeNames, tree: NodeId, body: NodeId, template: NodeId, kind: usize, k: usize) -> Result<Slot, Error> {
    let row = parts::add(ui, body, usize::MAX, "tree-row", "")?;
    ui.set(row, atoms::DISPLAY, atoms::NONE)?;
    let scope = format!("{}.s{k}", scope_of(tree));
    for n in ui.instantiate_template(template, &scope) {
        ui.append_child(row, n)?;
    }
    let mut slot = Slot::new(row, kind);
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
    let (bound, names) = Bound::of_scope(ui, &scope);
    slot.sources = names.iter().map(|n| Source::new(n)).collect();
    slot.bound = bound;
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

/// Show `item` in a template row: set the fields that differ from what
/// the row shows. A loading row (`loading`: its text) shows the text as
/// its label and no other field. Returns true if any field changed.
fn bind_fields(ui: &mut Ui, slot: &mut Slot, item: &Item, id: ItemId, loading: Option<&str>) -> bool {
    let mut changed = false;
    for (i, source) in slot.sources.iter().enumerate() {
        changed |= match loading {
            Some(text) => slot.bound.set(ui, i, if matches!(source, Source::Label) { Value::from(text) } else { Value::Null }),
            None if source.same(&slot.bound.fields[i].value, item, id) => false,
            None => slot.bound.set(ui, i, source.value(item, id)),
        };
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

/// Where `hay` contains `needle` (already lower case), in any case: the
/// byte range in `hay`.
fn find_any_case(hay: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    if hay.is_ascii() && needle.is_ascii() {
        let (h, n) = (hay.as_bytes(), needle.as_bytes());
        let at = h.windows(n.len()).position(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b))?;
        return Some((at, at + n.len()));
    }
    // the lower case text, with the byte in `hay` of each of its bytes
    let mut lower = String::with_capacity(hay.len());
    let mut from = Vec::with_capacity(hay.len());
    for (at, c) in hay.char_indices() {
        for l in c.to_lowercase() {
            from.extend(std::iter::repeat_n(at, l.len_utf8()));
            lower.push(l);
        }
    }
    let a = lower.find(needle)?;
    // to the end of the character of the last matched byte
    let last = from[a + needle.len() - 1];
    Some((from[a], last + hay[last..].chars().next().map_or(0, char::len_utf8)))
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
        t.fresh = true;
        t.anchor = None;
        t.drag = None;
        t.asked.clear();
        t.filter.text = String::from("\u{0}");
        self.tree_frame(ui, i)?;
        Ok(())
    }

    /// The model of a tree-view.
    pub fn tree_model(&self, tree: NodeId) -> Option<&TreeModel> {
        self.tree_index(tree).map(|i| &self.trees[i].model)
    }

    /// Change the model of a tree-view. The view follows at the next
    /// [`Widgets::frame`]. Items opened or closed here slide like the
    /// ones the user opens (when their rows are on screen).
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
        self.tree_index(tree).map(|i| self.trees[i].rows.iter().filter(|v| !v.loading).map(|v| v.id).collect()).unwrap_or_default()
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

    /// Scroll so `item` is on screen. Its closed parents open first.
    pub fn tree_reveal(&mut self, ui: &mut Ui, tree: NodeId, item: ItemId) -> Result<(), Error> {
        let i = self.tree_index(tree).ok_or(Error::NO_NODE)?;
        let t = &mut self.trees[i];
        if !t.model.contains(item) {
            return Ok(());
        }
        t.sync_rows();
        // (the topmost parent on screen slides open)
        let mut parent = t.model.parent(item);
        while let Some(p) = parent {
            if !t.is_open(p) {
                t.set_open(p, true);
                t.dirty = true;
            }
            parent = t.model.parent(p);
        }
        t.reveal = Some(item);
        self.tree_frame(ui, i).map(|_| ())
    }

    /// Give a tree-view a loader for its lazy items (see [`Item::lazy`]):
    /// when one is opened, the loader adds its children to the model and
    /// calls [`TreeModel::set_loaded`]. Without a loader the view sends
    /// `on-load` instead (for children that come later, from a file or the
    /// network).
    pub fn set_tree_loader(&mut self, tree: NodeId, loader: impl FnMut(&mut TreeModel, ItemId) + Send + 'static) {
        if let Some(i) = self.tree_index(tree) {
            self.trees[i].loader = Some(Box::new(loader));
        }
    }

    /// Open or close `item` as the user would (it slides, and `on-expand`
    /// is sent); `all`: everything inside it too. Its closed parents open
    /// first.
    pub fn tree_expand(&mut self, ui: &mut Ui, tree: NodeId, item: ItemId, open: bool, all: bool) -> Result<(), Error> {
        let ti = self.tree_index(tree).ok_or(Error::NO_NODE)?;
        if !self.trees[ti].model.contains(item) {
            return Ok(());
        }
        self.trees[ti].sync_rows();
        if self.trees[ti].index_of(item).is_none() {
            self.tree_reveal(ui, tree, item)?;
        }
        if let Some(i) = self.trees[ti].index_of(item) {
            self.tree_toggle_row(ui, ti, i, open, all);
        }
        self.tree_frame(ui, ti).map(|_| ())
    }

    /// Start renaming `item` in place, as F2 does.
    pub fn tree_rename(&mut self, ui: &mut Ui, tree: NodeId, item: ItemId) -> Result<(), Error> {
        let i = self.tree_index(tree).ok_or(Error::NO_NODE)?;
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
        let mut changed = self.trees[ti].frame(ui, &tn)?;
        // lazy items whose loading rows came on screen ask for their children
        let loads = std::mem::take(&mut self.trees[ti].loads);
        if !loads.is_empty() {
            let t = &mut self.trees[ti];
            match t.loader.as_mut() {
                Some(load) => {
                    for &item in &loads {
                        if t.model.contains(item) {
                            load(&mut t.model, item);
                        }
                    }
                    t.dirty = true;
                    changed |= t.frame(ui, &tn)?;
                }
                // no loader and no `on-load`: nobody will ever bring the
                // children. Say so, and show the item as empty (not a
                // loading row for ever)
                None if string(ui, t.node, tn.on_load).is_empty() => {
                    let tree = match string(ui, t.node, atoms::ID) {
                        id if id.is_empty() => format!("{:?}", t.node),
                        id => format!("#{id}"),
                    };
                    for &item in &loads {
                        if t.model.contains(item) {
                            ui.warn(format!(
                                "tree-view {tree}: the lazy item '{}' (item {}) was opened, but the tree has no loader (Widgets::set_tree_loader) and no on-load action: the item shows as empty",
                                t.model.item(item).label,
                                item.0
                            ));
                            t.model.set_loaded(item);
                        }
                    }
                    t.dirty = true;
                    changed |= t.frame(ui, &tn)?;
                }
                None => {
                    for item in loads {
                        self.tree_emit_item(ui, ti, tn.on_load, "load", TreeEvent::Load { item }, item);
                    }
                }
            }
        }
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

    /// A click on a column with a `sort` key: the model is sorted by it
    /// (ascending first, then the other way at each click), the arrows
    /// follow, and the app hears `on-sort`.
    pub(crate) fn tree_column_sort(&mut self, ui: &mut Ui, a: &renderfi::Action) -> Result<(), Error> {
        let tn = self.n.tree;
        let key = string(ui, a.node, tn.sort);
        let Some(ti) = crate::tree::closest(ui, a.node, tn.view).and_then(|v| self.tree_index(v)) else { return Ok(()) };
        let Some(column) = self.trees[ti].columns.iter().position(|c| c.node == a.node).filter(|_| !key.trim().is_empty()) else { return Ok(()) };
        let descending = string(ui, a.node, tn.order) == "asc";
        let folders_first = flag(ui, self.trees[ti].node, tn.folders_first);
        let t = &mut self.trees[ti];
        t.model.set_sort(Some(TreeSort { key: key.trim().into(), descending, folders_first }));
        t.dirty = true;
        t.sync_sort(ui, &tn)?;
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
        if t.templates.is_empty() || t.scanned == ui.context().paint_version() {
            return;
        }
        let edit = t.take_edits(ui);
        t.scanned = ui.context().paint_version();
        if let Some((item, field)) = edit {
            self.tree_emit_item(ui, ti, self.n.tree.on_edit, "edit", TreeEvent::Edit { item, field }, item);
        }
    }

    /// After the rows of a template tree were filled: sync the widgets in
    /// rows that show new values. A row that shows another item gives up
    /// the focus (to the tree-view) and its popup closes; a popup opened
    /// from a row also closes when the view scrolls.
    pub(crate) fn tree_after(&mut self, ui: &mut Ui, ti: usize) {
        let t = &mut self.trees[ti];
        if t.templates.is_empty() {
            return;
        }
        let scrolled = std::mem::take(&mut t.scrolled);
        if t.touched.is_empty() && !scrolled {
            return;
        }
        let mut touched = std::mem::take(&mut t.touched);
        // (a row made and destroyed in the same frame: its toggles changed)
        touched.retain(|&(row, _)| ui.context().node(row).is_some());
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
        let ti = self.trees.iter().position(|t| !t.templates.is_empty() && (t.node == f || inside(ui, f, t.body)))?;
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
                // (a field being typed in counts as its widget's Tab stop)
                let stop = ui.tab_stop(f);
                match (list.iter().position(|&n| Some(n) == stop), forward) {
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
        !self.trees[ti].templates.is_empty() && crate::tree::ancestors(ui, target).take_while(|&n| n != row).any(|n| ui.can_focus(n))
    }

    /// Follow the trees' models, filters and scroll positions; auto-scroll
    /// and auto-expand while dragging. True if any row changed.
    pub(crate) fn trees_frame(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        let now = ui.now();
        self.trees.retain(|t| {
            let alive = ui.context().node(t.node).is_some();
            if !alive {
                // (the values of its template rows go with it)
                ui.forget_data(&scope_of(t.node));
            }
            alive
        });
        for i in 0..self.trees.len() {
            changed |= self.drag_frame(ui, i, now);
            // nothing the view follows changed since its last frame
            if self.trees[i].framed_at == Some(ui.paint_state()) && self.trees[i].idle() {
                continue;
            }
            // nothing of it can be seen: its rows wait (`framed_at` stays
            // old, so the frame that shows it makes them)
            if self.trees[i].idle() && !ui.can_be_seen(self.trees[i].node) {
                continue;
            }
            let r = self.tree_frame(ui, i);
            debug_assert!(r.is_ok(), "tree-view: {r:?}");
            changed |= r.unwrap_or(false);
            self.trees[i].framed_at = Some(ui.paint_state());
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
        assert_eq!(class_text(SELECTED | LEAF, ""), "selected leaf");
        assert_eq!(class_text(LEAF | LOADING, "folder"), "leaf loading folder");
        assert_eq!(find_any_case("Big Cube.003", "cube"), Some((4, 8)));
        assert_eq!(find_any_case("Grüße Würfel", "würf"), Some((8, 13)));
        assert_eq!(find_any_case("İx", "x"), Some((2, 3)));
    }
}
