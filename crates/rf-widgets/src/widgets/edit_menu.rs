//! The edit menu: a right click on a text field, a text area or a code
//! editor opens Undo, Redo, Cut, Copy, Paste and Select All.
//!
//! It opens only when the app does not handle the right click itself: no
//! action of the click went to the app with the right button (an
//! `on-press` that opens the app's own menu), and no widget opened a popup
//! for it (a property grid's menu). [`Widgets::set_edit_menu`] turns it
//! off. The items have language keys (`rf.edit.cut`, ...; see
//! [`crate::LANG_EN`]) and show the keys of the platform (Ctrl+C, or Cmd+C
//! on macOS). A chosen item runs `Ui::edit_command` on the field or the
//! editor, so copy and paste go through the clipboard as the keys do.

use super::Widgets;
use crate::tree::root_rect;
use renderfi::{Action, EditCommand, EditKeys, Error, NodeId, Ui, atoms};

/// The language key of each command's item.
fn key(command: EditCommand) -> &'static str {
    match command {
        EditCommand::Undo => "rf.edit.undo",
        EditCommand::Redo => "rf.edit.redo",
        EditCommand::Cut => "rf.edit.cut",
        EditCommand::Copy => "rf.edit.copy",
        EditCommand::Paste => "rf.edit.paste",
        EditCommand::SelectAll => "rf.edit.select-all",
    }
}

/// The keys an item shows, in the key table of the UI.
fn shortcut(keys: EditKeys, command: EditCommand) -> &'static str {
    let mac = keys == EditKeys::Mac;
    match command {
        EditCommand::Undo => if mac { "Cmd+Z" } else { "Ctrl+Z" },
        EditCommand::Redo => if mac { "Cmd+Shift+Z" } else { "Ctrl+Y" },
        EditCommand::Cut => if mac { "Cmd+X" } else { "Ctrl+X" },
        EditCommand::Copy => if mac { "Cmd+C" } else { "Ctrl+C" },
        EditCommand::Paste => if mac { "Cmd+V" } else { "Ctrl+V" },
        EditCommand::SelectAll => if mac { "Cmd+A" } else { "Ctrl+A" },
    }
}

/// The edit menu's nodes (made at the first right click) and what it
/// was opened for.
#[derive(Default)]
pub(crate) struct EditMenu {
    /// Off: the app has its own menus ([`Widgets::set_edit_menu`]).
    pub off: bool,
    /// The `context-menu` node and its items, with their commands.
    pub menu: Option<NodeId>,
    items: Vec<(NodeId, EditCommand)>,
    /// The field or editor the open menu is for, and the selection of a
    /// field (the field loses it while the menu has the focus).
    target: Option<(NodeId, Option<(usize, usize)>)>,
}

impl Widgets {
    /// On by default: a right click on a text field, a text area or a
    /// code editor opens the edit menu (when the app does not handle the
    /// click itself). Off for apps with their own.
    pub fn set_edit_menu(&mut self, on: bool) {
        self.edit_menu.off = !on;
    }

    /// After a right click at (x, y) went through the UI: open the edit
    /// menu when the click was on something editable and nobody else took
    /// it. `rest` are the actions for the app.
    pub(crate) fn edit_menu_click(&mut self, ui: &mut Ui, x: f32, y: f32, rest: &[Action]) -> Result<(), Error> {
        let app_took = rest.iter().chain(&self.out).any(|a| a.button == renderfi::PointerButton::Secondary);
        if self.edit_menu.off || app_took || self.popup.is_some() {
            return Ok(());
        }
        let Some(target) = ui.editable_at(x, y) else { return Ok(()) };
        ui.focus_for_edit_menu(target, x, y);
        let sel = ui.selection().filter(|s| s.0 == target).map(|(_, a, b)| (a, b));
        let menu = self.edit_menu_nodes(ui)?;
        let selected = ui.selected_text().is_some();
        let keys = ui.edit_keys();
        for &(item, command) in &self.edit_menu.items {
            let off = matches!(command, EditCommand::Cut | EditCommand::Copy) && !selected;
            ui.set(item, atoms::DISABLED, off)?;
            ui.set(item, self.n.shortcut, shortcut(keys, command))?;
        }
        self.open_context_menu(ui, menu, x, y)?;
        self.edit_menu.target = Some((target, sel));
        Ok(())
    }

    /// The menu's nodes, made once.
    fn edit_menu_nodes(&mut self, ui: &mut Ui) -> Result<NodeId, Error> {
        if let Some(m) = self.edit_menu.menu.filter(|&m| ui.context().node(m).is_some()) {
            return Ok(m);
        }
        let (root, _) = root_rect(ui).ok_or(Error::NO_NODE)?;
        let menu = ui.add(Some(root), "context-menu", "")?;
        ui.set(menu, atoms::ID, "rf-edit-menu")?;
        let mut items = Vec::new();
        for command in EditCommand::ALL {
            // a line before Cut and before Select All
            if matches!(command, EditCommand::Cut | EditCommand::SelectAll) {
                ui.add(Some(menu), "menu-separator", "")?;
            }
            let item = ui.add(Some(menu), "menu-item", "")?;
            super::lang::set_text(ui, item, key(command))?;
            items.push((item, command));
        }
        self.edit_menu.menu = Some(menu);
        self.edit_menu.items = items;
        Ok(menu)
    }

    /// True when `node` is the edit menu (its items are no app shortcuts).
    pub(crate) fn is_edit_menu(&self, node: NodeId) -> bool {
        self.edit_menu.menu == Some(node)
    }

    /// An item of the edit menu was chosen (the menu is closed and the
    /// focus is back on the field or editor): run its command there.
    pub(crate) fn edit_menu_choose(&mut self, ui: &mut Ui, item: NodeId) -> Result<(), Error> {
        let command = self.edit_menu.items.iter().find(|&&(i, _)| i == item).map(|&(_, c)| c);
        let (Some(command), Some((target, sel))) = (command, self.edit_menu.target.take()) else { return Ok(()) };
        if ui.context().node(target).is_none() {
            return Ok(());
        }
        match sel {
            // the field got the focus back with all its text selected: its selection again
            Some((a, b)) => ui.select_text(target, a, b),
            None if ui.focused() != Some(target) => ui.focus(Some(target)),
            None => {}
        }
        // (a cut's on-change goes to the app, as after the key)
        let actions = ui.edit_command(command);
        self.out.extend(actions);
        Ok(())
    }
}
