//! Template cells: real nodes (components, widgets, markup) in the cells
//! of a template column, for the rows in view only.
//!
//! Every template column has a pool of instances ([`crate::reuse`]): row
//! `r` lives in slot `r % slots`, so scrolling gives a few slots another
//! row and sets only the props that differ. The grid places the instances
//! over their cells in its `layout` (`Children::place_clipped`), so moving
//! them is no work for the layout of anything else. The other columns keep
//! the grid's own paint.
//!
//! A native widget cannot change the tree, so [`sync`] does the work that
//! needs the `Ui` (make instances, set props, read what the user changed)
//! between frames: after input ([`crate::Widgets`]), in the functions of
//! [`crate::datagrid`] that move the view, and in `Widgets::frame`.

use super::source::{CellTemplate, PropFrom, from_prop, to_prop};
use super::view::{DataGrid, RowRef};
use super::GridEvent;
use crate::reuse::{Bound, Window};
use crate::tree::{children, type_id};
use renderfi::{Atom, Error, NodeId, Ui, Value, atoms};
use std::collections::HashMap;
use std::sync::Arc;

/// One template cell node and the row it shows.
pub(crate) struct Slot {
    /// The node over the cell (a child of the grid).
    pub node: NodeId,
    /// (shown row, source row). None: hidden.
    pub shown: Option<(usize, usize)>,
    bound: Bound,
    /// The prop name of each field of `bound`.
    names: Vec<Arc<str>>,
    /// Markup templates: the data path the `{item.x}` bindings read.
    scope: Option<String>,
}

/// The instances of one template column.
pub(crate) struct Pool {
    /// The source column.
    pub col: usize,
    template: Arc<CellTemplate>,
    /// A `<grid-template>` child with the markup of the cells.
    markup: Option<NodeId>,
    pub slots: Vec<Slot>,
}

/// The template cells of one grid. It lives in the grid; [`sync`] takes
/// it out while it works with the `Ui`.
#[derive(Default)]
pub(crate) struct Cells {
    pub pools: Vec<Pool>,
    /// Instance node -> (pool, slot).
    pub index: HashMap<NodeId, (usize, usize)>,
    /// What the slots were filled for: the window, the data version and
    /// the column set. Equal: nothing to do.
    filled: Option<(Window, u64)>,
    /// `paint_version` when the instances were last read for changes.
    scanned: u64,
    /// Instances made so far (tests and benchmarks: it stops growing).
    pub made: usize,
}

impl Cells {
    /// The source row and column the cell node `node` shows.
    pub(crate) fn cell_of(&self, node: NodeId) -> Option<(usize, usize)> {
        let &(p, s) = self.index.get(&node)?;
        let pool = &self.pools[p];
        Some((pool.slots[s].shown?.1, pool.col))
    }

    /// The node over the cell of shown row `r` and source column `col`.
    pub(crate) fn node_at(&self, r: usize, col: usize) -> Option<NodeId> {
        let pool = self.pools.iter().find(|p| p.col == col)?;
        let n = pool.slots.len();
        let slot = pool.slots.get(r % n.max(1))?;
        (slot.shown.map(|s| s.0) == Some(r)).then_some(slot.node)
    }

    /// Is there a node over this cell (shown row, source column)?
    pub(crate) fn covers(&self, r: usize, col: usize) -> bool {
        self.node_at(r, col).is_some()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pools.is_empty()
    }
}

/// The value of one prop for a source row.
fn prop_value(g: &DataGrid, from: &PropFrom, row: usize, col: usize) -> Value {
    match from {
        PropFrom::Col(c) => g.source().filter(|s| *c < s.column_count()).map_or(Value::Null, |s| to_prop(&s.cell(row, *c))),
        PropFrom::Value => g.source().map_or(Value::Null, |s| to_prop(&s.cell(row, col))),
        PropFrom::Row => Value::Int(row as i64),
        PropFrom::Const(v) => v.clone(),
    }
}

