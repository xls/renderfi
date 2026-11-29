//! What the user does in a property grid: edits (with a live preview and
//! one commit per drag), opening and closing, keys, and the context menu.

use super::{FieldKind, PropValue, PropertyChange, PropertyEvent, PropertyGrid, set_targets};
use crate::tree::{ancestors, is, screen_rect, string};
use crate::widgets::edit_menu::EditTarget;
use crate::widgets::{Anchor, Widgets, action, action_for, check, color, number, select};
use renderfi::{Action, EditCommand, Error, Key, NodeId, Ui, atoms};

/// More unread events than this: the oldest are dropped (an app that
/// never reads them must not grow without end).
const MAX_EVENTS: usize = 4096;

/// A change the user is in the middle of: a drag, or typing in a text
/// field. Its commit is sent when it ends.
pub(crate) struct Pending {
    grid: NodeId,
    /// The schema the row is in (`PropertyGrid::schema_count`).
    schema: u32,
    row: u32,
    component: Option<usize>,
    editor: NodeId,
    /// The value and the mixed bits before the change began.
    old: (Option<PropValue>, u8),
    /// Typing in a text field: ends when the field loses the keyboard.
    /// Else a pointer gesture: ends when the button goes up.
    typing: bool,
}

/// Pointer and edit state shared by all property grids of a `Widgets`.
#[derive(Default)]
pub(crate) struct Gesture {
    /// A pointer button is down (changes made now are previews).
    pub pointer_down: bool,
    pub pending: Option<Pending>,
    /// Actions of editors and menu items, to handle with the `Ui` at hand.
    pub inbox: Vec<Action>,
}

impl PropertyGrid {
    /// The value an event reports: the whole value, or one number of a vector.
    fn reported(&self, r: usize, component: Option<usize>) -> Option<PropValue> {
        let v = self.rows[r].value.as_ref()?;
        match component {
            Some(i) => v.components().get(i).map(|&x| PropValue::Number(x)),
            None => Some(v.clone()),
        }
    }

    fn push_event(&mut self, e: PropertyEvent) {
        if self.events.len() >= MAX_EVENTS {
            let cut = MAX_EVENTS / 2;
            self.events.drain(..cut);
            self.announced = self.announced.saturating_sub(cut);
        }
        self.events.push(e);
    }

    /// Queue a change event. A commit right after the preview of the same
    /// value, with nothing announced in between, replaces it: a click
    /// sends one event, not two.
    fn push_change(&mut self, r: usize, component: Option<usize>, old: Option<PropValue>, commit: bool) {
        let Some(value) = self.reported(r, component) else { return };
        let field = self.rows[r].field.id.clone();
        if commit
            && self.events.len() > self.announced
            && let Some(PropertyEvent::Change(last)) = self.events.last_mut()
            && !last.commit
            && last.field == field
            && last.component == component
        {
            last.value = value;
            last.commit = true;
            return;
        }
        self.push_event(PropertyEvent::Change(PropertyChange { field, component, value, old, commit }));
    }

    /// Store what the user set in an editor. Returns the component, or
    /// None if nothing changed.
    fn take_from_editor(&mut self, ui: &Ui, r: usize, cell: usize) -> Option<Option<usize>> {
        let row = &self.rows[r];
        let e = *row.cells.get(cell)?;
        let kind = row.field.kind;
        let n = kind.components();
        let number = || number::value(ui, e);
        let (value, component) = match kind {
            _ if !row.field.editor.is_empty() => (super::custom_read(ui, kind, e)?, None),
            FieldKind::Number | FieldKind::Angle => (PropValue::Number(number()), None),
            FieldKind::Int => (PropValue::Int(number().round() as i64), None),
            FieldKind::Vec2 | FieldKind::Vec3 | FieldKind::Vec4 => {
                let mut v = [0.0; 4];
                if let Some(old) = &row.value {
                    v[..n].copy_from_slice(old.components());
                }
                v[cell.min(n - 1)] = number();
                (PropValue::from_components(&v[..n])?, Some(cell))
            }
            FieldKind::Bool => (PropValue::Bool(check::checked(ui, e)), None),
            FieldKind::Enum => (PropValue::Text(select::value(ui, e)), None),
            FieldKind::Color => (PropValue::Color(color::value(ui, e)), None),
            FieldKind::Text | FieldKind::Path if cell == 0 => (PropValue::Text(string(ui, e, atoms::TEXT)), None),
            _ => return None,
        };
        let mixed = match component {
            Some(i) => row.mixed & !(1 << i),
            None => 0,
        };
        if row.value.as_ref() == Some(&value) && row.mixed == mixed {
            return None;
        }
        let row = &mut self.rows[r];
        row.value = Some(value);
        row.mixed = mixed;
        self.touch(r as u32);
        Some(component)
    }

