//! `property-grid`: an inspector. It shows the properties of objects as
//! rows of labels and editors, in categories that open and close.
//!
//! ```text
//! <property-grid id="props" schema="material" search on-change="props.changed"/>
//! ```
//!
//! # What it shows
//!
//! A [`PropertySchema`] says which rows there are: categories with fields
//! of a kind (number, int, bool, enum, color, text, vector, angle, file
//! path, group). There are three sources:
//!
//! - **App objects.** Build a schema in code ([`Category`], [`Field`]) and
//!   give it to the grid with [`Widgets::set_property_schema`], or keep it
//!   in the `Ui` under a name (`ui.set_schema("material", schema)`) and
//!   name it in markup (`schema="material"`). Then tell the grid the
//!   values: [`PropertyGrid::set_value`], [`PropertyGrid::set_values`]
//!   (one value per selected object) or [`PropertyGrid::show`] (it asks
//!   your objects through [`PropertyObject`]).
//! - **Nodes.** [`Widgets::inspect`] shows the reflected properties of UI
//!   nodes, grouped by their category. The grid reads the values itself
//!   and sets them when the user edits.
//! - **C.** `rfSetPropertySchema` keeps a schema under a name, like
//!   `ui.set_schema`.
//!
//! # Your own content in a category
//!
//! [`Category::slot`] names a node of your markup. The grid moves it
//! into the category after the rows, so it opens and closes with the
//! category. Put the node beside the grid (not inside it).
//!
//! # Editors
//!
//! Every kind uses a widget of this crate: `number-field` (drag, type,
//! units), `slider`, `checkbox`, `select`, `color-picker`, `input`, and a
//! row of number fields for vectors. Groups (nested objects, arrays) are
//! rows with a twirl.
//!
//! With several objects, a value that is not the same in all of them
//! shows as "—". Editing it gives all of them the new value.
//!
//! # Events
//!
//! The grid never changes app objects. It queues [`PropertyEvent`]s and
//! sends the action named by `on-change`; read the events with
//! [`Widgets::property_events`]. A change has two steps so one drag can
//! be one undo step: `commit: false` while the user drags or types (show
//! it live), then `commit: true` once at the end (record the undo step;
//! `old` is the value before the drag). A click, a key or a list choice
//! sends only the commit.
//!
//! | action event | [`PropertyEvent`] |
//! |---|---|
//! | `preview` | `Change` with `commit: false` |
//! | `change` | `Change` with `commit: true` |
//! | `browse` | `Browse`: the button of a file path was clicked |
//! | `copy` | `Copy`: put `text` on the clipboard |
//! | `paste` | `Paste`: answer with [`Widgets::paste_property`] |
//!
//! # What the user can do
//!
//! - Click a category header or a group's twirl to open and close it.
//! - Tab goes through the editors; Up and Down go to the row above and
//!   below (Left and Right change a focused number).
//! - Right-click a row: Copy value, Paste value, Reset to default.
//! - The `filter` property (or the search box, with the `search`
//!   attribute) shows only rows whose label contains the text.
//!
//! # Fast with many fields
//!
//! A row is one empty node until it comes into view; only then its label
//! and editors are made. A schema of 500 fields builds in well under a
//! millisecond, and a new value touches only its own row.
//!
//! # Looks
//!
//! Parts: `prop-search`, `prop-category` (class `closed`) with a
//! `.prop-twirl` and a `prop-title`, `prop-body` (classes `closed`,
//! `nested`), `prop-row` (classes `group`, `closed`, `inline`,
//! `read-only`, `mixed`), `prop-label`, `prop-cells` with the editors
//! (class `mixed` on an editor that shows "—"), `.prop-browse`.

mod input;

pub(crate) use input::Gesture;

pub use renderfi::schema::{Category, Condition, Field, FieldKind, PropValue, PropertySchema};

use super::{Names, Widgets, action, check, color, number, parts, select, slider};
use crate::tree::{add_type, children, prop, string, type_id};
use renderfi::schema::{from_value, to_value};
use renderfi::{Atom, Context, Error, Kind, NodeId, TypeId, Ui, Value, atoms};
use std::collections::HashMap;

/// Shown for a value that differs between the edited objects.
pub const MIXED: &str = "—";

/// A field value for the `value` property of an editor of the app's own
/// type (`Field::editor`): vectors become edges.
fn custom_value(v: &PropValue) -> Value {
    match v {
        PropValue::Vec2(_) | PropValue::Vec3(_) => {
            let mut e = [0.0f32; 4];
            v.components().iter().zip(&mut e).for_each(|(c, out)| *out = *c as f32);
            Value::Edges(e)
        }
        v => to_value(v),
    }
}

/// What an editor of the app's own type holds now, as a value of `kind`.
pub(crate) fn custom_read(ui: &Ui, kind: FieldKind, editor: NodeId) -> Option<PropValue> {
    let n = kind.components();
    let v = from_value(ui.context(), &ui.get(editor, "value").ok()?)?;
    Some(match (kind, v) {
        (FieldKind::Int, v) => PropValue::Int(v.as_f64()?.round() as i64),
        (FieldKind::Number | FieldKind::Angle, v) => PropValue::Number(v.as_f64()?),
        (FieldKind::Vec2 | FieldKind::Vec3 | FieldKind::Vec4, v) => PropValue::from_components(v.components().get(..n)?)?,
        (_, v) => v,
    })
}

/// An app object the grid can read values from (see [`PropertyGrid::show`]).
pub trait PropertyObject {
    /// The value of the field `id`, or None if the object has no such property.
    fn property(&self, id: &str) -> Option<PropValue>;
}