/// Bring the template cells of `grid` up to date: keep what the user
/// changed in a cell (it goes to the source and the app hears it), make
/// instances for a new view size, give slots their rows and props.
/// Returns the instances that got new props (their widgets' parts may
/// need a sync), or None when no slot shows another row.
pub(crate) fn sync(ui: &mut Ui, grid: NodeId) -> Option<Vec<NodeId>> {
    let mut cells = ui.with_native::<DataGrid, _>(grid, |g, _| g.take_cells())??;
    let touched = sync_cells(ui, grid, &mut cells);
    let moved = touched.is_some();
    ui.with_native::<DataGrid, _>(grid, |g, cx| g.put_cells(cells, moved, cx));
    touched.filter(|t| !t.is_empty())
}

fn sync_cells(ui: &mut Ui, grid: NodeId, cells: &mut Cells) -> Option<Vec<NodeId>> {
    // 1. what the user changed in the cells, before slots get other rows
    let version = ui.context().paint_version();
    if cells.scanned != version {
        cells.scanned = version;
        let mut edits = Vec::new();
        for (p, pool) in cells.pools.iter_mut().enumerate() {
            for (s, slot) in pool.slots.iter_mut().enumerate() {
                if slot.shown.is_some() {
                    edits.extend(slot.bound.take_edits(ui).into_iter().map(|(f, v)| (p, s, f, v)));
                }
            }
        }
        if !edits.is_empty() {
            ui.with_native::<DataGrid, _>(grid, |g, cx| apply_edits(g, cx, cells, edits));
        }
    }
    // 2. the pools the columns want, with enough slots
    let (wanted, window, version) = ui.with_native::<DataGrid, _>(grid, |g, _| (g.template_columns(), g.cell_window(), g.data_version()))?;
    // new nodes count as touched: their widgets get their parts at once
    let mut touched = Vec::new();
    let same_set = cells.pools.len() == wanted.len() && cells.pools.iter().zip(&wanted).all(|(p, (c, t))| p.col == *c && Arc::ptr_eq(&p.template, t));
    if !same_set {
        for pool in cells.pools.drain(..) {
            for slot in pool.slots {
                let _ = ui.destroy(slot.node);
            }
        }
        cells.index.clear();
        let markup = markup_templates(ui, grid);
        cells.pools = wanted.into_iter().map(|(col, template)| Pool { col, markup: template.ty.is_empty().then(|| markup.iter().find(|m| m.0 == col).map(|m| m.1)).flatten(), template, slots: Vec::new() }).collect();
        cells.filled = None;
    }
    for p in 0..cells.pools.len() {
        let grown = cells.pools[p].slots.len() < window.slots;
        while cells.pools[p].slots.len() < window.slots {
            let k = cells.pools[p].slots.len();
            match make_slot(ui, grid, &cells.pools[p], k) {
                Ok(slot) => {
                    touched.push(slot.node);
                    cells.index.insert(slot.node, (p, k));
                    cells.pools[p].slots.push(slot);
                    cells.made += 1;
                }
                // (a type that does not exist: the column keeps the grid's own paint)
                Err(_) => break,
            }
        }
        if grown {
            // a new slot count moves rows between slots
            cells.pools[p].slots.iter_mut().for_each(|s| s.shown = None);
            cells.filled = None;
        }
    }
    if cells.filled == Some((window, version)) {
        return (!touched.is_empty() || !same_set).then_some(touched);
    }
    cells.filled = Some((window, version));
    // 3. rows and props, inside the grid (it has the source)
    // The cell that holds the keyboard focus: when it shows another record
    // after this, the focus goes back to the grid. Else a key would change
    // a row the user did not pick.
    let held = ui.focused().and_then(|f| crate::tree::ancestors(ui, f).find_map(|n| cells.index.get(&n).copied()));
    let (pending, left) = ui.with_native::<DataGrid, _>(grid, |g, _| {
        let record = |cells: &Cells| held.map(|(p, s)| cells.pools[p].slots[s].shown.map(|(_, row)| g.record_of(row)));
        let before = record(cells);
        let pending = assign(g, cells, window);
        (pending, before != record(cells))
    })?;
    if left {
        ui.focus(Some(grid));
    }
    // 4. set the props that differ
    for (p, s, name, value) in pending {
        let slot = &mut cells.pools[p].slots[s];
        let field = match slot.names.iter().position(|n| *n == name) {
            Some(i) => i,
            None => add_field(ui, slot, &name),
        };
        if slot.bound.set(ui, field, value) && touched.last() != Some(&slot.node) {
            touched.push(slot.node);
        }
    }
    // a cell that shows nothing is hidden by the grid's layout; it keeps its props
    Some(touched)
}