    /// Give a row a value as if the user had typed it: an event with a
    /// commit, and the inspected nodes follow.
    fn set_from_user(&mut self, ui: &mut Ui, r: usize, value: PropValue) -> bool {
        let row = &self.rows[r];
        if row.field.read_only || !row.field.accepts(&value) {
            return false;
        }
        let old = if row.mixed == 0 { row.value.clone() } else { None };
        if !self.put(r as u32, Some(value.clone()), 0) {
            return false;
        }
        set_targets(ui, &self.targets, &self.rows[r].field, None, &value);
        self.push_change(r, None, old, true);
        true
    }

    /// The row of `node` (the row itself or something inside it).
    fn row_of(&self, ui: &Ui, node: NodeId) -> Option<usize> {
        ancestors(ui, node).take_while(|&x| x != self.node).find_map(|x| self.by_node.get(&x)).map(|&r| r as usize)
    }

    /// The rows the user can reach, in order.
    fn reachable_rows(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&r| self.reachable(r)).collect()
    }
}

impl Widgets {
    /// The grid `node` is inside.
    fn prop_of(&self, ui: &Ui, node: NodeId) -> Option<usize> {
        if self.prop_grids.is_empty() {
            return None;
        }
        ancestors(ui, node).find(|&x| is(ui, x, self.n.grid.grid)).and_then(|g| self.prop_index(g))
    }

    /// Handle the queued actions of editors and menu items.
    pub(crate) fn prop_route(&mut self, ui: &mut Ui) {
        for a in std::mem::take(&mut self.gesture.inbox) {
            let r = self.prop_action(ui, &a);
            debug_assert!(r.is_ok(), "property-grid action {}/{}: {r:?}", a.name, a.event);
        }
    }