/// The user changed a value.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyChange {
    /// The id of the field.
    pub field: String,
    /// None: `value` is the whole value. Some(i): number `i` of a vector
    /// was edited and `value` is that number.
    pub component: Option<usize>,
    pub value: PropValue,
    /// The whole value of the field before this change began (before the
    /// drag or the typing). None if it was mixed or not set.
    pub old: Option<PropValue>,
    /// False while the user drags or types: show the value live. True
    /// once at the end: the change is done (one undo step).
    pub commit: bool,
}

/// What a property grid tells the app.
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyEvent {
    Change(PropertyChange),
    /// The browse button of a file path was clicked: open a file dialog
    /// and set the value.
    Browse { field: String },
    /// "Copy value": put `text` on the clipboard.
    Copy { field: String, text: String },
    /// "Paste value": call [`Widgets::paste_property`] with the clipboard text.
    Paste { field: String },
}

impl PropertyEvent {
    /// The `event` of the action that announces it.
    fn name(&self) -> &'static str {
        match self {
            PropertyEvent::Change(c) if c.commit => "change",
            PropertyEvent::Change(_) => "preview",
            PropertyEvent::Browse { .. } => "browse",
            PropertyEvent::Copy { .. } => "copy",
            PropertyEvent::Paste { .. } => "paste",
        }
    }
}

/// Type ids and atoms of the property grid, looked up once.
#[derive(Clone, Copy)]
pub(crate) struct GridNames {
    pub grid: TypeId,
    pub category: TypeId,
    pub a_row: Atom,
    pub a_category: Atom,
    pub a_body: Atom,
    pub schema: Atom,
    pub filter: Atom,
    pub show_search: Atom,
}

impl GridNames {
    pub(crate) fn new(ui: &Ui) -> Result<GridNames, Error> {
        let a = |name| ui.context().intern(name);
        Ok(GridNames {
            grid: type_id(ui, "property-grid")?,
            category: type_id(ui, "prop-category")?,
            a_row: a("prop-row"),
            a_category: a("prop-category"),
            a_body: a("prop-body"),
            schema: a("schema"),
            filter: a("filter"),
            show_search: a("search"),
        })
    }
}