/// Give each slot of the window its row; returns the props to set:
/// (pool, slot, prop, value) for those that differ from what the slot shows.
fn assign(g: &DataGrid, cells: &mut Cells, window: Window) -> Vec<(usize, usize, Arc<str>, Value)> {
    let mut pending = Vec::new();
    let mut props = super::source::CellProps::default();
    for (p, pool) in cells.pools.iter_mut().enumerate() {
        let n = pool.slots.len();
        if n == 0 {
            continue;
        }
        let mut wanted: Vec<Option<(usize, usize)>> = vec![None; n];
        for r in window.first..window.last {
            if let RowRef::Data(row) = g.row_ref(r) {
                wanted[r % n] = Some((r, row));
            }
        }
        for (s, slot) in pool.slots.iter_mut().enumerate() {
            slot.shown = wanted[s];
            let Some((_, row)) = slot.shown else { continue };
            for (name, from) in &pool.template.props {
                let v = prop_value(g, from, row, pool.col);
                if slot.value(name) != Some(&v) {
                    pending.push((p, s, name.clone(), v));
                }
            }
            if let (Some(fill), Some(src)) = (&pool.template.fill, g.source()) {
                props.items.clear();
                fill(src, row, &mut props);
                for (name, v) in props.items.drain(..) {
                    if slot.value(&name) != Some(&v) {
                        pending.push((p, s, name, v));
                    }
                }
            }
        }
    }
    pending
}

impl Slot {
    fn value(&self, name: &str) -> Option<&Value> {
        let i = self.names.iter().position(|n| &**n == name)?;
        Some(&self.bound.fields[i].value)
    }
}

/// A field for a prop the slot does not have yet. Returns its index.
fn add_field(ui: &mut Ui, slot: &mut Slot, name: &Arc<str>) -> usize {
    slot.names.push(name.clone());
    match &slot.scope {
        Some(scope) => slot.bound.add_data(format!("{scope}.{name}")),
        None => {
            let prop = ui.context().intern(name);
            slot.bound.add_prop(ui, slot.node, prop)
        }
    }
}

/// The data scope of the template cells of `grid`: each slot has a scope
/// below it.
fn scope_of(grid: NodeId) -> String {
    format!("rf-grid.g{}-{}", grid.index().unwrap_or(0), grid.generation())
}

/// `grid` went away: the values of its template cells go too.
pub(crate) fn forget(ui: &mut Ui, grid: NodeId) {
    ui.forget_data(&scope_of(grid));
}

