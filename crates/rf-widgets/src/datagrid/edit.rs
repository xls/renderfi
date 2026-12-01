//! The editor of a data-grid cell: a real widget node over the cell.
//!
//! A native widget cannot change the tree, so the grid only asks (the
//! `widget:grid` action) and [`Widgets`] does the work: it adds an `input`,
//! a `select` or a `color-picker` as a child of the grid, and gives the
//! value back when the user is done. The grid places the child over the
//! cell in its layout, also while it scrolls.
//!
//! - text and numbers: an `input`. Enter keeps the text and goes one row
//!   down, Tab one cell to the side, a click elsewhere keeps it too,
//!   Escape throws it away;
//! - choices: a `select` with its list open. Choosing keeps, Escape cancels;
//! - colors: a `color-picker` with its popup open. Every pick is kept.

use super::source::{CellValue, Column, ColumnKind, parse_value};
use super::view::DataGrid;
use super::{INTERNAL_ACTION, to_window};
use crate::widgets::{Widgets, color, select};
use renderfi::native::Rect;
use renderfi::{Action, Error, Input, Key, NodeId, Ui, atoms};

/// `on-submit` of the text editor.
pub(crate) const SUBMIT: &str = "widget:grid-submit";
/// `on-change` of the select and the color-picker editors.
const CHANGE: &str = "widget:grid-change";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Choice,
    Color,
}

/// The one open cell editor.
pub(crate) struct GridEditor {
    grid: NodeId,
    node: NodeId,
    kind: Kind,
    column: Column,
    /// Where the editor was put (the grid's own coordinates).
    rect: Rect,
    /// The list or picker popup was opened (it needs a layout first).
    opened: bool,
}

fn with_grid<R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&mut DataGrid, &mut renderfi::WidgetCx) -> R) -> Option<R> {
    ui.with_native::<DataGrid, _>(grid, f)
}

impl Widgets {
    /// True while a data-grid has the keyboard (not its editor).
    pub(crate) fn grid_focused(&self, ui: &Ui) -> bool {
        ui.focused().is_some_and(|f| crate::tree::type_of(ui, f).is_some_and(|t| crate::tree::type_id(ui, "data-grid") == Ok(t)))
    }