/// Register the property grid node types.
pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "property-grid", "box", "An inspector: the properties of objects as rows of labels and editors, in categories. The rows come from a PropertySchema.",
        &[("on-key", action::KEY), ("focusable", "false"), ("role", "group"), ("overflow", "scroll"), ("flex-direction", "column")],
        vec![
            s("schema", "The name of a schema kept in the Ui (Ui::set_schema, rfSetPropertySchema)."),
            s("filter", "Show only rows whose label contains this text (any case)."),
            prop("search", Kind::Bool, false, "Show a search box that sets the filter."),
            s("on-change", "Action name sent for every PropertyEvent: 'preview', 'change', 'browse', 'copy' or 'paste'."),
        ])?;
    add_type(ctx, "prop-search", "input", "The search box of a property-grid. Made by the widget.",
        &[("on-change", action::PROP_SEARCH), ("display", "none"), ("flex-shrink", "0"), ("cursor", "text")], vec![])?;
    add_type(ctx, "prop-category", "box", "The header of a category of a property-grid: a click opens and closes it. Made by the widget.",
        &[("on-click", action::PROP), ("on-key", action::KEY), ("role", "button"), ("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "prop-title", "text", "The title of a category. Made by the widget.", &[("pointer-events", "none")], vec![])?;
    add_type(ctx, "prop-body", "box", "Holds the rows of a category or of a group. Made by the widget.", &[("flex-direction", "column"), ("flex-shrink", "0"), ("overflow", "hidden")], vec![])?;
    add_type(ctx, "prop-row", "box", "A row of a property-grid: a label and editors. Empty until it comes into view. Made by the widget.",
        &[("on-hover", action::TIP), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0"), ("height", "22")],
        vec![s("tooltip", "Text shown after the pointer rests on the row."), s("tooltip-key", "Language key of the tooltip.")])?;
    add_type(ctx, "prop-label", "text", "The label of a row. Made by the widget.", &[("flex-shrink", "0"), ("white-space", "nowrap"), ("overflow", "hidden")], vec![])?;
    add_type(ctx, "prop-cells", "box", "Holds the editors of a row. Made by the widget.",
        &[("flex-direction", "row"), ("align-items", "center"), ("flex-grow", "1"), ("flex-basis", "0"), ("min-width", "0")], vec![])?;
    Ok(())
}

/// Why a row does not show. A row shows when no bit is set.
const HIDE_SCHEMA: u8 = 1;
const HIDE_FILTER: u8 = 2;
const HIDE_CONDITION: u8 = 4;

struct Cat {
    id: String,
    title: String,
    title_key: String,
    /// Id of a node of the UI that lives in the body after the rows.
    slot: String,
    header: NodeId,
    body: NodeId,
    /// Closed by the user (or the schema). Shown open while a filter is set.
    closed: bool,
    /// The class on the nodes is not up to date.
    stale: bool,
}

struct Row {
    /// The field, without its children (they are rows of their own).
    field: Field,
    node: NodeId,
    cat: u32,
    /// The group row this row is inside.
    parent: Option<u32>,
    /// A group: the node that holds its rows, and whether it is closed.
    group: Option<NodeId>,
    closed: bool,
    /// The label and the editors exist.
    built: bool,
    /// The editors: one per number of a vector, else one (a file path: the input, then the button).
    cells: Vec<NodeId>,
    value: Option<PropValue>,
    /// Bit `i`: number `i` of the value differs between the objects.
    mixed: u8,
    hide: u8,
    /// Rows whose `visible_when` names this row.
    dependents: Vec<u32>,
    /// In `PropertyGrid::dirty`.
    dirty: bool,
}

/// One property grid: its rows, their values and their nodes.
pub struct PropertyGrid {
    pub(crate) node: NodeId,
    search: NodeId,
    menu: Option<NodeId>,
    cats: Vec<Cat>,
    rows: Vec<Row>,
    index: HashMap<String, u32>,
    by_node: HashMap<NodeId, u32>,
    /// Built rows whose editors do not show their value yet.
    dirty: Vec<u32>,
    /// Rows that are still empty nodes.
    unbuilt: usize,
    /// The nodes must be made again (a new schema).
    rebuild: bool,
    /// The `schema` property and the version of the named schema shown.
    named: Option<(String, u64)>,
    /// The `filter` property as applied, and in lower case.
    filter: (String, String),
    events: Vec<PropertyEvent>,
    /// Events before this index were announced with an action.
    announced: usize,
    /// The nodes whose reflected properties are shown (see `Widgets::inspect`).
    targets: Vec<NodeId>,
    /// `paint_version` when the targets were read last.
    read_at: u64,
    /// What `materialize` looked at last: nothing changed, no work.
    view_key: (u64, f32, f32, f32),
    /// The row the open context menu is for.
    menu_row: Option<u32>,
    /// Counts the schemas the grid got. A change in progress belongs to
    /// the schema it began in: its row number means nothing in the next.
    pub(crate) schema_count: u32,
}

impl PropertyGrid {
    pub(crate) fn new(ui: &mut Ui, node: NodeId) -> Result<PropertyGrid, Error> {
        // parts left by another Widgets are dropped: the rows are made again
        for c in children(ui, node).to_vec() {
            ui.destroy(c)?;
        }
        let search = parts::add(ui, node, 0, "prop-search", "")?;
        ui.set(search, atoms::PLACEHOLDER, "Search…")?;
        ui.set(search, atoms::PLACEHOLDER_KEY, "rf.property.search")?;
        Ok(PropertyGrid {
            node,
            search,
            menu: None,
            cats: Vec::new(),
            rows: Vec::new(),
            index: HashMap::new(),
            by_node: HashMap::new(),
            dirty: Vec::new(),
            unbuilt: 0,
            rebuild: false,
            named: None,
            filter: Default::default(),
            events: Vec::new(),
            announced: 0,
            targets: Vec::new(),
            read_at: u64::MAX,
            view_key: (u64::MAX, 0.0, 0.0, 0.0),
            menu_row: None,
            schema_count: 0,
        })
    }

    // ---- the schema -------------------------------------------------------------

    /// Show another schema. The values are forgotten: set them again.
    /// The rows are made at the next [`Widgets::frame`]
    /// ([`Widgets::set_property_schema`] makes them at once).
    pub fn set_schema(&mut self, schema: PropertySchema) {
        self.cats.clear();
        self.rows.clear();
        self.index.clear();
        self.dirty.clear();
        self.menu_row = None;
        self.schema_count = self.schema_count.wrapping_add(1);
        self.rows.reserve(schema.categories.iter().map(|c| c.fields.len()).sum());
        for (ci, c) in schema.categories.into_iter().enumerate() {
            self.cats.push(Cat { id: c.id, title: c.title, title_key: c.title_key, slot: c.slot, header: NodeId::default(), body: NodeId::default(), closed: c.collapsed, stale: false });
            for f in c.fields {
                self.add_field(f, ci as u32, None);
            }
        }
        for r in 0..self.rows.len() {
            if let Some(c) = &self.rows[r].field.visible_when
                && let Some(&on) = self.index.get(&c.field)
            {
                self.rows[on as usize].dependents.push(r as u32);
                // hidden until the other field has the value
                self.rows[r].hide |= HIDE_CONDITION;
            }
        }
        self.rebuild = true;
    }

    fn add_field(&mut self, mut f: Field, cat: u32, parent: Option<u32>) {
        let kids = std::mem::take(&mut f.children);
        let at = self.rows.len() as u32;
        self.index.insert(f.id.clone(), at);
        let hide = if f.hidden { HIDE_SCHEMA } else { 0 };
        self.rows.push(Row { field: f, node: NodeId::default(), cat, parent, group: None, closed: false, built: false, cells: Vec::new(), value: None, mixed: 0, hide, dependents: Vec::new(), dirty: false });
        for k in kids {
            self.add_field(k, cat, Some(at));
        }
    }

    /// The field with this id.
    pub fn field(&self, id: &str) -> Option<&Field> {
        self.index.get(id).map(|&r| &self.rows[r as usize].field)
    }

    /// Every field, in row order (a group before its fields).
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.rows.iter().map(|r| &r.field)
    }

    /// The number of rows (hidden ones too).
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    // ---- values -----------------------------------------------------------------

    /// The value of a field. With several objects: the first one's.
    pub fn value(&self, id: &str) -> Option<&PropValue> {
        self.rows[*self.index.get(id)? as usize].value.as_ref()
    }

    /// Does the field show "—" (the objects have different values)?
    pub fn is_mixed(&self, id: &str) -> bool {
        self.index.get(id).is_some_and(|&r| self.rows[r as usize].mixed != 0)
    }

    /// Show a value. Returns false if there is no such field or the value
    /// does not fit its kind. Only a row whose value changed is touched.
    pub fn set_value(&mut self, id: &str, value: impl Into<PropValue>) -> bool {
        let Some(&r) = self.index.get(id) else { return false };
        self.put(r, Some(value.into()), 0)
    }

    /// Show the values of several objects: the first one's, and "—" where
    /// they differ (each number of a vector on its own).
    pub fn set_values(&mut self, id: &str, values: &[PropValue]) -> bool {
        let Some(&r) = self.index.get(id) else { return false };
        let Some((first, rest)) = values.split_first() else { return self.put(r, None, 0) };
        let mut mixed = 0u8;
        for v in rest {
            if first.components().is_empty() || v.components().len() != first.components().len() {
                mixed |= (v != first) as u8;
            } else {
                for (i, (a, b)) in first.components().iter().zip(v.components()).enumerate() {
                    mixed |= ((a != b) as u8) << i;
                }
            }
        }
        self.put(r, Some(first.clone()), mixed)
    }

    /// Read every field from `objects` (the selected ones) and show the
    /// values: "—" where the objects differ. Fields that no object has
    /// keep their value.
    pub fn show(&mut self, objects: &[&dyn PropertyObject]) {
        let mut values = Vec::with_capacity(objects.len());
        for r in 0..self.rows.len() {
            if self.rows[r].field.kind == FieldKind::Group {
                continue;
            }
            values.clear();
            values.extend(objects.iter().filter_map(|o| o.property(&self.rows[r].field.id)));
            if !values.is_empty() {
                let id = self.rows[r].field.id.clone();
                self.set_values(&id, &values);
            }
        }
    }

    /// Store a value; mark the row and the rows that depend on it.
    fn put(&mut self, r: u32, value: Option<PropValue>, mixed: u8) -> bool {
        let row = &mut self.rows[r as usize];
        if value.as_ref().is_some_and(|v| !row.field.accepts(v)) {
            return false;
        }
        if row.value == value && row.mixed == mixed {
            return true;
        }
        row.value = value;
        row.mixed = mixed;
        self.touch(r);
        true
    }

    /// The value of row `r` changed: its editors and the rows that show
    /// only for some of its values are out of date.
    fn touch(&mut self, r: u32) {
        let row = &mut self.rows[r as usize];
        if !row.dirty {
            row.dirty = true;
            self.dirty.push(r);
        }
        for i in 0..self.rows[r as usize].dependents.len() {
            let d = self.rows[r as usize].dependents[i];
            if !self.rows[d as usize].dirty {
                self.rows[d as usize].dirty = true;
                self.dirty.push(d);
            }
        }
    }

    // ---- categories and groups --------------------------------------------------

    /// Open or close a category (by id) or a group (by field id).
    pub fn set_collapsed(&mut self, id: &str, closed: bool) -> bool {
        if let Some(c) = self.cats.iter_mut().find(|c| c.id == id) {
            c.stale |= c.closed != closed;
            c.closed = closed;
            return true;
        }
        match self.index.get(id) {
            Some(&r) if self.rows[r as usize].field.kind == FieldKind::Group => {
                let changed = self.rows[r as usize].closed != closed;
                self.rows[r as usize].closed = closed;
                if changed {
                    self.touch(r);
                }
                true
            }
            _ => false,
        }
    }

    pub fn is_collapsed(&self, id: &str) -> bool {
        self.cats.iter().find(|c| c.id == id).map(|c| c.closed).or_else(|| self.index.get(id).map(|&r| self.rows[r as usize].closed)).unwrap_or(false)
    }

    // ---- events -----------------------------------------------------------------

    /// The events since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<PropertyEvent> {
        self.announced = 0;
        std::mem::take(&mut self.events)
    }

    // ---- nodes ------------------------------------------------------------------

    /// The node of the row of a field (for tests and tools).
    pub fn row_node(&self, id: &str) -> Option<NodeId> {
        self.index.get(id).map(|&r| self.rows[r as usize].node)
    }

    /// The editor nodes of a field: one per number of a vector, else one.
    /// Empty while the row has not come into view.
    pub fn editors(&self, id: &str) -> &[NodeId] {
        self.index.get(id).map_or(&[], |&r| &self.rows[r as usize].cells)
    }

    /// The header node of a category.
    pub fn category_node(&self, id: &str) -> Option<NodeId> {
        self.cats.iter().find(|c| c.id == id).map(|c| c.header)
    }

    /// How many rows have their label and editors (the others are empty nodes).
    pub fn built_rows(&self) -> usize {
        self.rows.len() - self.unbuilt
    }

    /// Make the category and row nodes: one empty node per row.
    fn build(&mut self, ui: &mut Ui, gn: &GridNames) -> Result<(), Error> {
        // slot nodes belong to the app: move them out before the bodies go
        let home = crate::tree::parent(ui, self.node);
        for c in &self.cats {
            if let (Some(home), Some(n)) = (home, ui.find(&c.slot).filter(|_| !c.slot.is_empty())) {
                ui.insert_child(home, usize::MAX, n)?;
            }
        }
        for c in children(ui, self.node).to_vec() {
            if c != self.search {
                ui.destroy(c)?;
            }
        }
        self.menu = None;
        self.by_node.clear();
        self.by_node.reserve(self.rows.len());
        self.dirty.clear();
        let filtering = !self.filter.1.is_empty();
        for c in &mut self.cats {
            let header = ui.context_mut().create(gn.a_category)?;
            ui.context_mut().append_child(self.node, header)?;
            parts::icon(ui, header, 0, "rf-down", "prop-twirl")?;
            let title = parts::add(ui, header, 1, "prop-title", "")?;
            ui.set(title, atoms::TEXT, c.title.as_str())?;
            if !c.title_key.is_empty() {
                ui.set(title, atoms::TEXT_KEY, c.title_key.as_str())?;
            }
            let body = ui.context_mut().create(gn.a_body)?;
            ui.context_mut().append_child(self.node, body)?;
            (c.header, c.body, c.stale) = (header, body, false);
            if c.closed && !filtering {
                ui.add_class(header, "closed")?;
                ui.add_class(body, "closed")?;
            }
        }
        for r in 0..self.rows.len() {
            let row = &self.rows[r];
            let (group, hidden) = (row.field.kind == FieldKind::Group, row.hide != 0);
            let parent = match row.parent {
                Some(p) => self.rows[p as usize].group.ok_or(Error::NO_NODE)?,
                None => self.cats[row.cat as usize].body,
            };
            let ctx = ui.context_mut();
            let node = ctx.create(gn.a_row)?;
            ctx.append_child(parent, node)?;
            if group {
                // the rows of a group live in a body right after its row
                let body = ctx.create(gn.a_body)?;
                ctx.append_child(parent, body)?;
                ctx.set(body, atoms::CLASS, "nested")?;
                self.rows[r].group = Some(body);
            }
            if hidden {
                ui.set(node, atoms::DISPLAY, atoms::NONE)?;
                if let Some(body) = self.rows[r].group {
                    ui.set(body, atoms::DISPLAY, atoms::NONE)?;
                }
            }
            let row = &mut self.rows[r];
            row.node = node;
            row.built = false;
            row.dirty = false;
            row.cells.clear();
            self.by_node.insert(node, r as u32);
        }
        // the slot nodes go last in their category
        for c in &self.cats {
            if !c.slot.is_empty()
                && let Some(n) = ui.find(&c.slot)
            {
                ui.insert_child(c.body, usize::MAX, n)?;
            }
        }
        self.unbuilt = self.rows.len();
        self.rebuild = false;
        self.view_key.0 = u64::MAX;
        if filtering {
            self.apply_filter(ui)?;
        }
        Ok(())
    }

    /// Is the row inside an open category and open groups, and not hidden?
    fn reachable(&self, r: usize) -> bool {
        let row = &self.rows[r];
        if row.hide != 0 || (self.cats[row.cat as usize].closed && self.filter.1.is_empty()) {
            return false;
        }
        let mut p = row.parent;
        while let Some(i) = p {
            let g = &self.rows[i as usize];
            if g.closed || g.hide != 0 {
                return false;
            }
            p = g.parent;
        }
        true
    }

    /// Make the label and editors of the rows that came into view.
    fn materialize(&mut self, ui: &mut Ui, n: &Names) -> Result<bool, Error> {
        if self.unbuilt == 0 {
            return Ok(false);
        }
        let Some(view) = crate::tree::screen_rect(ui, self.node) else { return Ok(false) };
        let (_, sy) = ui.scroll_offset(self.node);
        let key = (ui.context().layout_version(), sy, view.y, view.height);
        if key == self.view_key {
            return Ok(false);
        }
        self.view_key = key;
        // layout rect -> screen: the scrolling above the grid, and its own
        let dy = view.y - ui.layout(self.node).map_or(view.y, |l| l.rect.y) - sy;
        // a margin, so small scrolls and Tab find rows ready
        let (top, bottom) = (view.y - 60.0, view.y + view.height + 60.0);
        let mut made = false;
        for r in 0..self.rows.len() {
            if self.rows[r].built || !self.reachable(r) {
                continue;
            }
            let Some(l) = ui.layout(self.rows[r].node) else {
                // not laid out yet: look again after the next layout
                self.view_key.0 = u64::MAX;
                continue;
            };
            let y = l.rect.y + dy;
            if y + l.rect.height >= top && y <= bottom {
                self.build_row(ui, n, r)?;
                made = true;
            }
        }
        Ok(made)
    }

    /// Make the label and the editors of row `r` and show its value.
    fn build_row(&mut self, ui: &mut Ui, n: &Names, r: usize) -> Result<(), Error> {
        if self.rows[r].built {
            return Ok(());
        }
        let row = &self.rows[r];
        let (node, f) = (row.node, &row.field);
        let mut cells = Vec::new();
        let mut class = String::new();
        if !f.doc.is_empty() {
            ui.set(node, n.tooltip, f.doc.as_str())?;
        }
        let label_of = |ui: &mut Ui, to: NodeId| -> Result<(), Error> {
            ui.set(to, atoms::TEXT, f.label.as_str())?;
            if !f.label_key.is_empty() {
                ui.set(to, atoms::TEXT_KEY, f.label_key.as_str())?;
            }
            Ok(())
        };
        if f.kind == FieldKind::Group {
            class.push_str("group");
            ui.set(node, atoms::ON_CLICK, action::PROP)?;
            ui.set(node, atoms::ON_KEY, action::KEY)?;
            ui.set(node, atoms::CURSOR, "pointer")?;
            // a group row is clicked like a button: its text does not select
            ui.set(node, atoms::USER_SELECT, "none")?;
            parts::icon(ui, node, 0, "rf-down", "prop-twirl")?;
            let label = parts::add(ui, node, 1, "prop-label", "")?;
            label_of(ui, label)?;
        } else {
            let inline = f.inline && f.kind == FieldKind::Bool;
            if inline {
                class.push_str("inline");
            } else {
                let label = parts::add(ui, node, 0, "prop-label", "")?;
                label_of(ui, label)?;
            }
            let holder = parts::add(ui, node, usize::MAX, "prop-cells", "")?;
            // the parts of an editor are made when its value is first shown (`show_row`)
            let add = |ui: &mut Ui, ty: &str| -> Result<NodeId, Error> {
                let e = ui.add(Some(holder), ty, "")?;
                ui.set(e, atoms::ON_CHANGE, action::PROP)?;
                // a read-only number or text is `readonly` (it can be
                // selected and copied, as in a browser); other editors are disabled
                if f.read_only && ty != "number-field" && ty != "input" {
                    ui.set(e, atoms::DISABLED, true)?;
                }
                Ok(e)
            };
            match f.kind {
                // the app's own editor type: it needs `value` and `on-change`
                _ if !f.editor.is_empty() => {
                    let e = ui.add(Some(holder), &f.editor, "")?;
                    ui.set(e, atoms::ON_CHANGE, action::PROP)?;
                    if f.read_only {
                        ui.set(e, atoms::DISABLED, true)?;
                    }
                    cells.push(e);
                }
                FieldKind::Number | FieldKind::Int | FieldKind::Angle | FieldKind::Vec2 | FieldKind::Vec3 | FieldKind::Vec4 => {
                    for i in 0..f.kind.components() {
                        let e = add(ui, if f.slider { "slider" } else { "number-field" })?;
                        if f.read_only && !f.slider {
                            ui.set(e, n.readonly, true)?;
                        }
                        ui.set(e, n.min, f.min)?;
                        ui.set(e, n.max, f.max)?;
                        ui.set(e, n.step, f.step)?;
                        if !f.slider {
                            ui.set(e, n.precision, f.precision as i64)?;
                            ui.set(e, n.unit, f.unit.as_str())?;
                            if let Some(l) = f.labels.get(i) {
                                ui.set(e, atoms::TEXT, l.as_str())?;
                            }
                        }
                        cells.push(e);
                    }
                }
                FieldKind::Bool => {
                    let e = add(ui, "checkbox")?;
                    if inline {
                        label_of(ui, e)?;
                    }
                    check::sync(ui, n, e)?;
                    cells.push(e);
                }
                FieldKind::Enum => {
                    let e = add(ui, "select")?;
                    for (value, label) in &f.options {
                        let o = ui.add(Some(e), "option", "")?;
                        ui.set(o, n.value, value.as_str())?;
                        ui.set(o, atoms::TEXT, label.as_str())?;
                    }
                    cells.push(e);
                }
                FieldKind::Color => cells.push(add(ui, "color-picker")?),
                FieldKind::Text | FieldKind::Path => {
                    let e = add(ui, "input")?;
                    // (also on a page of the HTML preset, whose `input` is a content box)
                    ui.set_style(e, "box-sizing: border-box")?;
                    ui.set(e, atoms::CLASS, "prop-input")?;
                    if f.read_only {
                        ui.set(e, n.readonly, true)?;
                    }
                    ui.set(e, atoms::ON_SUBMIT, action::PROP)?;
                    cells.push(e);
                    if f.kind == FieldKind::Path {
                        let b = ui.add(Some(holder), "button", "")?;
                        ui.set(b, atoms::CLASS, "prop-browse")?;
                        ui.set(b, atoms::ON_CLICK, action::PROP_BROWSE)?;
                        ui.set(b, atoms::LABEL, "Browse")?;
                        ui.set(b, atoms::LABEL_KEY, "rf.browse")?;
                        ui.add_text(b, "…", "")?;
                        if f.read_only {
                            ui.set(b, atoms::DISABLED, true)?;
                        }
                        cells.push(b);
                    }
                }
                FieldKind::Group => {}
            }
            if f.read_only {
                class.push_str(" read-only");
            }
        }
        if !class.is_empty() {
            ui.set(node, atoms::CLASS, class.trim())?;
        }
        let row = &mut self.rows[r];
        row.cells = cells;
        row.built = true;
        self.unbuilt -= 1;
        self.show_row(ui, n, r)
    }

    /// Bring the editors of a built row in line with its value, and
    /// show or hide the rows that depend on it.
    fn show_row(&mut self, ui: &mut Ui, n: &Names, r: usize) -> Result<(), Error> {
        self.rows[r].dirty = false;
        // a row that shows only for some values of another field
        if let Some(c) = &self.rows[r].field.visible_when
            && let Some(&on) = self.index.get(&c.field)
        {
            let other = &self.rows[on as usize];
            let show = other.mixed == 0 && other.value.as_ref() == Some(&c.equals);
            self.set_hide(ui, r, HIDE_CONDITION, !show)?;
        }
        let row = &self.rows[r];
        if !row.built {
            return Ok(());
        }
        let f = &row.field;
        if f.kind == FieldKind::Group {
            // rows of a group that opened may have to be made
            self.view_key.0 = u64::MAX;
            ui.set_class(row.node, "closed", row.closed)?;
            if let Some(body) = row.group {
                ui.set_class(body, "closed", row.closed)?;
            }
            return Ok(());
        }
        ui.set_class(row.node, "mixed", row.mixed != 0)?;
        for (i, &e) in row.cells.iter().enumerate() {
            let mixed = row.mixed & if f.kind.components() > 1 { 1 << i } else { 0xFF } != 0;
            match (f.kind, &row.value) {
                // an editor of the app's own type gets the whole value (a vector as edges)
                (_, v) if !f.editor.is_empty() => {
                    let value = v.as_ref().map_or(Value::Null, custom_value);
                    ui.set(e, n.value, value)?;
                }
                (k, v) if k.is_numeric() => {
                    let x = v.as_ref().and_then(|v| v.as_f64().or_else(|| v.components().get(i).copied())).unwrap_or(0.0);
                    ui.set(e, n.value, x)?;
                    if f.slider {
                        slider::sync(ui, n, e)?;
                    } else {
                        number::sync(ui, n, e)?;
                        if mixed || v.is_none() {
                            number::show_text(ui, e, if mixed { MIXED } else { "" })?;
                        }
                    }
                }
                (FieldKind::Bool, v) => check::set_checked(ui, e, v.as_ref().and_then(PropValue::as_bool).unwrap_or(false) && !mixed)?,
                (FieldKind::Enum, v) => {
                    ui.set(e, n.placeholder, if mixed { MIXED } else { "" })?;
                    ui.set(e, n.value, if mixed { "" } else { v.as_ref().and_then(PropValue::as_str).unwrap_or("") })?;
                    select::sync(ui, n, e)?;
                }
                (FieldKind::Color, v) => {
                    ui.set(e, n.value, Value::Color(v.as_ref().and_then(PropValue::as_color).unwrap_or(0)))?;
                    color::sync(ui, n, e)?;
                }
                // the text field of a text or a file path; not while the user types in it
                (FieldKind::Text | FieldKind::Path, v) if i == 0 && ui.editing() != Some(e) => {
                    ui.set(e, atoms::PLACEHOLDER, if mixed { MIXED } else { "" })?;
                    ui.set(e, atoms::TEXT, if mixed { "" } else { v.as_ref().and_then(PropValue::as_str).unwrap_or("") })?;
                }
                _ => {}
            }
            ui.set_class(e, "mixed", mixed)?;
        }
        Ok(())
    }

    fn set_hide(&mut self, ui: &mut Ui, r: usize, bit: u8, on: bool) -> Result<(), Error> {
        let row = &mut self.rows[r];
        let was = row.hide;
        row.hide = if on { was | bit } else { was & !bit };
        if (was != 0) != (row.hide != 0) && !self.rebuild {
            parts::show(ui, row.node, row.hide == 0)?;
            if let Some(body) = row.group {
                parts::show(ui, body, row.hide == 0)?;
            }
            self.view_key.0 = u64::MAX;
        }
        Ok(())
    }

    /// Show only the rows whose label or id contains the filter text. A
    /// group shows when one of its rows does; a category without rows hides.
    fn apply_filter(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let text = self.filter.1.clone();
        let mut keep = vec![text.is_empty(); self.rows.len()];
        if !text.is_empty() {
            for r in (0..self.rows.len()).rev() {
                let f = &self.rows[r].field;
                keep[r] |= f.label.to_lowercase().contains(&text) || f.id.to_lowercase().contains(&text);
                if keep[r]
                    && let Some(p) = self.rows[r].parent
                {
                    keep[p as usize] = true;
                }
            }
            // the rows of a group that matches by its own label all show
            for r in 0..self.rows.len() {
                if let Some(p) = self.rows[r].parent
                    && keep[p as usize]
                    && !self.rows.iter().enumerate().any(|(i, x)| x.parent == Some(p) && keep[i])
                {
                    keep[r] = true;
                }
            }
        }
        let mut shown = vec![false; self.cats.len()];
        for r in 0..self.rows.len() {
            self.set_hide(ui, r, HIDE_FILTER, !keep[r])?;
            shown[self.rows[r].cat as usize] |= keep[r];
        }
        for (c, shown) in self.cats.iter().zip(shown) {
            let open = !c.closed || !text.is_empty();
            parts::show(ui, c.header, shown)?;
            parts::show(ui, c.body, shown)?;
            ui.set_class(c.header, "closed", !open)?;
            ui.set_class(c.body, "closed", !open)?;
        }
        self.view_key.0 = u64::MAX;
        Ok(())
    }

    /// Read the values of the inspected nodes.
    fn read_targets(&mut self, ui: &Ui) {
        self.targets.retain(|&t| ui.context().node(t).is_some());
        let mut values = Vec::with_capacity(self.targets.len());
        for r in 0..self.rows.len() {
            values.clear();
            let id = self.rows[r].field.id.as_str();
            let Some(prop) = ui.context().lookup_atom(id) else { continue };
            values.extend(self.targets.iter().filter_map(|&t| from_value(ui.context(), &ui.get(t, prop).ok()?)).filter(|v| self.rows[r].field.accepts(v)));
            let id = id.to_string();
            self.set_values(&id, &values);
        }
    }

    /// Per frame: follow the `schema`, `filter` and `search` properties,
    /// make new rows, and show changed values. True if nodes changed.
    pub(crate) fn sync(&mut self, ui: &mut Ui, n: &Names) -> Result<bool, Error> {
        let gn = &n.grid;
        // a schema kept in the Ui under a name
        let name = string(ui, self.node, gn.schema);
        if !name.is_empty() && self.targets.is_empty() {
            let found = ui.schema(&name).map(|(s, v)| (s.clone(), v));
            if let Some((schema, version)) = found
                && self.named.as_ref() != Some(&(name.clone(), version))
            {
                self.named = Some((name, version));
                self.set_schema((*schema).clone());
            }
        }
        let mut changed = false;
        if self.rebuild {
            self.build(ui, gn)?;
            changed = true;
        }
        parts::show(ui, self.search, crate::tree::flag(ui, self.node, gn.show_search))?;
        let filter = string(ui, self.node, gn.filter);
        if filter != self.filter.0 {
            self.filter = (filter.clone(), filter.trim().to_lowercase());
            self.apply_filter(ui)?;
            changed = true;
        }
        for c in &mut self.cats {
            if std::mem::take(&mut c.stale) && self.filter.1.is_empty() {
                ui.set_class(c.header, "closed", c.closed)?;
                ui.set_class(c.body, "closed", c.closed)?;
                self.view_key.0 = u64::MAX;
            }
        }
        if !self.targets.is_empty() && self.read_at != ui.context().paint_version() {
            self.read_targets(ui);
        }
        changed |= self.materialize(ui, n)?;
        if !self.dirty.is_empty() {
            for r in std::mem::take(&mut self.dirty) {
                self.show_row(ui, n, r as usize)?;
            }
            changed = true;
        }
        if !self.targets.is_empty() {
            // after our own changes, so they do not count as news
            self.read_at = ui.context().paint_version();
        }
        Ok(changed)
    }
}

impl Widgets {
    pub(crate) fn prop_index(&self, node: NodeId) -> Option<usize> {
        self.prop_grids.iter().position(|g| g.node == node)
    }

    /// The property grid of a `property-grid` node: read values and state.
    pub fn property_grid(&self, grid: NodeId) -> Option<&PropertyGrid> {
        self.prop_grids.iter().find(|g| g.node == grid)
    }

    /// The property grid of a node, to set values or another schema. The
    /// nodes follow at the next [`Widgets::frame`].
    pub fn property_grid_mut(&mut self, grid: NodeId) -> Option<&mut PropertyGrid> {
        self.prop_grids.iter_mut().find(|g| g.node == grid)
    }

    /// Show `schema` in a property grid and make its rows now.
    pub fn set_property_schema(&mut self, ui: &mut Ui, grid: NodeId, schema: PropertySchema) -> Result<(), Error> {
        let i = self.prop_slot(ui, grid)?;
        let g = &mut self.prop_grids[i];
        g.targets.clear();
        g.named = None;
        ui.set(grid, self.n.grid.schema, "")?;
        g.set_schema(schema);
        g.sync(ui, &self.n).map(|_| ())
    }

    /// Show the reflected properties of UI nodes (of one type), grouped by
    /// their category. The grid reads the values from the nodes, and sets
    /// them itself when the user edits; it still sends the events.
    pub fn inspect(&mut self, ui: &mut Ui, grid: NodeId, nodes: &[NodeId]) -> Result<(), Error> {
        let i = self.prop_slot(ui, grid)?;
        let ty = nodes.first().and_then(|&t| crate::tree::type_of(ui, t));
        let schema = ty.map(|ty| PropertySchema::of_type(ui.context(), ty)).unwrap_or_default();
        let g = &mut self.prop_grids[i];
        g.named = None;
        g.set_schema(schema);
        g.targets = nodes.to_vec();
        g.read_at = u64::MAX;
        g.sync(ui, &self.n).map(|_| ())
    }

    /// The events of a property grid since the last call, oldest first.
    /// Call it when an action with the grid's `on-change` name arrives.
    pub fn property_events(&mut self, grid: NodeId) -> Vec<PropertyEvent> {
        self.property_grid_mut(grid).map(PropertyGrid::take_events).unwrap_or_default()
    }

    /// The index of the grid of `node`; a grid added to the tree after
    /// the last frame is taken up now.
    fn prop_slot(&mut self, ui: &mut Ui, node: NodeId) -> Result<usize, Error> {
        if !crate::tree::is(ui, node, self.n.grid.grid) {
            return Err(Error::InvalidArgument("not a property-grid node"));
        }
        self.find_prop_grids(ui, &[node]);
        self.prop_index(node).ok_or(Error::NO_NODE)
    }

    /// Make a PropertyGrid for every new property-grid node; drop those of dead nodes.
    pub(crate) fn find_prop_grids(&mut self, ui: &mut Ui, nodes: &[NodeId]) {
        self.prop_grids.retain(|g| ui.context().node(g.node).is_some());
        for &node in nodes {
            if self.prop_index(node).is_none() {
                match PropertyGrid::new(ui, node) {
                    Ok(g) => self.prop_grids.push(g),
                    Err(e) => debug_assert!(false, "property-grid: {e}"),
                }
            }
        }
    }

    /// Per frame: every grid follows its properties, values and the view.
    pub(crate) fn prop_grids_frame(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        // (a grid whose node was destroyed since the last frame has no parts to follow)
        self.prop_grids.retain(|g| ui.context().node(g.node).is_some());
        for i in 0..self.prop_grids.len() {
            let r = self.prop_grids[i].sync(ui, &self.n);
            debug_assert!(r.is_ok(), "property-grid: {r:?}");
            changed |= r.unwrap_or(false);
        }
        self.prop_route(ui);
        self.prop_gesture_check(ui);
        self.prop_announce(ui);
        changed
    }
}

/// Apply a value to the inspected nodes of a grid.
fn set_targets(ui: &mut Ui, targets: &[NodeId], f: &Field, component: Option<usize>, value: &PropValue) {
    let Some(prop) = ui.context().lookup_atom(&f.id) else { return };
    for &t in targets {
        let v = match (component, ui.get(t, prop)) {
            // one number of an edges value: keep the others of this node
            (Some(i), Ok(Value::Edges(mut e))) => {
                e[i.min(3)] = value.as_f64().unwrap_or(0.0) as f32;
                Value::Edges(e)
            }
            _ => to_value(value),
        };
        // a value the property does not take (bad text for a length) is left out
        let _ = ui.set(t, prop, v);
    }
}
