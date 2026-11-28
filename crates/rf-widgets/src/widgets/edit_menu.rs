//! The edit menu: a right click on a text field, a text area or a code
//! editor opens Undo, Redo, Cut, Copy, Paste and Select All. A right click
//! on text the user can select (plain text, as in a browser) opens Copy
//! and Select All. In a `readonly` field Undo, Redo, Cut and Paste are off.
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
use renderfi::{Action, Clip, ClipboardRequest, EditCommand, EditKeys, Error, NodeId, Ui, atoms};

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
pub(crate) fn shortcut(keys: EditKeys, command: EditCommand) -> &'static str {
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
    /// What the open menu is for (also the Copy and Select All items of a
    /// property grid's menu).
    pub target: Option<EditTarget>,
}

/// What the commands of an edit menu run on.
#[derive(Clone, Debug)]
pub(crate) enum EditTarget {
    /// A field or editor, and the selection of a field (the field loses it
    /// while the menu has the focus).
    Field(NodeId, Option<(usize, usize)>),
    /// Plain text: the text node clicked, and the text selected when the
    /// menu opened (a press on the menu drops the selection).
    Text(NodeId, Option<String>),
}

impl EditTarget {
    /// The target at a window point: an editable node (it gets the focus,
    /// see `Ui::focus_for_edit_menu`) or text the user can select.
    pub(crate) fn at(ui: &mut Ui, x: f32, y: f32) -> Option<EditTarget> {
        if let Some(target) = ui.editable_at(x, y) {
            ui.focus_for_edit_menu(target, x, y);
            let sel = ui.selection().filter(|s| s.0 == target).map(|(_, a, b)| (a, b));
            return Some(EditTarget::Field(target, sel));
        }
        let text = ui.selectable_text_at(x, y)?;
        Some(EditTarget::Text(text, ui.selected_text().filter(|t| !t.is_empty())))
    }

    /// The command can run here: Copy needs a selection; a `readonly`
    /// field or plain text takes only Copy and Select All.
    pub(crate) fn can(&self, ui: &Ui, command: EditCommand) -> bool {
        let fixed = match self {
            EditTarget::Field(n, _) => is_readonly(ui, *n),
            EditTarget::Text(..) => true,
        };
        match command {
            EditCommand::Copy => match self {
                EditTarget::Field(..) => ui.selected_text().is_some_and(|t| !t.is_empty()),
                EditTarget::Text(_, t) => t.is_some(),
            },
            EditCommand::Cut => !fixed && ui.selected_text().is_some_and(|t| !t.is_empty()),
            EditCommand::SelectAll => true,
            _ => !fixed,
        }
    }
}

/// Add a menu item for `command` to `menu`.
pub(crate) fn add_item(ui: &mut Ui, menu: NodeId, command: EditCommand) -> Result<NodeId, Error> {
    let item = ui.add(Some(menu), "menu-item", "")?;
    super::lang::set_text(ui, item, key(command))?;
    Ok(item)
}

/// A text field with `readonly`: its text can be selected and copied, not changed.
pub(crate) fn is_readonly(ui: &Ui, node: NodeId) -> bool {
    ui.get(node, atoms::READONLY) == Ok(renderfi::Value::Bool(true))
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
        let app_took = rest.iter().chain(&self.out).any(|a| a.button == 1);
        if self.edit_menu.off || app_took || self.popup.is_some() {
            return Ok(());
        }
        let Some(target) = EditTarget::at(ui, x, y) else { return Ok(()) };
        // plain text: only Copy and Select All
        let commands: &[EditCommand] = if matches!(target, EditTarget::Text(..)) { &[EditCommand::Copy, EditCommand::SelectAll] } else { &EditCommand::ALL };
        let menu = self.edit_menu_nodes(ui, commands)?;
        // the menu goes near what was clicked, so the styles of that part
        // of the page reach its list (see `add_overlay`)
        let (EditTarget::Field(at, _) | EditTarget::Text(at, _)) = target;
        // (in a sandboxed document that keeps its popups, it stays at the root as before)
        let home = match ui.document_popup_scope(at) {
            Some(_) => ui.context().root().ok_or(Error::InvalidHandle)?,
            None => self.overlay_parent(ui, at)?,
        };
        if crate::tree::parent(ui, menu) != Some(home) {
            ui.append_child(home, menu)?;
        }
        let keys = ui.edit_keys();
        for &(item, command) in &self.edit_menu.items {
            ui.set(item, atoms::DISABLED, !target.can(ui, command))?;
            ui.set(item, self.n.shortcut, shortcut(keys, command))?;
        }
        self.open_context_menu(ui, menu, x, y)?;
        self.edit_menu.target = Some(target);
        Ok(())
    }

    /// The menu node (made once) with an item for each of `commands`.
    fn edit_menu_nodes(&mut self, ui: &mut Ui, commands: &[EditCommand]) -> Result<NodeId, Error> {
        let menu = match self.edit_menu.menu.filter(|&m| ui.context().node(m).is_some()) {
            Some(m) => m,
            None => {
                let (root, _) = root_rect(ui).ok_or(Error::InvalidHandle)?;
                let menu = ui.add(Some(root), "context-menu", "")?;
                ui.set(menu, atoms::ID, "rf-edit-menu")?;
                self.edit_menu.menu = Some(menu);
                self.edit_menu.items.clear();
                menu
            }
        };
        if self.edit_menu.items.iter().map(|&(_, c)| c).eq(commands.iter().copied()) {
            return Ok(menu);
        }
        for c in crate::tree::children(ui, menu).to_vec() {
            ui.destroy(c)?;
        }
        let mut items = Vec::new();
        for (i, &command) in commands.iter().enumerate() {
            // a line before Cut and before Select All (not in the short menu)
            if i > 0 && commands.len() > 2 && matches!(command, EditCommand::Cut | EditCommand::SelectAll) {
                ui.add(Some(menu), "menu-separator", "")?;
            }
            items.push((add_item(ui, menu, command)?, command));
        }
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
        let (Some(command), Some(target)) = (command, self.edit_menu.target.take()) else { return Ok(()) };
        self.edit_run(ui, target, command);
        Ok(())
    }

    /// Run an edit command on `target` (from the edit menu, or from the
    /// Copy and Select All items of a property grid's menu).
    pub(crate) fn edit_run(&mut self, ui: &mut Ui, target: EditTarget, command: EditCommand) {
        match target {
            EditTarget::Field(target, sel) => {
                if ui.context().node(target).is_none() {
                    return;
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
            }
            EditTarget::Text(node, text) => match command {
                EditCommand::Copy => {
                    if let Some(text) = text {
                        ui.push_clipboard_request(ClipboardRequest::Set { primary: false, clip: Clip { text, html: None } });
                    }
                }
                EditCommand::SelectAll => ui.select_all_text(ui.context().node(node).map(|_| node)),
                _ => {}
            },
        }
    }
}
