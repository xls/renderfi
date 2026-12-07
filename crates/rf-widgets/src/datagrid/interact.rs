//! Template cells and the widgets controller: input inside cells, the
//! keyboard between the grid and the widgets in its cells, and the parts
//! of widgets that show another row.
//!
//! - A press on a widget in a cell is the widget's (a checkbox flips, a
//!   slider moves); the cell becomes the active one. A press on a part of
//!   a cell that takes no focus selects the cell and gives the grid the
//!   keyboard.
//! - Enter or F2 on a template cell puts the keyboard into its first
//!   widget (Enter on a cell with none goes one row down). Tab and
//!   Shift+Tab step through the cell's widgets, then back to the grid,
//!   one cell to the side. Escape goes back to the grid.
//! - An action from inside a cell (a button) reaches the app as usual; a
//!   [`GridEvent::CellAction`] tells which row and column it came from.

use super::view::DataGrid;
use super::{GridEvent, cell_of, sync};
use crate::Widgets;
use crate::tree::{ancestors, children, inside, parent, type_of};
use renderfi::{Action, NodeId, Ui};

fn with_grid<R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&mut DataGrid, &mut renderfi::WidgetCx) -> R) -> Option<R> {
    ui.with_native::<DataGrid, _>(grid, f)
}

impl Widgets {
    /// After an input event: tell which cells the actions came from, bring
    /// the template cells in line (what the user changed goes to the
    /// sources), and sync the widgets that show another row.
    pub(crate) fn data_grids_after_input(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if self.data_grids.is_empty() {
            return;
        }
        for a in actions.iter() {
            if let Some((grid, row, col)) = cell_of(ui, a.node) {
                let event = GridEvent::CellAction { row, col, name: a.name.clone(), event: a.event };
                with_grid(ui, grid, |g, _| g.push_event(event));
            }
        }
        self.data_grids_sync(ui);
        // the grids' actions (a cell the user changed) go with the others
        for a in ui.take_actions() {
            if !self.handle(ui, &a) {
                actions.push(a);
            }
        }
    }

    /// Sync the template cells of every grid. Actions they make (a cell the
    /// user changed) wait in the `Ui` for the app. True if a cell changed.
    pub(crate) fn data_grids_sync(&mut self, ui: &mut Ui) -> bool {
        self.data_grids.retain(|&g| {
            let alive = ui.context().node(g).is_some();
            if !alive {
                super::cells::forget(ui, g);
            }
            alive
        });
        let mut changed = false;
        for g in self.data_grids.clone() {
            let touched = sync(ui, g);
            changed |= !touched.is_empty();
            // the widgets in those cells: their parts follow the new values now
            let mut stack = touched;
            while let Some(n) = stack.pop() {
                if let Some(kind) = type_of(ui, n).and_then(|ty| self.kind(ty)) {
                    let r = self.sync_kind(ui, n, kind);
                    debug_assert!(r.is_ok(), "sync in a grid cell: {r:?}");
                }
                stack.extend(children(ui, n));
            }
        }
        changed
    }

    /// A press at a node: inside a template cell, that cell becomes the
    /// active one. On a part that takes no focus the grid takes the
    /// keyboard too (on a widget, the widget keeps it).
    pub(crate) fn data_grid_press(&mut self, ui: &mut Ui, hit: NodeId) {
        let Some((grid, row, col)) = cell_of(ui, hit) else { return };
        let widget = ancestors(ui, hit).take_while(|&n| n != grid).any(|n| ui.can_focus(n));
        with_grid(ui, grid, |g, cx| {
            if let Some(r) = g.shown_row(row) {
                g.activate(cx, r, col);
            }
            if !widget {
                cx.focus();
            }
        });
    }

    /// The grid asked to put the keyboard into its active template cell
    /// (Enter: "cell-enter", F2: "cell-focus").
    pub(crate) fn data_grid_enter(&mut self, ui: &mut Ui, grid: NodeId, enter: bool) {
        let node = with_grid(ui, grid, |g, _| {
            let (r, col) = g.active_cell();
            g.cells.node_at(r, col)
        })
        .flatten();
        match node.and_then(|n| ui.focus_order(Some(n)).first().copied()) {
            Some(first) => ui.focus(Some(first)),
            // nothing to focus in the cell: Enter goes on as on other cells
            None if enter => drop(with_grid(ui, grid, |g, cx| g.step(cx, (1, 0)))),
            None => {}
        }
    }

    /// The grid and the template cell that hold the focused node, when it
    /// is inside a cell.
    fn focused_cell(&self, ui: &Ui) -> Option<(NodeId, NodeId)> {
        let f = ui.focused()?;
        let grid = self.data_grids.iter().copied().find(|&g| g != f && inside(ui, f, g))?;
        let cell = ancestors(ui, f).find(|&n| parent(ui, n) == Some(grid))?;
        Some((grid, cell))
    }

    /// Escape in a widget of a template cell: back to the grid. True if it
    /// did that.
    pub(crate) fn data_grid_escape(&mut self, ui: &mut Ui) -> bool {
        let Some((grid, _)) = self.focused_cell(ui) else { return false };
        ui.focus(Some(grid));
        true
    }

    /// Tab in a widget of a template cell: the next widget of the cell;
    /// after the last one the grid, one cell to the right (Shift+Tab: the
    /// one before, then the cell to the left). True if it did that.
    pub(crate) fn data_grid_tab(&mut self, ui: &mut Ui, forward: bool) -> bool {
        let Some((grid, cell)) = self.focused_cell(ui) else { return false };
        let list = ui.focus_order(Some(cell));
        // (a field being typed in counts as its widget's Tab stop)
        let at = ui.focused().and_then(|f| ui.tab_stop(f)).and_then(|f| list.iter().position(|&n| n == f));
        match (at, forward) {
            (Some(i), true) if i + 1 < list.len() => ui.focus(Some(list[i + 1])),
            (Some(i), false) if i > 0 => ui.focus(Some(list[i - 1])),
            _ => {
                ui.focus(Some(grid));
                with_grid(ui, grid, |g, cx| g.step(cx, (0, if forward { 1 } else { -1 })));
            }
        }
        true
    }

    /// The core's Tab moved the focus from `before` into a template cell
    /// (cells are reused: their order in the tree means nothing). From the
    /// grid it goes on past the grid; from elsewhere the grid takes it.
    pub(crate) fn data_grid_tab_landed(&mut self, ui: &mut Ui, before: Option<NodeId>, forward: bool) {
        let Some((grid, _)) = self.focused_cell(ui) else { return };
        if before != Some(grid) {
            ui.focus(Some(grid));
            return;
        }
        let order: Vec<NodeId> = ui.focus_order(None).into_iter().filter(|&n| n == grid || !inside(ui, n, grid)).collect();
        if let Some(i) = order.iter().position(|&n| n == grid) {
            let next = if forward { (i + 1) % order.len() } else { (i + order.len() - 1) % order.len() };
            ui.focus(Some(order[next]));
        }
    }

    /// The data grids of the tree (they may have template cells).
    pub(crate) fn find_data_grids(&mut self, ui: &mut Ui, grids: Vec<NodeId>) {
        for &g in &self.data_grids {
            if !grids.contains(&g) && ui.context().node(g).is_none() {
                super::cells::forget(ui, g);
            }
        }
        self.data_grids = grids;
    }
}