    /// An action of a grid or its text editor. Returns Ok for all of them.
    pub(crate) fn grid_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        match (&*a.name, a.event) {
            (INTERNAL_ACTION, "emit") if a.payload.as_str() == Some("edit") => self.grid_open(ui, a.node),
            (INTERNAL_ACTION, "emit") if matches!(a.payload.as_str(), Some("cell-enter" | "cell-focus")) => {
                self.data_grid_enter(ui, a.node, a.payload.as_str() == Some("cell-enter"));
                Ok(())
            }
            // Enter: keep the text and go one row down
            (SUBMIT, "submit") if self.grid_edit.as_ref().is_some_and(|e| e.node == a.node) => self.grid_commit_text(ui, (1, 0), true),
            _ => Ok(()),
        }
    }

    /// Put an editor over the cell the grid asked for.
    fn grid_open(&mut self, ui: &mut Ui, grid: NodeId) -> Result<(), Error> {
        self.grid_end(ui, None, (0, 0), false)?;
        let Some(start) = with_grid(ui, grid, |g, cx| g.take_edit(cx)).flatten() else { return Ok(()) };
        let (ty, kind) = match start.column.kind {
            ColumnKind::Choice(_) => ("select", Kind::Choice),
            ColumnKind::Color => ("color-picker", Kind::Color),
            _ => ("input", Kind::Text),
        };
        // (a text editor is border-box also on a page of the HTML preset,
        // whose `input` is a content box)
        let node = ui.add(Some(grid), ty, if kind == Kind::Text { "box-sizing: border-box" } else { "" })?;
        ui.set(node, atoms::CLASS, if start.column.alignment() == super::Align::End { "grid-editor end" } else { "grid-editor" })?;
        match (&start.column.kind, kind) {
            (ColumnKind::Choice(options), _) => {
                for option in options {
                    let o = ui.add(Some(node), "option", "")?;
                    ui.set(o, atoms::TEXT, option.as_str())?;
                }
                ui.set(node, atoms::ON_CHANGE, CHANGE)?;
                select::set_value(ui, node, &start.text)?;
            }
            (_, Kind::Color) => {
                ui.set(node, atoms::ON_CHANGE, CHANGE)?;
                color::set_value(ui, node, match start.value {
                    CellValue::Color(c) => c,
                    _ => 0xFF80_8080,
                })?;
            }
            _ => {
                ui.set(node, atoms::ON_SUBMIT, SUBMIT)?;
                if start.typed {
                    // typing started it: the typed text, with the caret after it
                    ui.focus(Some(node));
                    self.out.extend(ui.insert_text(&start.text));
                } else {
                    ui.set(node, atoms::TEXT, start.text.as_str())?;
                    ui.focus(Some(node)); // all text selected
                }
            }
        }
        self.grid_edit = Some(GridEditor { grid, node, kind, column: start.column, rect: start.rect, opened: false });
        Ok(())
    }

    /// Close the editor. `value` goes into the cell; `step` moves the
    /// active cell (rows, columns); `focus` gives the grid the keyboard.
    fn grid_end(&mut self, ui: &mut Ui, value: Option<CellValue>, step: (i32, i32), focus: bool) -> Result<(), Error> {
        let Some(e) = self.grid_edit.take() else { return Ok(()) };
        if self.popup.as_ref().is_some_and(|p| p.owner == e.node) {
            self.close_popup(ui);
        }
        with_grid(ui, e.grid, |g, cx| {
            if let Some(v) = value {
                g.commit(cx, v);
            }
            g.end_edit(cx, step, focus);
        });
        let _ = ui.destroy(e.node);
        self.grid_flush(ui);
        Ok(())
    }

    /// Actions a grid made while we called it (a cell change, a new
    /// selection) go to the app with the others.
    fn grid_flush(&mut self, ui: &mut Ui) {
        for a in ui.take_actions() {
            if !self.handle(ui, &a) {
                self.out.push(a);
            }
        }
    }

    /// Keep what was typed (text that does not fit the column is dropped).
    fn grid_commit_text(&mut self, ui: &mut Ui, step: (i32, i32), focus: bool) -> Result<(), Error> {
        let Some(e) = &self.grid_edit else { return Ok(()) };
        let typed = ui.get(e.node, atoms::TEXT)?;
        let value = typed.as_str().and_then(|t| parse_value(t, &e.column));
        self.grid_end(ui, value, step, focus)
    }

    /// Keys the open text editor must not get: Escape cancels, Tab keeps
    /// the text and goes to the next cell. Returns the actions when the
    /// event was used.
    pub(crate) fn grid_pre_input(&mut self, ui: &mut Ui, event: &Input) -> Option<Vec<Action>> {
        self.grid_edit.as_ref().filter(|e| e.kind == Kind::Text)?;
        let Input::Key { key, pressed: true, mods } = event else { return None };
        let r = match key {
            Key::Escape => self.grid_end(ui, None, (0, 0), true),
            Key::Tab => self.grid_commit_text(ui, (0, if mods.shift { -1 } else { 1 }), true),
            _ => return None,
        };
        debug_assert!(r.is_ok(), "grid editor key: {r:?}");
        Some(std::mem::take(&mut self.out))
    }

    /// After an input event: take the editors' own change actions out of
    /// `actions`, and close the editor when the user left it.
    pub(crate) fn grid_after_input(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if self.grid_edit.is_none() {
            return;
        }
        // the select and the picker report through `out`
        actions.append(&mut self.out);
        let mut changed = false;
        actions.retain(|a| {
            let ours = &*a.name == CHANGE;
            changed |= ours;
            !ours
        });
        if changed {
            let r = self.grid_changed(ui);
            debug_assert!(r.is_ok(), "grid editor change: {r:?}");
        }
        self.grid_left(ui);
        actions.append(&mut self.out);
    }

    /// The select or the picker has a new value.
    fn grid_changed(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(e) = &self.grid_edit else { return Ok(()) };
        match e.kind {
            Kind::Choice => {
                let value = CellValue::Text(select::value(ui, e.node));
                self.grid_end(ui, Some(value), (0, 0), true)
            }
            Kind::Color => {
                // every pick is kept; the picker stays open
                let (grid, value) = (e.grid, CellValue::Color(color::value(ui, e.node)));
                with_grid(ui, grid, |g, cx| g.commit(cx, value));
                self.grid_flush(ui);
                Ok(())
            }
            Kind::Text => Ok(()),
        }
    }

    /// Close the editor when the user left it: a text editor that lost
    /// the keyboard keeps its text; a closed list or picker ends the edit.
    /// Returns true if the editor closed.
    fn grid_left(&mut self, ui: &mut Ui) -> bool {
        let Some(e) = &self.grid_edit else { return false };
        let r = match e.kind {
            Kind::Text if ui.editing() != Some(e.node) => self.grid_commit_text(ui, (0, 0), false),
            Kind::Choice | Kind::Color if e.opened && self.popup.as_ref().is_none_or(|p| p.owner != e.node) => {
                // the keyboard goes back to the grid unless the user moved it elsewhere
                let focus = ui.focused().is_none_or(|f| f == e.node);
                self.grid_end(ui, None, (0, 0), focus)
            }
            _ => return false,
        };
        debug_assert!(r.is_ok(), "grid editor closed: {r:?}");
        true
    }

    /// Per frame: open the popup of a new select or picker (it needs a
    /// layout), follow the cell while the grid scrolls, close it when the
    /// user left. Returns true if something changed.
    pub(crate) fn grid_frame(&mut self, ui: &mut Ui) -> bool {
        let Some(e) = &mut self.grid_edit else { return false };
        let (grid, node, kind) = (e.grid, e.node, e.kind);
        if ui.context().node(grid).is_none() || ui.context().node(node).is_none() {
            self.grid_edit = None;
            return true;
        }
        let mut changed = false;
        // the grid's layout moves the editor; keep its rect for `grid_editor`
        match with_grid(ui, grid, |g, _| g.editor_rect()) {
            Some(Some(rect)) => e.rect = rect,
            // The grid ended the edit (its cell is gone, or the rows moved
            // and have no keys): close the editor, keep nothing. The
            // keyboard does not go to the grid: the active cell may be
            // another record now, and keys still on their way would edit it.
            Some(None) => {
                if ui.focused() == Some(node) {
                    ui.focus(None);
                }
                let r = self.grid_end(ui, None, (0, 0), false);
                debug_assert!(r.is_ok(), "grid editor closed: {r:?}");
                return true;
            }
            None => {}
        }
        if !e.opened && kind != Kind::Text && ui.layout(node).is_some() {
            e.opened = true;
            let r = if kind == Kind::Choice { self.open_select(ui, node) } else { self.open_color(ui, node) };
            debug_assert!(r.is_ok(), "grid editor popup: {r:?}");
            changed = true;
        }
        changed | self.grid_left(ui)
    }

    /// The cell editor of a data grid, while one is open: the node and its
    /// place in the window. For tests and tools.
    pub fn grid_editor(&self, ui: &Ui) -> Option<(NodeId, Rect)> {
        let e = self.grid_edit.as_ref()?;
        Some((e.node, to_window(ui, e.grid, Some(e.rect))?))
    }
}