/// A new instance for slot `k` of a pool: a node of the template's type,
/// or a `grid-cell` with the markup of a `<grid-template>` inside.
fn make_slot(ui: &mut Ui, grid: NodeId, pool: &Pool, k: usize) -> Result<Slot, Error> {
    let mut slot = Slot { node: NodeId::NULL, shown: None, bound: Bound::default(), names: Vec::new(), scope: None };
    match pool.markup {
        Some(template) => {
            let node = ui.add(Some(grid), "grid-cell", "")?;
            let scope = format!("{}.c{}.s{k}", scope_of(grid), pool.col);
            for n in ui.instantiate_template(template, &scope) {
                ui.append_child(node, n)?;
            }
            let (bound, names) = Bound::of_scope(ui, &scope);
            slot.bound = bound;
            slot.names = names.into_iter().map(Arc::from).collect();
            slot.node = node;
            slot.scope = Some(scope);
        }
        None => {
            let ty = if pool.template.ty.is_empty() { "grid-cell" } else { &pool.template.ty };
            slot.node = ui.add(Some(grid), ty, "")?;
            let class = ui.get(slot.node, atoms::CLASS).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            ui.set(slot.node, atoms::CLASS, if class.is_empty() { "grid-cell".to_string() } else { format!("{class} grid-cell") })?;
        }
    }
    // the props the template names, in its order
    for (name, _) in &pool.template.props {
        if !slot.names.contains(name) {
            add_field(ui, &mut slot, name);
        }
    }
    Ok(slot)
}

/// The `<grid-template column="N" props="...">` children of a grid with
/// markup inside: (source column, node).
fn markup_templates(ui: &Ui, grid: NodeId) -> Vec<(usize, NodeId)> {
    let Ok(ty) = type_id(ui, "grid-template") else { return Vec::new() };
    let column = ui.context().intern("column");
    children(ui, grid)
        .iter()
        .copied()
        .filter(|&c| crate::tree::is(ui, c, ty) && ui.has_template(c))
        .filter_map(|c| Some((ui.get(c, column).ok()?.as_f32()? as usize, c)))
        .collect()
}

/// The templates of the `<grid-template>` children of a grid: (source
/// column, template). A child with markup inside has an empty type.
pub(crate) fn templates_of_children(ui: &Ui, grid: NodeId) -> Vec<(usize, Option<Arc<CellTemplate>>)> {
    let Ok(ty) = type_id(ui, "grid-template") else { return Vec::new() };
    let atom = |n: &str| ui.context().intern(n);
    let (column, props, kind) = (atom("column"), atom("props"), atom("type"));
    let text = |c: NodeId, a: Atom| ui.get(c, a).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let mut out = Vec::new();
    for &c in children(ui, grid).iter().filter(|&&c| crate::tree::is(ui, c, ty)) {
        let Some(col) = ui.get(c, column).ok().and_then(|v| v.as_f32()).filter(|v| *v >= 0.0) else { continue };
        // a type names the node of a cell; without one the markup inside is the cell
        let name = text(c, kind);
        if name.is_empty() && !ui.has_template(c) {
            continue;
        }
        // a prop list that cannot be read: the column keeps the grid's own paint
        out.push((col as usize, CellTemplate::parse(&name, &text(c, props)).ok().map(Arc::new)));
    }
    out
}

/// Changes the user made in cells: a prop bound to a column goes to the
/// source (a [`GridEvent::Change`]); another prop is told to the app
/// ([`GridEvent::CellEdit`]).
fn apply_edits(g: &mut DataGrid, cx: &mut renderfi::WidgetCx, cells: &Cells, edits: Vec<(usize, usize, usize, Value)>) {
    for (p, s, field, value) in edits {
        let pool = &cells.pools[p];
        let slot = &pool.slots[s];
        let Some((r, row)) = slot.shown else { continue };
        let name = slot.names[field].clone();
        let from = pool.template.props.iter().find(|(n, _)| *n == name).map(|(_, f)| f.clone());
        let target = match from {
            Some(PropFrom::Col(c)) => Some(c),
            Some(PropFrom::Value) => Some(pool.col),
            _ => None,
        };
        let parsed = target.and_then(|c| Some((c, from_prop(&value, g.column(c)?)?)));
        match parsed {
            Some((c, v)) => {
                g.set_source_cell(cx, r, c, v);
            }
            None => g.cell_edit(cx, GridEvent::CellEdit { row, col: pool.col, prop: name, value }),
        }
    }
}