    /// An action from inside a property grid: a header or group click, an
    /// editor's change, the search box, a menu item, the browse button.
    pub(crate) fn prop_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(gi) = self.prop_of(ui, a.node) else { return Ok(()) };
        let grid = self.prop_grids[gi].node;
        match &*a.name {
            action::PROP_SEARCH => return ui.set(grid, self.n.grid.filter, string(ui, a.node, atoms::TEXT)),
            // Copy and Select All of the menu: on the text that was clicked
            action::PROP_TEXT_COPY | action::PROP_TEXT_SELECT_ALL => {
                let command = if &*a.name == action::PROP_TEXT_COPY { EditCommand::Copy } else { EditCommand::SelectAll };
                if let Some(t) = self.edit_menu.target.take() {
                    self.edit_run(ui, t, command);
                }
                return Ok(());
            }
            action::PROP_COPY | action::PROP_PASTE | action::PROP_RESET => {
                let g = &mut self.prop_grids[gi];
                let Some(r) = g.menu_row.map(|r| r as usize).filter(|&r| r < g.rows.len()) else { return Ok(()) };
                let field = g.rows[r].field.id.clone();
                match &*a.name {
                    action::PROP_COPY => {
                        if let Some(v) = g.rows[r].value.as_ref().filter(|_| g.rows[r].mixed == 0) {
                            let text = v.to_text();
                            g.push_event(PropertyEvent::Copy { field, text });
                        }
                    }
                    action::PROP_PASTE => g.push_event(PropertyEvent::Paste { field }),
                    _ => {
                        if let Some(d) = g.rows[r].field.default.clone() {
                            g.set_from_user(ui, r, d);
                        }
                    }
                }
                return Ok(());
            }
            _ => {}
        }
        if is(ui, a.node, self.n.grid.category) {
            if a.event == "click" {
                self.prop_toggle_category(gi, a.node);
            }
            return Ok(());
        }
        let g = &mut self.prop_grids[gi];
        let Some(r) = g.row_of(ui, a.node) else { return Ok(()) };
        if &*a.name == action::PROP_BROWSE {
            let field = g.rows[r].field.id.clone();
            g.push_event(PropertyEvent::Browse { field });
            return Ok(());
        }
        if a.node == g.rows[r].node {
            // a click on a group row
            if a.event == "click" {
                g.rows[r].closed = !g.rows[r].closed;
                g.touch(r as u32);
            }
            return Ok(());
        }
        let Some(cell) = g.rows[r].cells.iter().position(|&c| c == a.node) else { return Ok(()) };
        self.prop_edited(ui, gi, r, cell, a.event == "submit");
        Ok(())
    }

    fn prop_toggle_category(&mut self, gi: usize, header: NodeId) {
        let g = &mut self.prop_grids[gi];
        // while a filter is set every category shows open
        if g.filter.1.is_empty()
            && let Some(c) = g.cats.iter_mut().find(|c| c.header == header)
        {
            c.closed = !c.closed;
            c.stale = true;
        }
    }

    /// The user changed the editor `cell` of row `r`.
    fn prop_edited(&mut self, ui: &mut Ui, gi: usize, r: usize, cell: usize, submit: bool) {
        let g = &mut self.prop_grids[gi];
        let grid = g.node;
        let before = (g.rows[r].value.clone(), g.rows[r].mixed);
        let Some(&editor) = g.rows[r].cells.get(cell) else { return };
        let typing = matches!(g.rows[r].field.kind, FieldKind::Text | FieldKind::Path);
        let changed = g.take_from_editor(ui, r, cell);
        let same = |p: &Pending| p.grid == grid && p.row == r as u32 && p.editor == editor;
        if submit {
            // Enter in a text field: the typing is done
            if self.gesture.pending.as_ref().is_some_and(same) {
                self.prop_finish(ui, false);
            }
            return;
        }
        let Some(component) = changed else { return };
        if self.gesture.pending.as_ref().is_some_and(|p| !same(p)) {
            self.prop_finish(ui, false);
        }
        let g = &mut self.prop_grids[gi];
        if let Some(v) = g.reported(r, component) {
            set_targets(ui, &g.targets, &g.rows[r].field, component, &v);
        }
        let old_of = |old: &(Option<PropValue>, u8)| if old.1 == 0 { old.0.clone() } else { None };
        if typing || self.gesture.pointer_down {
            let p = self.gesture.pending.get_or_insert(Pending { grid, schema: g.schema_count, row: r as u32, component, editor, old: before, typing });
            g.push_change(r, component, old_of(&p.old), false);
        } else {
            g.push_change(r, component, old_of(&before), true);
        }
    }

    /// End the change in progress: send its commit. With `cancel` the
    /// value from before the change comes back (Escape while typing).
    pub(crate) fn prop_finish(&mut self, ui: &mut Ui, cancel: bool) {
        let Some(p) = self.gesture.pending.take() else { return };
        let Some(gi) = self.prop_index(p.grid) else { return };
        let g = &mut self.prop_grids[gi];
        let r = p.row as usize;
        // (the grid got another schema meanwhile: the field of the change is gone)
        if p.schema != g.schema_count || r >= g.rows.len() {
            return;
        }
        let old = if p.old.1 == 0 { p.old.0.clone() } else { None };
        if cancel {
            let (value, mixed) = p.old;
            g.put(p.row, value, mixed);
            if let Some(v) = &g.rows[r].value {
                set_targets(ui, &g.targets, &g.rows[r].field, None, v);
            }
            // a value that was mixed cannot be told: the app keeps its own copy for that
            g.push_change(r, None, old, true);
        } else {
            g.push_change(r, p.component, old, true);
        }
    }

    /// Is the change in progress over? A pointer gesture ends when the
    /// button is up, typing when the text field lost the keyboard.
    pub(crate) fn prop_gesture_check(&mut self, ui: &mut Ui) {
        let done = match &self.gesture.pending {
            Some(p) if p.typing => ui.editing() != Some(p.editor),
            Some(_) => !self.gesture.pointer_down,
            None => false,
        };
        if done {
            self.prop_finish(ui, false);
        }
    }

    /// Send an action for every event not announced yet.
    pub(crate) fn prop_announce(&mut self, ui: &Ui) {
        for g in &mut self.prop_grids {
            for e in &g.events[g.announced.min(g.events.len())..] {
                self.out.extend(action_for(ui, g.node, atoms::ON_CHANGE, e.name()));
            }
            g.announced = g.events.len();
        }
    }

    /// After every input event: handle the editors' actions, end a
    /// finished gesture, and announce the events.
    pub(crate) fn prop_after_input(&mut self, ui: &mut Ui) {
        if self.prop_grids.is_empty() {
            self.gesture.inbox.clear();
            return;
        }
        self.prop_route(ui);
        self.prop_gesture_check(ui);
        self.prop_announce(ui);
    }

    /// Escape while typing in a text field of a grid: the old text comes back.
    pub(crate) fn prop_escape(&mut self, ui: &mut Ui) {
        if self.gesture.pending.as_ref().is_some_and(|p| p.typing) {
            self.prop_finish(ui, true);
        }
    }

    /// Paste text into a field ("Paste value"): the answer to
    /// [`PropertyEvent::Paste`]. False if the text does not fit the field.
    /// Sends a change event like an edit by the user.
    pub fn paste_property(&mut self, ui: &mut Ui, grid: NodeId, field: &str, text: &str) -> bool {
        let Some(gi) = self.prop_index(grid) else { return false };
        let g = &mut self.prop_grids[gi];
        let Some(&r) = g.index.get(field) else { return false };
        let Some(value) = g.rows[r as usize].field.parse(text) else { return false };
        let done = g.set_from_user(ui, r as usize, value);
        self.prop_announce(ui);
        done
    }

    /// Set a field back to its default ("Reset to default"). False if it
    /// has none. Sends a change event like an edit by the user.
    pub fn reset_property(&mut self, ui: &mut Ui, grid: NodeId, field: &str) -> bool {
        let Some(gi) = self.prop_index(grid) else { return false };
        let g = &mut self.prop_grids[gi];
        let Some(&r) = g.index.get(field) else { return false };
        let Some(value) = g.rows[r as usize].field.default.clone() else { return false };
        let done = g.set_from_user(ui, r as usize, value);
        self.prop_announce(ui);
        done
    }

    /// A right-click at (x, y): the menu of the row there.
    pub(crate) fn prop_context_menu(&mut self, ui: &mut Ui, x: f32, y: f32) -> Result<(), Error> {
        let Some(hit) = ui.hit_test(x, y) else { return Ok(()) };
        let Some(gi) = self.prop_of(ui, hit) else { return Ok(()) };
        let g = &mut self.prop_grids[gi];
        let Some(r) = g.row_of(ui, hit).filter(|&r| g.rows[r].field.kind != FieldKind::Group) else { return Ok(()) };
        // a value that is text (a read-only value, a text field): the menu
        // starts with Copy (the selection) and Select All, as the edit menu.
        // (Not on the row's label: there the menu is the row's.)
        let on_label = crate::tree::type_id(ui, "prop-label").is_ok_and(|label| ui.context().node(hit).is_some_and(|n| n.ty == label));
        let text = if on_label { None } else { EditTarget::at(ui, x, y) };
        let g = &mut self.prop_grids[gi];
        let menu = match g.menu {
            Some(m) => m,
            None => {
                let m = ui.add(Some(g.node), "context-menu", "")?;
                g.menu = Some(m);
                m
            }
        };
        for c in crate::tree::children(ui, menu).to_vec() {
            ui.destroy(c)?;
        }
        let keys = ui.edit_keys();
        if let Some(t) = &text {
            for (name, command) in [(action::PROP_TEXT_COPY, EditCommand::Copy), (action::PROP_TEXT_SELECT_ALL, EditCommand::SelectAll)] {
                let item = crate::widgets::edit_menu::add_item(ui, menu, command)?;
                ui.set(item, atoms::ON_CLICK, name)?;
                ui.set(item, self.n.shortcut, crate::widgets::edit_menu::shortcut(keys, command))?;
                ui.set(item, atoms::DISABLED, !t.can(ui, command))?;
            }
            ui.add(Some(menu), "menu-separator", "")?;
        }
        let row = &g.rows[r];
        let can = [row.value.is_some() && row.mixed == 0, !row.field.read_only, !row.field.read_only && row.field.default.is_some()];
        for ((name, label, key), can) in [(action::PROP_COPY, "Copy value", "rf.property.copy"), (action::PROP_PASTE, "Paste value", "rf.property.paste"), (action::PROP_RESET, "Reset to default", "rf.property.reset")].into_iter().zip(can) {
            let item = ui.add(Some(menu), "menu-item", "")?;
            ui.set(item, atoms::ON_CLICK, name)?;
            ui.set(item, atoms::TEXT, label)?;
            ui.set(item, atoms::TEXT_KEY, key)?;
            ui.set(item, atoms::DISABLED, !can)?;
        }
        g.menu_row = Some(r as u32);
        self.edit_menu.target = text;
        self.open_menu_at(ui, menu, Anchor::Point(x, y))
    }

    /// A key while the focus is at `focus`, inside a property grid.
    /// None: not in a grid, or not a key of the grid.
    pub(crate) fn prop_key(&mut self, ui: &mut Ui, focus: NodeId, key: &Key, mods: renderfi::Modifiers) -> Option<bool> {
        if mods.ctrl || mods.alt || mods.logo {
            return None;
        }
        let gi = self.prop_of(ui, focus)?;
        let g = &mut self.prop_grids[gi];
        let enter = matches!(key, Key::Enter | Key::Char(' '));
        // a category header: Enter and Space open and close it
        if let Some(c) = g.cats.iter().position(|c| c.header == focus) {
            match key {
                _ if enter => self.prop_toggle_category(gi, focus),
                Key::Down | Key::Up => {
                    let rows = g.reachable_rows();
                    let next = if *key == Key::Down { rows.iter().find(|&&r| g.rows[r].cat as usize >= c) } else { rows.iter().rev().find(|&&r| (g.rows[r].cat as usize) < c) };
                    if let Some(&r) = next {
                        self.prop_focus_row(ui, gi, r, 0);
                    }
                }
                _ => return None,
            }
            return Some(true);
        }
        let r = g.row_of(ui, focus)?;
        let row = &g.rows[r];
        if row.node == focus {
            // a group row: Enter, Space, Left and Right open and close it
            let close = match key {
                _ if enter => !row.closed,
                Key::Left => true,
                Key::Right => false,
                Key::Up | Key::Down => return self.prop_step(ui, gi, r, 0, *key == Key::Down),
                _ => return None,
            };
            if row.closed != close {
                g.rows[r].closed = close;
                g.touch(r as u32);
            }
            return Some(true);
        }
        match key {
            Key::Up | Key::Down => {
                let cell = row.cells.iter().position(|&c| crate::tree::inside(ui, focus, c)).unwrap_or(0);
                self.prop_step(ui, gi, r, cell, *key == Key::Down)
            }
            _ => None,
        }
    }

    /// Up or Down from row `r`: the focus goes to the row below or above.
    fn prop_step(&mut self, ui: &mut Ui, gi: usize, r: usize, cell: usize, down: bool) -> Option<bool> {
        let rows = self.prop_grids[gi].reachable_rows();
        let at = rows.iter().position(|&x| x == r)?;
        let to = if down { at + 1 } else { at.checked_sub(1)? };
        if let Some(&next) = rows.get(to) {
            self.prop_focus_row(ui, gi, next, cell);
        }
        Some(true)
    }

    /// Give the keyboard to an editor of row `r` (the row itself for a
    /// group) and scroll the row into view.
    fn prop_focus_row(&mut self, ui: &mut Ui, gi: usize, r: usize, cell: usize) {
        let n = self.n;
        let g = &mut self.prop_grids[gi];
        let built = g.build_row(ui, &n, r);
        debug_assert!(built.is_ok(), "property-grid row: {built:?}");
        let row = &g.rows[r];
        // the browse button of a file path is not a cell to step to
        let cells = if row.field.kind == FieldKind::Path { &row.cells[..1.min(row.cells.len())] } else { &row.cells[..] };
        let target = cells.get(cell.min(cells.len().saturating_sub(1))).copied().unwrap_or(row.node);
        let (grid, node) = (g.node, row.node);
        ui.focus(Some(target));
        if let (Some(view), Some(at)) = (screen_rect(ui, grid), screen_rect(ui, node)) {
            let (sx, sy) = ui.scroll_offset(grid);
            let dy = if at.y < view.y { at.y - view.y } else { (at.y + at.height - view.y - view.height).max(0.0) };
            if dy != 0.0 {
                ui.set_scroll_offset(grid, sx, sy + dy);
            }
        }
    }

    /// Up or Down while the user types in a text field of a grid (the
    /// engine gives those keys to the text field, which does not use
    /// them in a single line). True if the focus moved.
    pub(crate) fn prop_edit_key(&mut self, ui: &mut Ui, key: &Key, mods: renderfi::Modifiers) -> bool {
        if self.prop_grids.is_empty() || !matches!(key, Key::Up | Key::Down) || mods.shift {
            return false;
        }
        let Some(focus) = ui.editing() else { return false };
        // a number being typed is kept first
        if self.edit.is_some() {
            let r = self.commit_edit(ui);
            debug_assert!(r.is_ok(), "commit edit: {r:?}");
        }
        self.prop_key(ui, ui.focused().unwrap_or(focus), key, mods).unwrap_or(false)
    }
}
